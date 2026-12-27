//! One outstanding response per peer position in each four-seat service.
//! The request and its durable debit stay on the holder thread. A reader
//! cannot initiate network traffic, access native history or publish a vote.
mod writes;
pub(super) use writes::{OneWay, Pushes};
use super::TimedStream;
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use std::{
    io::{self, Read},
    net::{Shutdown, TcpStream},
    thread::{self, JoinHandle},
    time::Instant,
};

pub(super) enum Frame {
    Fixed(usize),
    Length { max: usize, allow_empty: bool },
}

pub(super) struct Reservation {
    frame: Frame,
    lease: Option<NativeDemandLeaseV1>,
}

impl Frame {
    // Admission is checked before debiting a finite send attempt.
    pub(super) fn reserve(self) -> io::Result<Reservation> {
        let max = match &self {
            Self::Fixed(n) | Self::Length { max: n, .. } => *n,
        };
        if max == 0 { return Err(io::ErrorKind::InvalidInput.into()); }
        let lease = reserve_native_pending_requests_v1(max as u64)
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "TB1 reply storage unavailable"))?;
        Ok(Reservation { frame: self, lease })
    }

    fn receive(self, mut stream: impl Read) -> io::Result<Vec<u8>> {
        let length = match self {
            Self::Fixed(n) => n,
            Self::Length { max, allow_empty } => {
                let mut prefix = [0; 4];
                stream.read_exact(&mut prefix)?;
                let n = u32::from_be_bytes(prefix) as usize;
                if n > max || (n == 0 && !allow_empty) {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 response outside request extent"));
                }
                n
            }
        };
        let mut data = vec![0; length];
        stream.read_exact(&mut data)?;
        Ok(data)
    }
}

struct Pending<K> {
    key: K,
    cancel: TcpStream,
    reader: JoinHandle<io::Result<Vec<u8>>>,
    lease: Option<NativeDemandLeaseV1>,
}

pub(super) struct Response<K> {
    pub key: K,
    pub bytes: io::Result<Vec<u8>>,
    pub lease: Option<NativeDemandLeaseV1>,
}

pub(super) struct Replies<K> {
    sending: std::collections::VecDeque<writes::Sending<K>>,
    lanes: [Option<Pending<K>>; 4],
    cursor: usize,
}

impl<K> Default for Replies<K> {
    fn default() -> Self {
        Self { lanes: Default::default(), sending: Default::default(), cursor: 0 }
    }
}

impl<K> Replies<K> {
    pub(super) fn busy(&self, peer: usize) -> bool {
        self.lanes.get(peer).is_none_or(Option::is_some) || self.writing(peer)
    }

    fn start(&mut self, peer: usize, key: K, stream: TimedStream, permit: Reservation) -> io::Result<()> {
        if self.busy(peer) { return Err(io::ErrorKind::WouldBlock.into()); }
        let (cancel, reader) = stream.into_reply()?;
        let Reservation { frame, lease } = permit;
        let reader = thread::Builder::new().name("tb1-reply".into()).spawn(move || {
            let start = Instant::now();
            let bytes = frame.receive(reader);
            super::timing::sample("peer_response_us", start.elapsed().as_micros());
            bytes
        })?;
        self.lanes[peer] = Some(Pending { key, cancel, reader, lease });
        Ok(())
    }

    /// A single completion per poll bounds local parsing and signature work.
    /// A failed peer never holds the cursor on itself.
    pub(super) fn take(&mut self) -> Option<Response<K>> {
        self.take_if(|_| true)
    }

    pub(super) fn take_if(&mut self, accept: impl Fn(&K) -> bool) -> Option<Response<K>> {
        for _ in 0..self.lanes.len() {
            let at = self.cursor;
            self.cursor = (at + 1) % self.lanes.len();
            if self.lanes[at].as_ref().is_some_and(|p| p.reader.is_finished() && accept(&p.key)) {
                let Pending { key, reader, lease, .. } = self.lanes[at].take()?;
                let bytes = reader.join().unwrap_or_else(|_| Err(io::Error::other("TB1 reply reader stopped")));
                // Keep the pending reservation until the holder actually
                // receives the completed buffer. No budget callback runs
                // inside a network read or between fragments.
                if bytes.is_ok() && let Some(owner) = &lease { owner.materialized_v1(); }
                return Some(Response { key, bytes, lease });
            }
        }
        None
    }
}

impl<K> Drop for Replies<K> {
    fn drop(&mut self) {
        for pending in self.lanes.iter().flatten() {
            let _ = pending.cancel.shutdown(Shutdown::Both);
        }
        for pending in self.lanes.iter_mut().filter_map(Option::take) {
            let _ = pending.reader.join();
        }
    }
}
