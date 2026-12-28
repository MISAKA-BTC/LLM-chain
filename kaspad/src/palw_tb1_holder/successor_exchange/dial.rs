//! Connect only. An unclaimed socket can never transmit a request. The
//! holder, in a fresh consensus session, owns all routing and work decisions.
use super::{TimedStream, dealer_routes::SOCKET_TIMEOUT, response::Reservation};
use std::{
    io,
    net::{SocketAddr, TcpStream},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::{Notify, oneshot}, task::JoinHandle};

struct Attempt<K> {
    key: K,
    address: SocketAddr,
    began: Instant,
    result: oneshot::Receiver<io::Result<TcpStream>>,
    task: JoinHandle<()>,
    permit: Option<Reservation>,
}

impl<K> Drop for Attempt<K> {
    fn drop(&mut self) {
        // Dropping the receiver also closes a successfully connected but
        // unclaimed socket. There is no writer in the task to race against.
        self.task.abort();
    }
}

pub(in crate::palw_tb1_holder) type Wake = Arc<Notify>;

pub(in crate::palw_tb1_holder) struct Dials<K> {
    lanes: [Option<Attempt<K>>; 4],
    turn: usize,
}

impl<K> Default for Dials<K> {
    fn default() -> Self { Self { lanes: Default::default(), turn: 0 } }
}

pub(in crate::palw_tb1_holder) struct Connected<K> {
    pub key: K,
    pub peer: usize,
    pub address: SocketAddr,
    pub(super) permit: Option<Reservation>,
    socket: io::Result<TcpStream>,
    began: Instant,
}

pub(in crate::palw_tb1_holder) fn expired_request() {
    super::timing::sample("peer_request_expired_count", 1);
}

impl<K> Connected<K> {
    // Holding a connected socket across a read-only view miss must never
    // turn a failed dial into a retry or move the original dispatch cut.
    pub(super) fn can_wait(&self, now: Instant) -> bool {
        self.socket.is_ok() && now.saturating_duration_since(self.began) < SOCKET_TIMEOUT
    }

    #[cfg(test)]
    pub(super) fn for_test(key: K, peer: usize, address: SocketAddr, socket: io::Result<TcpStream>, began: Instant) -> Self {
        Self { key, peer, address, socket, began, permit: None }
    }

    // No peer can have accepted before we began. Limit the entire initial
    // frame by the original dispatch cut, including all continuations.
    pub(in crate::palw_tb1_holder) fn stream(self, budget: Duration) -> io::Result<TimedStream> {
        let socket = self.socket?;
        if self.began.elapsed() >= SOCKET_TIMEOUT {
            super::timing::sample("peer_dispatch_expired_count", 1);
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(TimedStream::new(socket, budget)?.first_write_by(self.began + SOCKET_TIMEOUT))
    }
}

impl<K: Copy> Dials<K> {
    pub(super) fn reap(&mut self) {
        for lane in &mut self.lanes {
            if lane.as_ref().is_some_and(|a| a.began.elapsed() >= SOCKET_TIMEOUT) {
                *lane = None;
                super::timing::sample("peer_dispatch_expired_count", 1);
            }
        }
    }

    // A scheduling hint only. Errors and successes are claimed exactly
    // once by take(), after the normal per-service scope checks.
    pub(super) fn finished(&self) -> bool {
        self.lanes.iter().flatten().any(|a| a.task.is_finished())
    }

    pub(super) fn lane_key(&self, lane: usize) -> Option<K> {
        self.lanes.get(lane)?.as_ref().map(|attempt| attempt.key)
    }

    pub(super) fn pending(&self) -> bool {
        self.lanes.iter().any(Option::is_some)
    }

    pub(in crate::palw_tb1_holder) fn busy(&self, peer: usize) -> bool {
        self.lanes.get(peer).is_none_or(Option::is_some)
    }

    // Check before spending a durable attempt. This has no side effects
    // and grants no right to send. start_reserved rechecks at dispatch.
    pub(super) fn preflight(&self, peer: usize) -> io::Result<Handle> {
        if self.busy(peer) { return Err(io::ErrorKind::WouldBlock.into()); }
        Handle::try_current().map_err(io::Error::other)
    }

    pub(in crate::palw_tb1_holder) fn start(
        &mut self, key: K, peer: usize, address: SocketAddr, budget: Duration, wake: Wake,
    ) -> io::Result<()> {
        self.start_reserved(key, peer, address, budget, wake, None)
    }

    pub(super) fn start_reserved(
        &mut self, key: K, peer: usize, address: SocketAddr, budget: Duration, wake: Wake, permit: Option<Reservation>,
    ) -> io::Result<()> {
        let runtime = self.preflight(peer)?;
        let began = Instant::now();
        let deadline = tokio::time::Instant::from_std(began + budget);
        let (tx, result) = oneshot::channel();
        // No consensus handle, address book, selection key or payload is
        // captured. Task scheduling consumes the same connect budget.
        let task = runtime.spawn(async move {
            let socket = if Instant::now() >= began + budget {
                Err(io::ErrorKind::TimedOut.into())
            } else {
                match tokio::time::timeout_at(deadline, tokio::net::TcpStream::connect(address)).await {
                    Ok(Ok(s)) if began.elapsed() < budget => s.into_std(),
                    Ok(Err(e)) => Err(e),
                    _ => Err(io::ErrorKind::TimedOut.into()),
                }
            };
            let connected = socket.is_ok();
            let elapsed = began.elapsed();
            if tx.send(socket).is_ok() && connected {
                wake.notify_one();
            }
            super::timing::sample("peer_connect_us", elapsed.as_micros());
        });
        self.lanes[peer] = Some(Attempt { key, address, began, result, task, permit });
        Ok(())
    }

    pub(super) fn retain(&mut self, keep: impl Fn(K, usize, SocketAddr) -> bool) {
        for (peer, lane) in self.lanes.iter_mut().enumerate() {
            if lane.as_ref().is_some_and(|a| !keep(a.key, peer, a.address)) { *lane = None; }
        }
    }

    /// Drain only a matching service. A pending peer cannot block the
    /// remaining positions. A late success cannot reopen a closed window.
    pub(in crate::palw_tb1_holder) fn take(&mut self, matches: impl Fn(K) -> bool) -> Option<Connected<K>> {
        for _ in 0..4 {
            let peer = self.turn;
            self.turn = (peer + 1) % 4;
            let Some(a) = self.lanes[peer].as_mut() else { continue };
            if !matches(a.key) { continue; }
            let socket = match a.result.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) if a.began.elapsed() < SOCKET_TIMEOUT => continue,
                Err(oneshot::error::TryRecvError::Empty) => Err(io::ErrorKind::WouldBlock.into()),
                Err(oneshot::error::TryRecvError::Closed) => Err(io::ErrorKind::ConnectionAborted.into()),
            };
            let connected = Connected { key: a.key, peer, socket, began: a.began, address: a.address, permit: a.permit.take() };
            self.lanes[peer] = None;
            return Some(connected);
        }
        None
    }
}

/// Only the locator survives a poll. On completion the holder reopens
/// the current ballot or share and checks the original service contract.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Push {
    pub assignment: super::Hash64,
    pub import: u64,
    pub seat: usize,
    pub route: usize,
    pub round: super::Hash64,
    pub close: super::Hash64,
    pub freeze: Option<super::Hash64>,
}
