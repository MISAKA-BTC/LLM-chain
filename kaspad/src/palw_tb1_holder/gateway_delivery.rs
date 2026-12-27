//! A permit covers one immutable frame and at most four loopback peers.
//! A collector's retention notice suppresses redundant transport only. It
//! never substitutes for a selected acceptance or a signature check.
use super::successor_exchange::funding::bounded_packet;
use futures_util::{StreamExt, stream};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_fast_worker_v1::current};
use std::{io, net::SocketAddr, path::Path, time::Duration};
use tokio::{
    io::AsyncReadExt,
    net::TcpStream,
};

const MAX_PEERS: usize = 4;
const TIMEOUT: Duration = Duration::from_millis(250);
pub(super) const RETAINED: u8 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    frame: Hash64,
    head: Hash64,
    epoch: u64,
    retained: Vec<SocketAddr>,
}

impl Progress {
    fn load(root: &Path, frame: &[u8], head: Hash64, epoch: u64, ancestor: impl FnOnce(Hash64, Hash64) -> bool) -> io::Result<Self> {
        let frame = Hash64::from_bytes(*blake2b_simd::blake2b(frame).as_array());
        let mut progress = Self { frame, head, epoch, retained: vec![] };
        if let Some(raw) = bounded_packet(&root.join(progress.name()), 1024)? {
            let prior: Self = serde_json::from_slice(&raw)?;
            if prior.frame != frame || prior.retained.len() > MAX_PEERS {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if prior.epoch == epoch && (prior.head == head || ancestor(prior.head, head)) {
                progress.retained = prior.retained;
            }
        }
        Ok(progress)
    }

    fn name(&self) -> String {
        format!("worker-retained-v1-{}", self.frame)
    }

    fn save(&mut self, root: &Path, peers: &[SocketAddr]) -> io::Result<()> {
        // Merge in config order, independent of socket completion order.
        self.retained = peers.iter().copied().filter(|p| self.retained.contains(p)).collect();
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut tmp, &*self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(root.join(self.name())).map_err(|e| e.error)?;
        std::fs::File::open(root)?.sync_all()
    }
}

async fn send(peer: SocketAddr, frame: &[u8], check: &impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut socket = TcpStream::connect(peer).await?;
    // Recheck *after* each wait. A large owner upload may span many
    // writable events, all covered by one durable attempt and deadline.
    let mut rest = frame;
    while !rest.is_empty() {
        socket.writable().await?;
        check()?;
        match socket.try_write(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => rest = &rest[n..],
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
            Err(e) => return Err(e),
        }
    }
    // Prior collectors can close without a receipt. They remain eligible for
    // the original bounded retries; a successful write is not an ACK.
    if socket.read_u8().await? != RETAINED {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

async fn fanout<F: Future<Output = io::Result<()>>>(
    peers: &[SocketAddr],
    budget: Duration,
    send: impl Fn(SocketAddr) -> F,
) -> Vec<(SocketAddr, io::Result<()>)> {
    let deadline = tokio::time::Instant::now() + budget;
    stream::iter(peers.iter().copied())
        .map(|peer| {
            let task = send(peer);
            async move {
                let result = tokio::time::timeout_at(deadline, task).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
                (peer, result)
            }
        })
        .buffer_unordered(MAX_PEERS)
        .collect()
        .await
}

pub(super) struct Delivery {
    root: std::path::PathBuf,
    frame: Vec<u8>,
    peers: Vec<SocketAddr>,
    pending: Vec<SocketAddr>,
    state: Progress,
}

pub(super) fn prepare(
    root: &Path,
    peers: &[SocketAddr],
    frame: Vec<u8>,
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    reserve: impl FnOnce(&[u8]) -> io::Result<bool>,
) -> io::Result<Option<Delivery>> {
    if peers.is_empty()
        || peers.len() > MAX_PEERS
        || (frame.len() > 8192 && super::minimal_wire::Kind::from_frame(&frame).is_err())
        || peers.iter().enumerate().any(|(i, p)| !p.ip().is_loopback() || p.port() == 0 || peers[..i].contains(p))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let state = Progress::load(root, &frame, tip, epoch, |a, b| native.is_chain_ancestor_of(a, b).unwrap_or(false))?;
    let pending: Vec<_> = peers.iter().copied().filter(|p| !state.retained.contains(p)).collect();
    if pending.is_empty() {
        return Ok(None);
    }
    current(native, tip, epoch)?;
    if !reserve(&frame)? {
        return Ok(None);
    }
    Ok(Some(Delivery { root: root.to_owned(), frame, peers: peers.to_vec(), pending, state }))
}

impl Delivery {
    pub(super) async fn send(mut self, manager: &std::sync::Arc<kaspa_consensusmanager::ConsensusManager>) -> io::Result<()> {
        let (tip, epoch) = (self.state.head, self.state.epoch);
        let check = || {
            let api = manager.consensus().unguarded_session_blocking();
            current(&*api, tip, epoch)?;
            if !manager.is_current_consensus_v1(&*api) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        check()?;
        // No task per collector, detached socket, per-peer frame copy or
        // concurrent journal mutation. One permit terminates within one window.
        let budget = if self.frame.len() > 8192 {
            // Previously unsupported material may use the whole listener
            // window. The existing small-packet paths keep their 250 ms.
            Duration::from_secs(2)
        } else {
            TIMEOUT
        };
        let results = fanout(&self.pending, budget, |peer| send(peer, &self.frame, &check)).await;
        check()?;
        let manager = manager.clone();
        tokio::task::spawn_blocking(move || {
            let api = manager.consensus().unguarded_session_blocking();
            current(&*api, tip, epoch)?;
            if !manager.is_current_consensus_v1(&*api) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.record(results)
        })
        .await
        .map_err(io::Error::other)?
    }

    fn record(&mut self, results: Vec<(SocketAddr, io::Result<()>)>) -> io::Result<()> {
        let mut saved = false;
        let mut failure = None;
        for (peer, result) in results {
            match result {
                Ok(()) => {
                    self.state.retained.push(peer);
                    saved = true;
                }
                Err(e) => failure = Some(e),
            }
        }
        if saved {
            self.state.save(&self.root, &self.peers)?;
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::successor_exchange::funding::action_journal::{SendPermit, reserve_worker_send};
    use super::*;
    use tokio::{io::AsyncWriteExt, net::TcpListener};

    async fn collector(listener: &TcpListener, expected: &[u8]) -> std::time::Instant {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut frame = vec![0; expected.len()];
        socket.read_exact(&mut frame).await.unwrap();
        assert_eq!(frame, expected);
        let at = std::time::Instant::now();
        socket.write_all(&[RETAINED]).await.unwrap();
        at
    }

    // One delayed connect at the transport boundary. A loopback socket
    // normally buffers the entire bounded frame without waiting for accept,
    // so delaying accept alone is not a reproducible slow-connect test.
    #[tokio::test]
    async fn delayed_first_connection_same_frame_serial_and_parallel() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let healthy = listener.local_addr().unwrap();
        let slow = "127.0.0.1:1".parse().unwrap();
        let peers = [slow, healthy];
        let frame = vec![7; 8192];
        for delay_ms in [0, 100] {
            for trial in 1..=5 {
                let slow_done = std::cell::Cell::new(false);
                let transmit = |peer| {
                    let frame = &frame;
                    let slow_done = &slow_done;
                    async move {
                        if peer == slow {
                            if delay_ms != 0 {
                                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                            }
                            slow_done.set(true);
                            Err(io::ErrorKind::ConnectionRefused.into())
                        } else {
                            send(healthy, frame, &|| Ok(())).await
                        }
                    }
                };
                let measure = || async {
                    let at = collector(&listener, &frame).await;
                    (at, slow_done.get())
                };
                let start = std::time::Instant::now();
                let (_, (serial, finished)) = tokio::join!(
                    async {
                        for peer in peers {
                            let _ = transmit(peer).await;
                        }
                    },
                    measure()
                );
                assert!(finished);
                slow_done.set(false);
                let next = std::time::Instant::now();
                let (results, (parallel, finished)) = tokio::join!(fanout(&peers, TIMEOUT, transmit), measure());
                if delay_ms != 0 {
                    assert!(!finished);
                }
                assert_eq!(results.iter().filter(|(_, r)| r.is_ok()).count(), 1);
                eprintln!(
                    "gateway delay_ms={delay_ms} trial={trial} healthy_us_serial={} total_us_serial={} healthy_us_parallel={} total_us_parallel={}",
                    (serial - start).as_micros(),
                    (next - start).as_micros(),
                    (parallel - next).as_micros(),
                    next.elapsed().as_micros()
                );
            }
        }
    }

    #[tokio::test]
    async fn partial_retention_resume_reorg_and_original_send_budget() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let second = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peers = vec![first.local_addr().unwrap(), second.local_addr().unwrap()];
        let frame = b"MNR3-one-original".to_vec();
        let h = Hash64::from_u64_word;
        let mut work = Delivery {
            root: root.into(),
            peers: peers.clone(),
            pending: peers.clone(),
            frame: frame.clone(),
            state: Progress::load(root, &frame, h(1), 2, |_, _| false).unwrap(),
        };
        assert_eq!(reserve_worker_send(root, &frame, 0).unwrap(), SendPermit::Ready);
        let (outcomes, _, _) = tokio::join!(
            fanout(&peers, TIMEOUT, |p| send(p, &frame, &|| Ok(()))),
            async {
                let (mut socket, _) = first.accept().await.unwrap();
                let mut bytes = vec![0; frame.len()];
                socket.read_exact(&mut bytes).await.unwrap();
                assert_eq!(bytes, frame);
                // A disconnect before acknowledgement cannot be cached.
            },
            collector(&second, &frame)
        );
        assert!(work.record(outcomes).is_err());
        let saved = Progress::load(root, &frame, h(2), 2, |a, b| a == h(1) && b == h(2)).unwrap();
        assert_eq!(saved.retained, &peers[1..]);
        assert!(Progress::load(root, &frame, h(3), 2, |_, _| false).unwrap().retained.is_empty());
        assert!(Progress::load(root, &frame, h(1), 3, |_, _| true).unwrap().retained.is_empty());
        assert!(Progress::load(root, b"MNM3", h(1), 2, |_, _| true).unwrap().retained.is_empty());
        assert_eq!(reserve_worker_send(root, &frame, 999).unwrap(), SendPermit::Backoff);
        assert_eq!(reserve_worker_send(root, &frame, 1000).unwrap(), SendPermit::Ready);
        let retry: Vec<_> = peers.iter().copied().filter(|p| !saved.retained.contains(p)).collect();
        assert_eq!(retry, &peers[..1]);
        let (results, _) = tokio::join!(fanout(&retry, TIMEOUT, |p| send(p, &frame, &|| Ok(()))), collector(&first, &frame));
        work.state = saved;
        work.record(results).unwrap();
        assert_eq!(Progress::load(root, &frame, h(2), 2, |_, _| false).unwrap().retained, peers);
        for at in [3000, 7000, 15000] {
            assert_eq!(reserve_worker_send(root, &frame, at).unwrap(), SendPermit::Ready);
        }
        assert_eq!(reserve_worker_send(root, &frame, 99999).unwrap(), SendPermit::Exhausted);
    }

    #[tokio::test]
    async fn changed_tip_after_connect_exposes_no_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = listener.local_addr().unwrap();
        let stale = || Err(io::ErrorKind::WouldBlock.into());
        let (result, read) = tokio::join!(send(peer, b"MNR3-original", &stale), async {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket.read(&mut [0; 1]).await.unwrap()
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(read, 0);
    }

    #[tokio::test]
    async fn timeout_cancels_only_the_unresponsive_peer() {
        let peers = ["127.0.0.1:1".parse().unwrap(), "127.0.0.1:2".parse().unwrap()];
        let results = fanout(&peers, TIMEOUT, |peer| async move {
            if peer.port() == 1 {
                std::future::pending::<()>().await
            }
            Ok(())
        })
        .await;
        assert_eq!(results[0].0, peers[1]);
        assert_eq!(results[1].1.as_ref().unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
