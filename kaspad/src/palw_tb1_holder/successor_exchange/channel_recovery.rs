//! Opportunistic recovery of an already committed public opening. Only
//! the normal selected worker can enqueue demand. No credentials, private
//! state or authority are sent to a peer or a network thread.
mod body;
mod prefetch;
mod incoming;
mod query;
mod turns;
pub(super) use query::Query;

use super::{
    ConsensusApi, Hash64, Settings, TimedStream, check_peers, dial,
    funding::bounded_packet,
    handover_votes::current,
    response::{Frame, Replies},
    retain_once, timing,
};
use std::{
    collections::VecDeque,
    io::{self, Read},
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"TKO1";
pub(super) const REQUEST_BYTES: usize = 194;
const KEY_BYTES: usize = 2592;
const LIMIT: usize = 24;
const INTERVAL: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_secs(1);
const LIFETIME: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Request {
    query: Query,
    import: u64,
    peers: [SocketAddr; 4],
    local: usize,
}

struct Waiting {
    request: Request,
    first: usize,
    attempts: usize,
    after: Instant,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Waiting>,
    rotation: usize,
    prefetch: turns::Turns,
}

impl Queue {
    fn expire(&mut self, import: u64, now: Instant) {
        self.waiting.retain(|row| row.request.import == import && now < row.expires);
    }

    fn enqueue(&mut self, request: Request, now: Instant) {
        self.expire(request.import, now);
        // A repeated observation never resets the original rotation or age.
        if self.waiting.len() < LIMIT && !self.waiting.iter().any(|row| row.request == request) {
            // Spread first attempts across the three remote seats. A run
            // of missing keys must not all start at the same offline host.
            self.waiting.push_back(Waiting { request, first: self.rotation, attempts: 0, after: now, expires: now + LIFETIME });
            self.rotation = (self.rotation + 1) % 3;
        }
    }

    fn take(&mut self, import: u64, now: Instant) -> Option<(Request, usize)> {
        self.expire(import, now);
        let index = self.waiting.iter().position(|row| row.after <= now)?;
        let mut row = self.waiting.remove(index)?;
        let request = row.request;
        let peer = (request.local + 1 + (row.first + row.attempts) % 3) % 4;
        row.attempts += 1;
        if row.attempts < 3 {
            row.after = now + RETRY;
            self.waiting.push_back(row);
        }
        Some((request, peer))
    }

    fn forget(&mut self, request: Request) {
        self.waiting.retain(|row| row.request != request);
    }
}

impl Settings {
    pub(super) fn recovers_channels(&self) -> bool {
        matches!(self, Self::Follow(peers) if peers.recover_channel_openings)
    }

    fn queue(&self) -> io::Result<std::sync::MutexGuard<'_, Queue>> {
        let Self::Follow(directory) = self else { return Err(io::ErrorKind::PermissionDenied.into()) };
        directory.missing_channels.lock().map_err(|_| io::Error::other("TB1 public opening queue unavailable"))
    }

    pub(super) fn request_channel(&self, query: Query, import: u64, peers: [SocketAddr; 4], local: usize) -> io::Result<bool> {
        if !self.recovers_channels() {
            return Ok(false);
        }
        let Self::Follow(directory) = self else { return Ok(false) };
        check_peers(&peers)?;
        // Addresses were derived with CommonPeers::route for the original
        // roster. Nothing in the request or the response names a destination.
        if peers.get(local) != Some(&directory.listen)
            || peers.iter().enumerate().any(|(i, address)| {
                i != local
                    && (address.ip().to_canonical().is_unspecified()
                        || address.ip().to_canonical().is_multicast()
                        || !directory.endpoints.values().any(|v| v == address))
            })
        {
            return Err(io::Error::other("invalid TB1 public opening recovery route"));
        }
        Query::decode(&query.encode())?;
        self.queue()?.enqueue(Request { query, import, peers, local }, Instant::now());
        Ok(true)
    }
}

fn cache_name(query: Query) -> String {
    format!("channel-{}.pub", query.commitment)
}

fn cached(root: &Path, query: Query) -> io::Result<Option<Vec<u8>>> {
    let bytes = bounded_packet(&root.join(cache_name(query)), KEY_BYTES)?;
    if bytes.as_ref().is_some_and(|key| !query.matches(key)) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "stored TB1 channel differs from commitment"));
    }
    Ok(bytes)
}

fn install(root: &Path, query: Query, bytes: &[u8], selected: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if !query.matches(bytes) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "peer supplied a different TB1 channel"));
    }
    let existing = cached(root, query)?;
    selected()?;
    if existing.is_none() {
        retain_once(root, &cache_name(query), bytes)?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Worker {
    import: Option<u64>,
    dials: dial::Dials<Request>,
    lookups: Replies<Request>,
    answers: Replies<()>,
    next_fetch: Option<Instant>,
    next_answer: Option<Instant>,
    incoming: incoming::Preparation,
}

impl Worker {
    pub(super) fn cancel(&mut self, settings: &Settings) {
        if settings.recovers_channels()
            && let Ok(mut queue) = settings.queue()
        {
            *queue = Queue::default();
        }
        *self = Self::default();
    }

    pub(super) fn pause(&mut self) {
        self.dials.reap();
        self.lookups.pause_writes();
        self.answers.pause_writes();
    }

    pub(super) fn resume(&mut self) -> bool {
        let pending = self.lookups.resume_writes();
        self.answers.resume_writes() || pending
    }

    pub(super) fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
        wake: &dial::Wake,
    ) -> io::Result<()> {
        if self.import.is_some_and(|old| old != import) {
            self.cancel(settings);
        }
        self.import = Some(import);
        self.answers.progress(native);
        self.lookups.progress(native);
        if let Some(reply) = self.lookups.take() {
            let request = reply.key;
            if request.import != import {
                return Ok(());
            }
            let bytes = reply.bytes?;
            install(root, request.query, &bytes, || request.query.selected(native, tip, import))?;
            // A reorg during fsync can leave a public content-addressed
            // opening, never a grant. Normal consumers verify it anew.
            current(native, tip, import)?;
            settings.queue()?.forget(request);
            timing::sample("channel_opening_restored_count", 1);
            return Ok(());
        }
        if let Some(mut dial) = self.dials.take(|_| true) {
            let request = dial.key;
            if request.import != import || request.peers.get(dial.peer) != Some(&dial.address) || dial.peer == request.local {
                return Ok(());
            }
            let peer = dial.peer;
            let permit = dial.permit.take().ok_or(io::ErrorKind::InvalidData)?;
            let bytes = request.query.encode();
            request.query.selected(native, tip, import)?;
            let stream = dial.stream(super::dealer_routes::SOCKET_TIMEOUT)?;
            return self
                .lookups
                .dispatch(native, stream, [TAG, &bytes], Some((peer, request, permit)), move |api| current(api, tip, import));
        }
        // One dial, request tail or reply reader at a time. No lock held
        // across native reads, fsync, socket work or response validation.
        let now = Instant::now();
        if self.dials.pending() || (0..4).any(|i| self.lookups.busy(i)) || self.next_fetch.is_some_and(|t| now < t) {
            return Ok(());
        }
        let next = settings.queue()?.take(import, now);
        let Some((request, peer)) = next else { return Ok(()) };
        self.next_fetch = Some(now + INTERVAL);
        if cached(root, request.query)?.is_some() {
            settings.queue()?.forget(request);
            return Ok(());
        }
        request.query.selected(native, tip, import)?;
        let permit = Frame::Fixed(KEY_BYTES).reserve()?;
        self.dials.start_reserved(request, peer, request.peers[peer], super::dealer_routes::SOCKET_TIMEOUT, wake.clone(), Some(permit))
    }

    // Cache-only service. An inbound request cannot trigger an outbound
    // lookup, a historical block read or access to a secret-bearing path.
    pub(super) fn serve(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
        mut stream: TimedStream,
    ) -> io::Result<()> {
        let now = Instant::now();
        if !settings.recovers_channels() || self.next_answer.is_some_and(|t| now < t) {
            return Ok(());
        }
        self.next_answer = Some(now + INTERVAL);
        let mut body = [0; REQUEST_BYTES];
        stream.read_exact(&mut body)?;
        let query = Query::decode(&body)?;
        query.selected(native, tip, import)?;
        let Some(bytes) = cached(root, query)? else { return Ok(()) };
        self.answers.dispatch(native, stream, [bytes.as_slice()], None, move |api| current(api, tip, import))
    }
}

#[cfg(test)]
mod tests;
