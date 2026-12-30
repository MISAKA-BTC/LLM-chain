//! Wire framing only. This thread has no key, chain view, storage or way to
//! authorize a response. A complete push survives a slow local history read
//! in bounded memory. Interactive routes preserve the original TCP stream.
pub(super) mod minimal;
use crate::palw_tb1_holder::carriage_signing::wire;
use super::{TimedStream, channel_recovery, dealer_routes::SOCKET_TIMEOUT, fast_cycle, freeze_votes, gc2, handover_votes, minimal_review, release_packets, schedule};
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use kaspa_consensus_core::palw_tb1::{
    common_role::handover::authorization::VOTE_BYTES as HANDOVER,
    release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES,
    short_freeze::VOTE_BYTES as FREEZE,
};
use std::{
    collections::VecDeque,
    io::{self, Read},
    net::{TcpListener, TcpStream},
    os::fd::AsRawFd,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const POLL_MS: i32 = 40;
const RECHECK: Duration = Duration::from_millis(POLL_MS as u64);
const PARTIAL: usize = 16;
const PER_LANE: usize = 8;
const LANES: usize = 15;
const CYCLES: usize = 5;
const LEASES: usize = 6;
const BALLOTS: usize = 10;
const SHORT_VOTES: usize = 11;
const APPROVALS: usize = 12;
const MINERS: usize = 13;
const OPENINGS: usize = 14;
const OPENING_LIMIT: usize = 2;
type Header = [u8; 4];

struct Pending {
    material: Option<minimal::Material>,
    socket: TcpStream,
    start: Instant,
    bytes: Vec<u8>,
    used: usize,
    lease: Option<NativeDemandLeaseV1>,
}

struct Ready {
    material: Option<minimal::Material>,
    tag: Header,
    stream: TimedStream,
    // Only an unfinished handshake or a lookup has a queue timeout.
    // Complete statements still have their original native acceptance cut.
    live_until: Option<Instant>,
    started: Instant,
    enqueued: Instant,
}

#[derive(Default)]
struct Inbox {
    lanes: [VecDeque<Ready>; LANES],
    turn: usize,
    ordinary_due: bool,
    last_wake: Option<Instant>,
    buffered_progress: Option<Instant>,
    overflow: u64,
    expired: u64,
    duplicates: u64,
}

impl Inbox {
    fn push(&mut self, item: Ready) {
        let lane = match &item.tag {
            tag if tag == release_packets::TAG => 0,
            tag if tag == release_packets::ORIGINAL_TAG || tag == freeze_votes::ORIGINAL_TAG => 1,
            tag if tag == freeze_votes::TAG => 2,
            tag if tag == handover_votes::TAG => 3,
            [0..=2, _, _, _] => 4,
            // Slow verification of signed packets cannot occupy the
            // interactive dealer handshake queue, or vice versa.
            tag if tag == fast_cycle::TAG && item.live_until.is_none() => SHORT_VOTES,
            tag if tag == fast_cycle::TAG => CYCLES,
            tag if tag == fast_cycle::LEASE_TAG => LEASES,
            tag if tag == schedule::TAG => 7,
            tag if tag == gc2::PUBLIC_TAG => 9,
            tag if tag == gc2::BALLOT_TAG => BALLOTS,
            tag if tag == minimal_review::TAG => APPROVALS,
            tag if tag == minimal_review::MINER_TAG => MINERS,
            tag if tag == channel_recovery::TAG => OPENINGS,
            _ => 8,
        };
        let q = &mut self.lanes[lane];
        let prior = q.len();
        q.retain(|other| other.live_until.is_none_or(|end| item.enqueued < end));
        self.expired = self.expired.saturating_add((prior - q.len()) as u64);
        // Collapse only exact duplicate pushes already awaiting verification.
        // A conflicting signature or changed body is a distinct observation.
        if let Some(bytes) = item.stream.detached_body()
            && q.iter().any(|other| other.tag == item.tag && other.stream.detached_body() == Some(bytes))
        {
            self.duplicates = self.duplicates.saturating_add(1);
            return;
        }
        // A new unauthenticated arrival must not evict a pending vote.
        let limit = if lane == OPENINGS { OPENING_LIMIT } else { PER_LANE };
        if q.len() >= limit {
            self.overflow = self.overflow.saturating_add(1);
            return;
        }
        if item.live_until.is_none() {
            self.buffered_progress = Some(item.enqueued);
        }
        q.push_back(item);
    }

    // A complete statement remains useful after its requester has
    // stopped waiting. Never attach the bytes to a replacement connection.
    fn expire_reply_sockets(&mut self, now: Instant) {
        // An expired dialogue cannot be resumed. Release all such slots
        // even if the holder is still reading history or serving another
        // lane. A complete statement has no socket-dependent expiry.
        for lane in &mut self.lanes {
            let before = lane.len();
            lane.retain(|item| item.live_until.is_none_or(|end| now < end));
            self.expired = self.expired.saturating_add((before - lane.len()) as u64);
        }
        for lane in [SHORT_VOTES, LEASES, APPROVALS, MINERS] {
            for item in &mut self.lanes[lane] {
                if item.live_until.is_none() && now.saturating_duration_since(item.started) >= SOCKET_TIMEOUT {
                    item.stream.detach_buffered_reply();
                }
            }
        }
    }

    // A single coalesced notification may go to a reserved local turn.
    // Re-arm for queued votes and one-way statements too, without granting
    // an extra ingress turn or resetting a socket deadline. During a long
    // import, retained statements cannot wake the holder indefinitely:
    // only a new admission or dequeue renews this short polling window.
    fn wake_due(&mut self, now: Instant) -> bool {
        self.expire_reply_sockets(now);
        if self.last_wake.is_some_and(|last| now.saturating_duration_since(last) < RECHECK) {
            return false;
        }
        let prompt = self.buffered_progress.is_some_and(|at| now.saturating_duration_since(at) < SOCKET_TIMEOUT);
        if !self.lanes.iter().flatten().any(|item| item.live_until.is_some() || prompt) {
            return false;
        }
        self.last_wake = Some(now);
        true
    }

    fn pop(&mut self) -> io::Result<Ready> {
        self.pop_with_clock(Instant::now)
    }

    fn pop_with_clock(&mut self, now: impl Fn() -> Instant) -> io::Result<Ready> {
        self.expire_reply_sockets(now());
        // A gateway waits for a receipt. Allow one prompt ballot,
        // then resume the ordinary rotation at its untouched cursor.
        if !std::mem::take(&mut self.ordinary_due) && let Some(item) = self.lanes[BALLOTS].pop_front() {
            self.ordinary_due = true;
            self.buffered_progress = Some(now());
            return Ok(item);
        }
        for _ in 0..LANES {
            let q = &mut self.lanes[self.turn];
            self.turn = (self.turn + 1) % LANES;
            while let Some(item) = q.pop_front() {
                let now = now();
                if item.live_until.is_none_or(|end| now < end) {
                    self.buffered_progress = Some(now);
                    return Ok(item);
                }
                self.expired = self.expired.saturating_add(1);
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Pending {
    // Keep a separate bound inside the existing partial-socket budget once
    // the marker is known. Unidentified prefixes still share PARTIAL.
    fn opening(&self) -> bool {
        self.used >= channel_recovery::TAG.len() && self.bytes.starts_with(channel_recovery::TAG)
    }

    // Read only the public request prefix sent unconditionally before the
    // first response. No custody exchange or challenge is attempted here.
    #[cfg(test)]
    fn advance(&mut self, pushes: gc2::PushPolicy, limits: Option<&minimal::Limits>, recover_channels: bool) -> io::Result<Option<Header>> {
        self.advance_with(Some(pushes), limits, recover_channels, None)
    }

    fn advance_with(&mut self, pushes: Option<gc2::PushPolicy>, limits: Option<&minimal::Limits>,
                    recover_channels: bool, carriage: Option<&wire::Rx>) -> io::Result<Option<Header>> {
        loop {
            if self.start.elapsed() >= SOCKET_TIMEOUT {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if self.used < self.bytes.len() {
                match self.socket.read(&mut self.bytes[self.used..]) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => self.used += n,
                    Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => return Ok(None),
                    Err(e) => return Err(e),
                }
                if self.used < self.bytes.len() { return Ok(None); }
            }
            let tag: Header = self.bytes[..4].try_into().unwrap();
            let original = &tag == release_packets::ORIGINAL_TAG || &tag == freeze_votes::ORIGINAL_TAG;
            let prefix = if original { 4 + 64 } else { 4 };
            let target = if wire::handles(&tag) {
                let channel = carriage.ok_or(io::ErrorKind::PermissionDenied)?;
                channel.extent(&self.bytes, self.socket.peer_addr()?.ip())?
            } else if pushes.is_none() {
                return Err(io::ErrorKind::PermissionDenied.into());
            } else if &tag == release_packets::TAG || &tag == release_packets::ORIGINAL_TAG {
                let base = prefix + 5;
                if self.used < base {
                    base
                } else {
                    let n = u16::from_be_bytes([self.bytes[base-2], self.bytes[base-1]]) as usize;
                    if !(1..=MAX_SUCCESSOR_PACKET_BYTES).contains(&n) {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    base + n
                }
            } else if &tag == freeze_votes::TAG || &tag == freeze_votes::ORIGINAL_TAG {
                prefix + 2 + 64 + FREEZE
            } else if &tag == handover_votes::TAG {
                prefix + 2 + 64 + HANDOVER
            } else if &tag == fast_cycle::TAG {
                4 + fast_cycle::request_extent(&self.bytes[4..])
            } else if &tag == fast_cycle::LEASE_TAG {
                if self.used < 8 {
                    8
                } else {
                    let n = u32::from_be_bytes(self.bytes[4..8].try_into().unwrap()) as usize;
                    if !(1..=fast_cycle::CONSENT_LIMIT).contains(&n) { return Err(io::ErrorKind::InvalidData.into()); }
                    8 + n
                }
            } else if &tag == channel_recovery::TAG {
                if !recover_channels { return Err(io::ErrorKind::PermissionDenied.into()); }
                // Only the holder may resolve the assignment and commitment.
                tag.len() + channel_recovery::REQUEST_BYTES
            } else if &tag == schedule::TAG {
                4 + 64 + 3 + if self.bytes.get(68) == Some(&schedule::FETCH) { 64 } else { 0 }
            } else if &tag == gc2::PUBLIC_TAG || &tag == gc2::BALLOT_TAG {
                let (target, body) = pushes.ok_or(io::ErrorKind::PermissionDenied)?.extent(&tag, &self.bytes)?;
                if body && self.used < target {
                    self.lease = reserve_native_pending_requests_v1(target as u64)
                        .map_err(|_| io::ErrorKind::WouldBlock)?;
                    self.bytes.reserve_exact(target - self.used);
                }
                target
            } else if &tag == gc2::TAG || &tag == gc2::CROSS_TAG {
                4 + 64 + 64 + 2 + usize::from(&tag == gc2::CROSS_TAG)
            } else if &tag == minimal_review::TAG || &tag == minimal_review::MINER_TAG {
                let limits = limits.ok_or(io::ErrorKind::PermissionDenied)?;
                if self.used == 8 {
                    if self.material.is_none() {
                        self.material = Some(limits.begin(&tag, self.bytes[4..8].try_into().unwrap())?);
                    }
                    let body = self.material.as_mut().ok_or(io::ErrorKind::InvalidData)?;
                    return Ok(body.advance(&mut self.socket)?.then_some(tag));
                }
                8
            } else if gc2::handles(&tag) || (tag[0] <= 2 && tag[1] < 4 && tag[2] < 4
                && tag[1] != tag[2] && tag[3] <= 4)
            {
                4
            } else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            if self.used == target { return Ok(Some(tag)); }
            // Reserve before growing past a fixed route or length prefix.
            // The lease follows the buffered request through parsing.
            if (&tag == fast_cycle::TAG && self.used > 4)
                || (&tag == fast_cycle::LEASE_TAG && self.used == 8)
                || (wire::handles(&tag) && self.used == wire::PREFIX)
            {
                self.lease = reserve_native_pending_requests_v1(target as u64)
                    .map_err(|_| io::ErrorKind::WouldBlock)?;
                self.bytes.reserve_exact(target - self.used);
            }
            self.bytes.resize(target, 0);
            if let Some(lease) = &self.lease { lease.materialized_v1(); }
        }
    }

    fn finish(mut self, tag: Header) -> io::Result<Ready> {
        let remaining = SOCKET_TIMEOUT.checked_sub(self.start.elapsed()).ok_or(io::ErrorKind::TimedOut)?;
        self.bytes.drain(..4);
        let body = self.bytes;
        // These requests carry a complete statement. Local history work
        // must not erase it after the peer met the wire deadline. Keep
        // each original reply socket, even for byte-identical requests.
        // The large Minimal body stays in its allocation. Only the four
        // length bytes are held by the corresponding receipt channel.
        if self.material.is_some() || &tag == gc2::BALLOT_TAG || &tag == fast_cycle::LEASE_TAG
            || (&tag == fast_cycle::TAG && fast_cycle::buffered_vote(&body))
        {
            let stream = TimedStream::new(self.socket, remaining)?.with_buffered_request(body, self.lease);
            return Ok(Ready { material: self.material, started: self.start, enqueued: Instant::now(), tag, stream, live_until: None });
        }
        if wire::handles(&tag) || [release_packets::TAG, release_packets::ORIGINAL_TAG, freeze_votes::TAG, freeze_votes::ORIGINAL_TAG,
            handover_votes::TAG, gc2::PUBLIC_TAG].contains(&&tag) {
            return Ok(Ready { material: self.material, started: self.start, enqueued: Instant::now(), tag, stream: TimedStream::received(body, self.lease), live_until: None });
        }
        let stream = TimedStream::new(self.socket, remaining)?.with_prefix(body);
        Ok(Ready { material: self.material, started: self.start, enqueued: Instant::now(), tag, stream, live_until: Some(self.start + SOCKET_TIMEOUT) })
    }
}

pub(super) struct Listener {
    pub(super) carriage: Arc<std::sync::OnceLock<wire::Rx>>,
    inbox: Arc<Mutex<Inbox>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub(super) fn start(
        listener: TcpListener, pushes: Option<gc2::PushPolicy>, limits: Option<minimal::Limits>, wake: super::dial::Wake, recover_channels: bool,
    ) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, shutdown) = (inbox.clone(), stop.clone());
        let carriage = Arc::new(std::sync::OnceLock::<wire::Rx>::new());
        let enabled = carriage.clone();
        let thread = thread::Builder::new().name("tb1-ingress".into()).spawn(move || {
            let mut peers = Vec::<Pending>::with_capacity(PARTIAL);
            let mut fds = Vec::with_capacity(PARTIAL + 1);
            while !shutdown.load(Ordering::Acquire) {
                fds.clear();
                let poll_in = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                for pending in &peers { fds.push(poll_in(pending.socket.as_raw_fd())); }
                if peers.len() < PARTIAL { fds.push(poll_in(listener.as_raw_fd())); }
                // SAFETY: all descriptors remain owned until poll returns.
                let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, POLL_MS) };
                if n < 0 {
                    if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                        thread::sleep(RECHECK);
                    }
                    continue;
                }
                let accepting = fds.len() > peers.len() && fds[peers.len()].revents != 0;
                for i in (0..peers.len()).rev() {
                    if fds[i].revents == 0 && peers[i].start.elapsed() < SOCKET_TIMEOUT { continue; }
                    match peers[i].advance_with(pushes, limits.as_ref(), recover_channels, enabled.get()) {
                        Ok(None) => {
                            let carrying = |p: &Pending| p.used >= 4 && wire::handles(&p.bytes[..4]);
                            if (peers[i].opening() && peers.iter().filter(|p| p.opening()).count() > OPENING_LIMIT)
                                || (carrying(&peers[i]) && peers.iter().filter(|p| carrying(p)).count() > PARTIAL / 2)
                            {
                                peers.swap_remove(i);
                            }
                        }
                        Err(_) => { peers.swap_remove(i); }
                        Ok(Some(tag)) => {
                            if let Ok(item) = peers.swap_remove(i).finish(tag) {
                                if wire::handles(&tag) {
                                    if let Some(channel) = enabled.get() { channel.push(tag, item.stream); }
                                    continue;
                                }
                                let Ok(mut queue) = shared.lock() else { return };
                                queue.push(item);
                            }
                        }
                    }
                }
                // Include all newly framed requests in this pass. Retry a
                // contended hint on the next poll, outside the socket I/O.
                let prompt = shared.try_lock().is_ok_and(|mut queue| queue.wake_due(Instant::now()));
                if prompt { wake.notify_one(); }
                if accepting {
                    for _ in peers.len()..PARTIAL {
                        let socket = match listener.accept() {
                            Ok((socket, _)) => socket,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(_) => { thread::sleep(RECHECK); break; }
                        };
                        if socket.set_nonblocking(true).is_ok() {
                            peers.push(Pending { material: None, socket, start: Instant::now(), bytes: vec![0;4], used: 0, lease: None });
                        }
                    }
                }
            }
        })?;
        Ok(Self { carriage, inbox, stop, thread: Some(thread) })
    }

    // A normal ROLE seat may have no independent schedule, lease or
    // GC2 profile. A queued request still deserves the early path. Never
    // consume a slot here: the caller may owe a local turn first.
    pub(super) fn waiting(&self) -> bool {
        self.inbox.lock().map_or(true, |queue| queue.lanes.iter().any(|q| !q.is_empty()))
    }

    pub(super) fn accept(&self) -> io::Result<(TimedStream, Header, Option<minimal::Material>)> {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(io::Error::other("TB1 ingress worker stopped"));
        }
        let (item, counters) = {
            let mut queue = self.inbox.lock().map_err(|_| io::Error::other("TB1 ingress queue unavailable"))?;
            (queue.pop(), [std::mem::take(&mut queue.overflow), std::mem::take(&mut queue.expired),
                std::mem::take(&mut queue.duplicates)])
        };
        // Logging never holds the socket queue lock or the receiver thread.
        if super::timing::enabled() {
            for (metric, count) in ["ingress_overflow_count", "ingress_expired_count", "ingress_duplicate_count"]
                .into_iter().zip(counters)
            {
                if count != 0 { super::timing::sample(metric, u128::from(count)); }
            }
        }
        let item = item?;
        if super::timing::enabled() {
            if item.material.is_some() {
                super::timing::sample("minimal_material_read_us", item.enqueued.duration_since(item.started).as_micros());
            }
            super::timing::sample("ingress_frame_us", item.enqueued.duration_since(item.started).as_micros());
            super::timing::sample("ingress_queue_us", item.enqueued.elapsed().as_micros());
        }
        Ok((item.stream, item.tag, item.material))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() { let _ = handle.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Model queue delay without sleeping or widening any receive deadline.
    fn complete(tag: &Header, body: &[u8]) -> (Ready, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        let bytes = [tag.as_slice(), body].concat();
        let request = Pending { material: None, socket, used: bytes.len(), bytes, start: Instant::now(), lease: None };
        (request.finish(*tag).unwrap(), peer)
    }

    #[test]
    fn simultaneous_handshakes_rearm_across_reserved_local_turns() {
        use super::super::dealer_routes::{IngressTurn, IngressTurns};

        let mut turns = IngressTurns::default();
        assert_eq!(turns.next(true), IngressTurn::Early);
        assert_eq!(turns.accept_early(Ok(())).unwrap(), Some(()));
        let mut queue = Inbox::default();
        let routes: Vec<_> = (0..PER_LANE).map(|i| [0, 0, 1 + (i % 3) as u8, (i / 3) as u8]).collect();
        for route in &routes {
            queue.push(complete(route, &[]).0);
        }
        let start = Instant::now();
        let mut now = start;
        for route in routes {
            assert!(queue.wake_due(now));
            // Receiving a wake is not evidence of service. Leave the
            // cursor and request in place across the local-only turn.
            assert_eq!(turns.next(true), IngressTurn::LocalFirst);
            assert!(!queue.wake_due(now + RECHECK / 2));
            now += RECHECK;
            assert!(queue.wake_due(now));
            assert_eq!(turns.next(true), IngressTurn::Early);
            assert_eq!(turns.accept_early(queue.pop()).unwrap().unwrap().tag, route);
            now += RECHECK;
        }
        assert!(now < start + SOCKET_TIMEOUT);
        assert!(!queue.wake_due(now));
        assert_eq!((queue.expired, queue.overflow), (0, 0));
    }

    #[test]
    fn changing_lanes_or_refilling_an_empty_queue_cannot_bypass_wake_interval() {
        let mut queue = Inbox::default();
        queue.push(complete(&[0, 0, 1, 0], &[]).0);
        let now = Instant::now();
        assert!(queue.wake_due(now));
        queue.pop().unwrap();
        let (opening, _peer) = complete(channel_recovery::TAG, &[3; channel_recovery::REQUEST_BYTES]);
        queue.push(opening);
        assert!(!queue.wake_due(now));
        assert!(!queue.wake_due(now + RECHECK - Duration::from_nanos(1)));
        assert!(queue.wake_due(now + RECHECK));
        assert_eq!(&queue.pop().unwrap().tag, channel_recovery::TAG);
    }

    #[test]
    fn dialogue_deadlines_run_across_all_lanes_without_consuming_signed_pushes() {
        let mut queue = Inbox::default();
        let body = [0, 0, 0, 1, 7];
        let (consent, _peer) = complete(fast_cycle::LEASE_TAG, &body);
        let cut = consent.enqueued + SOCKET_TIMEOUT;
        queue.push(consent);
        for tag in [[0, 0, 1, 0], *schedule::TAG, *gc2::TAG, *channel_recovery::TAG] {
            let (mut item, _peer) = complete(&tag, &[]);
            assert!(item.live_until.is_some());
            item.live_until = Some(cut);
            queue.push(item);
        }
        assert!(queue.wake_due(cut - RECHECK));
        assert!(!queue.wake_due(cut));
        assert!(!queue.wake_due(cut + RECHECK));
        assert_eq!(queue.expired, 4);
        let retained = queue.pop().unwrap();
        assert_eq!(&retained.tag, fast_cycle::LEASE_TAG);
        assert_eq!(retained.stream.detached_body(), Some(body.as_slice()));
        assert!(queue.pop().is_err());
    }

    #[test]
    fn coalesced_ballots_still_leave_room_for_local_work_and_one_way_releases() {
        use super::super::dealer_routes::{IngressTurn, IngressTurns};
        let mut queue = Inbox::default();
        let mut turns = IngressTurns::default();
        // One prompt ballot is followed by a local turn. The ordinary
        // cursor must still serve the detached release before another ballot.
        for value in [1, 2] {
            queue.push(complete(gc2::BALLOT_TAG, &[value]).0);
        }
        queue.push(complete(release_packets::TAG, &[7]).0);
        let now = Instant::now();
        assert!(queue.wake_due(now));
        assert!(!queue.wake_due(now));
        assert_eq!(turns.next(true), IngressTurn::Early);
        let first = turns.accept_early(queue.pop()).unwrap().unwrap();
        assert_eq!(&first.tag, gc2::BALLOT_TAG);
        assert!(queue.wake_due(now + RECHECK));
        assert_eq!(turns.next(true), IngressTurn::LocalFirst);
        assert!(queue.wake_due(now + 2 * RECHECK));
        assert_eq!(turns.next(true), IngressTurn::Early);
        let next = turns.accept_early(queue.pop()).unwrap().unwrap();
        assert_eq!(&next.tag, release_packets::TAG);
        assert_eq!(next.stream.detached_body(), Some(&[7u8][..]));
        assert!(queue.wake_due(now + 3 * RECHECK));
        assert_eq!(&queue.pop().unwrap().tag, gc2::BALLOT_TAG);
        assert!(!queue.wake_due(now + 4 * RECHECK));
    }

    #[test]
    fn stalled_import_stops_fast_wakes_without_dropping_or_renewing_duplicate_pushes() {
        let mut queue = Inbox::default();
        queue.push(complete(release_packets::TAG, &[7]).0);
        queue.push(complete(release_packets::TAG, &[8]).0);
        let at = queue.buffered_progress.unwrap();
        assert!(queue.wake_due(at));
        assert!(queue.wake_due(at + RECHECK));
        let (mut duplicate, _) = complete(release_packets::TAG, &[7]);
        duplicate.enqueued = at + SOCKET_TIMEOUT;
        queue.push(duplicate);
        assert_eq!(queue.duplicates, 1);
        let resume = at + SOCKET_TIMEOUT;
        assert!(!queue.wake_due(resume));
        assert_eq!(queue.pop_with_clock(|| resume).unwrap().stream.detached_body(), Some(&[7u8][..]));
        assert!(queue.wake_due(resume + RECHECK));
        assert_eq!(queue.pop_with_clock(|| resume + RECHECK).unwrap().stream.detached_body(), Some(&[8u8][..]));
        assert!(!queue.wake_due(resume + 2 * RECHECK));
        assert_eq!(queue.expired, 0);
    }

    #[test]
    fn complete_votes_keep_individual_channels_but_handshakes_still_expire() {
        let mut queue = Inbox::default();
        let mut route = vec![0; fast_cycle::request_extent(&[])];
        let (mut interactive, _peer) = complete(fast_cycle::TAG, &route);
        assert!(interactive.live_until.is_some());
        interactive.live_until = Some(Instant::now());
        queue.push(interactive);
        *route.last_mut().unwrap() = 254;
        assert!(!fast_cycle::buffered_vote(&route));
        route.resize(fast_cycle::request_extent(&route), 1);
        for (tag, body) in [(fast_cycle::TAG, route.as_slice()), (fast_cycle::LEASE_TAG, &[0, 0, 0, 1, 9][..])] {
            let (first, _one) = complete(tag, body);
            let (second, _two) = complete(tag, body);
            assert!(first.live_until.is_none());
            queue.push(first);
            queue.push(second);
            let now = queue.last_wake.map_or_else(Instant::now, |last| last + RECHECK);
            assert!(queue.wake_due(now));
            assert!(!queue.wake_due(now));
            for _ in 0..2 {
                let mut ready = queue.pop().unwrap();
                assert_eq!(&ready.tag, tag);
                let mut received = vec![0; body.len()];
                ready.stream.read_exact(&mut received).unwrap();
                assert_eq!(received, body);
                assert!(ready.stream.detached_body().is_none());
            }
        }
        assert_eq!(queue.expired, 1);
        assert_eq!(queue.duplicates, 0);
        assert!(queue.pop().is_err());
    }

    #[test]
    fn expired_reply_keeps_complete_consent_bytes_for_native_review() {
        let body = [0, 0, 0, 2, 4, 8];
        let (ready, _peer) = complete(fast_cycle::LEASE_TAG, &body);
        let end = ready.started + SOCKET_TIMEOUT;
        let mut queue = Inbox::default();
        queue.push(ready);
        queue.expire_reply_sockets(end);
        queue.expire_reply_sockets(end);
        let mut item = queue.pop().unwrap();
        assert_eq!(item.stream.detached_body(), Some(body.as_slice()));
        let mut actual = [0; 6];
        item.stream.read_exact(&mut actual).unwrap();
        assert_eq!(actual, body);
        assert_eq!(queue.expired, 0);
    }

    #[test]
    fn buffered_vote_capacity_is_separate_from_handshakes() {
        let mut queue = Inbox::default();
        let mut route = vec![0; fast_cycle::request_extent(&[])];
        let (interactive, _peer) = complete(fast_cycle::TAG, &route);
        *route.last_mut().unwrap() = 254;
        route.resize(fast_cycle::request_extent(&route), 1);
        for _ in 0..=PER_LANE {
            queue.push(complete(fast_cycle::TAG, &route).0);
        }
        queue.push(interactive);
        assert_eq!(queue.lanes[SHORT_VOTES].len(), PER_LANE);
        assert_eq!(queue.lanes[CYCLES].len(), 1);
        assert_eq!(queue.overflow, 1);
    }

    fn opening_pair() -> (Pending, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        socket.set_nonblocking(true).unwrap();
        peer.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
        (Pending { material: None, socket, start: Instant::now(), bytes: vec![0; 4], used: 0, lease: None }, peer)
    }

    #[test]
    fn carriage_needs_an_approved_receiver_and_bootstrap_never_handles_regular_requests() {
        use std::io::Write;
        for (tag, policy) in [(*b"TBC1", Some(gc2::PushPolicy::default())), (*b"TBP1", Some(gc2::PushPolicy::default())),
                              (*release_packets::TAG, None)] {
            let (mut item, mut sender) = opening_pair();
            sender.write_all(&tag).unwrap();
            loop {
                match item.advance_with(policy, None, false, None) {
                    Ok(None) => std::thread::yield_now(),
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => break,
                    other => panic!("unapproved listener result: {other:?}"),
                }
            }
            assert_eq!(item.bytes.len(), 4);
        }
    }

    #[test]
    fn disabled_opening_rejects_at_tag_before_growing_the_frame() {
        use std::io::Write;
        let (mut item, mut sender) = opening_pair();
        sender.write_all(channel_recovery::TAG).unwrap();
        loop {
            match item.advance(Default::default(), None, false) {
                Ok(None) => std::thread::yield_now(),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => break,
                other => panic!("unexpected disabled lookup result: {other:?}"),
            }
        }
        assert_eq!(item.bytes.len(), 4);
        assert_eq!(item.used, 4);
    }

    #[test]
    fn fragmented_opening_keeps_its_original_deadline_and_reply_socket() {
        use std::io::Write;
        let (mut item, mut sender) = opening_pair();
        let frame = [channel_recovery::TAG.as_slice(), &[17; 194]].concat();
        let start = item.start;
        let mut from = 0;
        for end in [2, 4, 197] {
            sender.write_all(&frame[from..end]).unwrap();
            while item.used < end {
                assert!(item.advance(Default::default(), None, true).unwrap().is_none());
                std::thread::yield_now();
            }
            from = end;
        }
        sender.write_all(&frame[from..]).unwrap();
        let tag = loop {
            if let Some(tag) = item.advance(Default::default(), None, true).unwrap() { break tag; }
            std::thread::yield_now();
        };
        assert_eq!(&tag, channel_recovery::TAG);
        let mut ready = item.finish(tag).unwrap();
        assert_eq!(ready.live_until, Some(start + SOCKET_TIMEOUT));
        assert!(ready.material.is_none() && ready.stream.detached_body().is_none());
        let mut body = [0; 194];
        ready.stream.read_exact(&mut body).unwrap();
        assert_eq!(body, [17; 194]);
        ready.stream.write_all(b"A").unwrap();
        let mut reply = [0];
        sender.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"A");
    }

    #[test]
    fn partial_opening_needs_the_last_byte_before_timeout() {
        let (mut item, sender) = opening_pair();
        item.bytes = [channel_recovery::TAG.as_slice(), &[0; 194]].concat();
        item.used = item.bytes.len() - 1;
        assert!(item.opening());
        assert!(item.advance(Default::default(), None, true).unwrap().is_none());
        item.start = Instant::now() - SOCKET_TIMEOUT;
        assert_eq!(item.advance(Default::default(), None, true).unwrap_err().kind(), io::ErrorKind::TimedOut);
        drop(sender);
    }

    #[test]
    fn opening_lookups_have_two_independent_slots_and_expire_without_displacing_handshakes() {
        let mut queue = Inbox::default();
        let body = [7; channel_recovery::REQUEST_BYTES];
        let mut peers = Vec::new();
        for _ in 0..3 {
            let (ready, peer) = complete(channel_recovery::TAG, &body);
            peers.push(peer);
            queue.push(ready);
        }
        assert_eq!(queue.lanes[OPENINGS].len(), 2);
        assert_eq!((queue.overflow, queue.duplicates), (1, 0));
        let (normal, _peer) = complete(&[0, 0, 1, 0], &[]);
        queue.push(normal);
        assert_eq!(queue.pop().unwrap().tag, [0, 0, 1, 0]);
        let cut = queue.lanes[OPENINGS].back().unwrap().live_until.unwrap();
        queue.expire_reply_sockets(cut);
        assert!(queue.lanes[OPENINGS].is_empty());
        assert_eq!(queue.expired, 2);
    }

    #[test]
    fn minimal_gateway_body_is_complete_before_history_and_reuses_its_allocation() {
        use crate::palw_tb1_holder::minimal_wire::Kind;
        use kaspa_consensus_core::palw_minimal_review_v1::miner::MINER_ADMISSION_TAG;
        use std::io::Write;

        let mut payload = MINER_ADMISSION_TAG.to_vec();
        payload.resize(10_000, 42);
        let frame = Kind::Miner.encode(&payload, 10_000).unwrap();
        let limits = minimal::Limits::new(10_000, 10_000);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut item = Pending {
            material: None, socket, start: Instant::now(), bytes: vec![0; 4], used: 0, lease: None,
        };
        sender.write_all(&frame[..7]).unwrap();
        assert!(item.advance(Default::default(), Some(&limits), false).unwrap().is_none());
        assert!(item.material.is_none());
        sender.write_all(&frame[7..]).unwrap();
        let tag = loop {
            if let Some(tag) = item.advance(Default::default(), Some(&limits), false).unwrap() { break tag; }
            std::thread::yield_now();
        };
        assert_eq!(&tag, minimal_review::MINER_TAG);
        let mut queue = Inbox::default();
        let ready = item.finish(tag).unwrap();
        let end = ready.started + SOCKET_TIMEOUT;
        queue.push(ready);
        assert!(queue.wake_due(Instant::now()));
        assert!(limits.begin(&tag, 16u32.to_le_bytes()).is_err());
        queue.expire_reply_sockets(end);
        let ready = queue.pop().unwrap();
        assert!(ready.stream.detached_body().is_some());
        let body = ready.material.unwrap();
        let original = body.payload().unwrap().as_ptr();
        let (stored, _memory) = body.into_journal();
        assert_eq!(original, stored.as_ptr());
        assert_eq!(stored, payload);
        assert!(limits.begin(&tag, 16u32.to_le_bytes()).is_ok());
    }
}
