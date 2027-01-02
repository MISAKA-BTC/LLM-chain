//! One authenticated dealer pair or cross-check per connection. Only the lower slot
//! initiates a connection, in either direction of share delivery. The bounded
//! connect/wait graph therefore never contains a cycle of waiting holders.
use super::*;
use super::successor_exchange::dial::{Dials, Wake};
use kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose;
use misaka_palw_remote::tb1_exposure::vss_link::{BootstrapProgress, BootstrapVssLink, Phase};
use std::{
    io::{IoSlice, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::Instant,
};

// One cumulative budget for socket waits and I/O, including short writes.
// Time spent in the selected-history reader, journals, or local crypto is
// independent of it. Consensus cuts are always checked by the caller.
pub(super) struct TimedStream {
    transport: Transport,
    prefix: io::Cursor<Vec<u8>>,
    deadline: Instant,
    idle_since: Option<Instant>,
    request_cut: Option<Instant>,
    cooperative: bool,
    _received_lease: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}

enum Transport {
    Connected(TcpStream),
    Received(io::Cursor<Vec<u8>>),
}

impl TimedStream {
    pub(super) fn new(socket: TcpStream, timeout: Duration) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        let now = Instant::now();
        Ok(Self { transport: Transport::Connected(socket), prefix: io::Cursor::default(), deadline: now + timeout, idle_since: Some(now), request_cut: None, cooperative: false, _received_lease: None })
    }

    // Only complete one-way messages can be detached. Keep any wire
    // allocation charged until the authenticated parser drops this stream.
    pub(super) fn received(
        bytes: Vec<u8>,
        lease: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
    ) -> Self {
        Self {
            transport: Transport::Received(io::Cursor::new(bytes)), prefix: io::Cursor::default(),
            deadline: Instant::now(), idle_since: None, request_cut: None, cooperative: false, _received_lease: lease,
        }
    }

    // Outbound request already written. No key, owner, or callback is
    // transferred. Count scheduling and short reads against the remaining
    // I/O budget from this handoff until the single response is complete.
    pub(super) fn into_reply(mut self) -> io::Result<(TcpStream, impl Read + Send + 'static)> {
        let Transport::Connected(socket) = &self.transport else {
            return Err(io::ErrorKind::NotConnected.into());
        };
        if self.request_cut.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "unfinished holder request"));
        }
        let cancel = socket.try_clone()?;
        // The holder yielded on short writes. The dedicated reader now
        // polls the same socket to the remaining deadline.
        self.cooperative = false;
        if let Some(idle) = self.idle_since.take() {
            self.deadline = self.deadline.checked_add(idle.elapsed()).ok_or(io::ErrorKind::TimedOut)?;
        }
        Ok((cancel, self))
    }

    // The receiver frames the complete first request, not just its tag.
    // Keep this absolute bound across short writes and local history work.
    pub(super) fn first_write_by(mut self, end: Instant) -> Self {
        self.request_cut = Some(self.request_cut.map_or(end, |old| old.min(end)));
        self
    }

    // Only the route knows where the authenticated exchange begins. A
    // resumed conversation may pass this boundary again. Do not renew I/O.
    pub(super) fn request_sent(&mut self) {
        self.request_cut = None;
    }

    pub(super) fn request_expired(&self, now: Instant) -> bool {
        self.request_cut.is_some_and(|end| now >= end)
    }

    fn expired_request_error(&self) -> io::Error {
        // Cooperative WouldBlock would park a dead stream, TimedOut would
        // penalize the peer for our last local check. Drop this attempt.
        super::successor_exchange::dial::expired_request();
        if self.cooperative { io::ErrorKind::ConnectionAborted.into() } else { io::ErrorKind::WouldBlock.into() }
    }

    // A complete C1 ballot must still answer the particular gateway
    // that sent it. This is a live response channel, not a detached body.
    pub(super) fn with_buffered_request(
        mut self, bytes: Vec<u8>, lease: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
    ) -> Self {
        self._received_lease = lease;
        self.with_prefix(bytes)
    }

    pub(super) fn with_prefix(mut self, bytes: Vec<u8>) -> Self {
        self.prefix = io::Cursor::new(bytes);
        self
    }

    // Called only on a complete, still unread public statement queued by
    // the listener. The body and its native memory lease remain together.
    pub(super) fn detach_buffered_reply(&mut self) {
        if matches!(&self.transport, Transport::Connected(_)) && self.prefix.position() == 0 && !self.prefix.get_ref().is_empty() {
            self.transport = Transport::Received(std::mem::take(&mut self.prefix));
        }
    }

    pub(super) fn detached_body(&self) -> Option<&[u8]> {
        match &self.transport {
            Transport::Received(body) => Some(body.get_ref().as_slice()),
            Transport::Connected(_) => None,
        }
    }

    // A stalled syscall yields the turn. At the end of each owner poll,
    // resume_after_history starts charging the wait until the next turn.
    pub(super) fn cooperative(mut self) -> Self {
        self.cooperative = true;
        self
    }

    // Charge peer waits between polls, but not the intervening inspection
    // of the selected history. Never resurrect an already expired stream.
    pub(super) fn pause_for_history(&mut self, now: Instant) -> bool {
        if self.request_expired(now) {
            super::successor_exchange::dial::expired_request();
            return false;
        }
        if self.deadline <= now { return false; }
        self.idle_since = Some(now);
        true
    }

    pub(super) fn resume_after_history(&mut self) -> bool {
        if self.request_expired(Instant::now()) {
            super::successor_exchange::dial::expired_request();
            return false;
        }
        if let Some(start) = self.idle_since.take() {
            let Some(end) = self.deadline.checked_add(start.elapsed()) else { return false; };
            self.deadline = end;
        }
        true
    }

    fn transfer(&mut self, events: libc::c_short, mut op: impl FnMut(&mut TcpStream) -> io::Result<usize>) -> io::Result<usize> {
        let Transport::Connected(socket) = &mut self.transport else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        if events == libc::POLLIN && self.request_cut.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "read before complete holder request"));
        }
        let now = Instant::now();
        if let Some(idle) = self.idle_since {
            self.deadline = self.deadline.checked_add(now.saturating_duration_since(idle))
                .ok_or(io::ErrorKind::TimedOut)?;
        }
        let end = self.request_cut.map_or(self.deadline, |cut| cut.min(self.deadline));
        let result = if self.cooperative {
            if now >= end { Err(io::ErrorKind::TimedOut.into()) } else { op(socket) }
        } else {
            Self::drive(socket, end, events, &mut op)
        };
        if self.request_cut == Some(end) && matches!(&result, Err(e) if e.kind() == io::ErrorKind::TimedOut)
            && self.request_expired(Instant::now())
        {
            return Err(self.expired_request_error());
        }
        // The holder may still have other grants to authenticate after
        // WouldBlock. Exclude that work too, without moving request_cut.
        if self.cooperative || self.idle_since.is_some() {
            self.idle_since = Some(Instant::now());
        }
        result
    }

    fn ready(socket: &TcpStream, events: libc::c_short, ms: i32) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd { fd: socket.as_raw_fd(), events, revents: 0 };
        // SAFETY: the socket is borrowed throughout this poll. A terminal
        // event also wakes the caller so its I/O can report the error.
        match unsafe { libc::poll(&mut fd, 1, ms) } {
            0 => Ok(false),
            n if n > 0 => Ok(true),
            _ => {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted { Ok(false) } else { Err(err) }
            }
        }
    }

    pub(super) fn writable_now(&self) -> io::Result<bool> {
        if self.request_expired(Instant::now()) {
            return Err(self.expired_request_error());
        }
        match &self.transport {
            Transport::Connected(socket) => Self::ready(socket, libc::POLLOUT, 0),
            Transport::Received(_) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn drive(socket: &mut TcpStream, deadline: Instant, events: libc::c_short,
        op: &mut impl FnMut(&mut TcpStream) -> io::Result<usize>) -> io::Result<usize> {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "TB1 VSS exchange timed out"));
            }
            let ms = remaining.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
            if !Self::ready(socket, events, ms)? { continue; }
            if Instant::now() >= deadline { return Err(io::ErrorKind::TimedOut.into()); }
            match op(socket) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }
}

impl Read for TimedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.prefix.position() < self.prefix.get_ref().len() as u64 {
            return self.prefix.read(buf);
        }
        if let Transport::Received(bytes) = &mut self.transport { return bytes.read(buf); }
        self.transfer(libc::POLLIN, |socket| socket.read(buf))
    }
}

impl Write for TimedStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(libc::POLLOUT, |socket| socket.write(buf))
    }
    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        self.transfer(libc::POLLOUT, |socket| socket.write_vectored(parts))
    }
    fn flush(&mut self) -> io::Result<()> {
        match &mut self.transport {
            Transport::Connected(socket) => socket.flush(),
            Transport::Received(_) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

// A single authorized frame, including its existing tag. Partial writes
// continue on the same TimedStream and never renew the handshake deadline.
#[cfg(test)]
pub(super) fn write_frame<const N: usize>(out: &mut impl Write, parts: [&[u8]; N]) -> io::Result<()> {
    write_checked_frame(out, parts, || Ok(()))
}

// The connection or a short write may have consumed the last eligible
// clock edge. Never restart the frame or renew the socket deadline.
#[cfg(test)]
pub(super) fn write_checked_frame<const N: usize>(
    out: &mut impl Write,
    parts: [&[u8]; N],
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let mut slices = parts.map(IoSlice::new);
    let mut rest = &mut slices[..];
    while rest.iter().any(|part| !part.is_empty()) {
        check()?;
        match out.write_vectored(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => IoSlice::advance_slices(&mut rest, n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

// Never let a stale selection look like transport backpressure. In
// particular, the receipt may be produced after a slow durable write.
pub(super) struct Guarded<'a, F> {
    pub(super) stream: &'a mut TimedStream,
    pub(super) current: &'a F,
}

impl<F: Fn() -> io::Result<()>> Read for Guarded<'_, F> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        (self.current)().map_err(io::Error::other)?;
        self.stream.read(bytes)
    }
}

impl<F: Fn() -> io::Result<()>> Write for Guarded<'_, F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (self.current)().map_err(io::Error::other)?;
        self.stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        (self.current)().map_err(io::Error::other)?;
        self.stream.flush()
    }
}

mod startup;
use startup::{Ingress, Transfer};

struct Route {
    header: [u8; 5], // round index, phase, dealer, sender, recipient
    link: BootstrapVssLink,
    peer: usize,
    sent: bool,
}

pub(super) struct VssExchange {
    pub(super) params: Params,
    ingress: Ingress,
    peers: [SocketAddr; 4],
    slot: usize,
    routes: Vec<Route>,
    cursor: usize,
    active: [Option<Transfer>; 4],
    dials: Dials<usize>,
    pub(super) wake: Wake,
    turn: usize,
    selection: Option<(kaspa_consensus_core::Hash64, u64)>,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl VssExchange {
    pub(super) fn read_peers(root: &Path) -> io::Result<Option<[SocketAddr; 4]>> {
        let file =
            match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join("vss-peers.json")) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > 1024 {
            return Err(invalid("invalid TB1 VSS endpoint file"));
        }
        let mut bytes = Vec::new();
        file.take(1025).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 {
            return Err(invalid("oversized TB1 VSS endpoint file"));
        }
        let peers: [SocketAddr; 4] = serde_json::from_slice(&bytes)?;
        for (i, address) in peers.iter().enumerate() {
            if !address.ip().is_loopback() || address.port() == 0 || peers[..i].contains(address) {
                return Err(invalid("TB1 bootstrap requires four distinct loopback endpoints in roster order"));
            }
        }
        Ok(Some(peers))
    }

    pub(super) fn open(root: &Path, params: &Params, plan: &Tb1BootstrapPlan, key: &MLDSA87KeyPair) -> io::Result<Option<Self>> {
        let Some(peers) = Self::read_peers(root)? else { return Ok(None) };
        let slot = plan
            .holder_keys
            .iter()
            .position(|k| k.as_slice() == key.verification_key.as_slice())
            .ok_or_else(|| invalid("TB1 VSS signer outside bootstrap roster"))?;
        let listener = TcpListener::bind(peers[slot])?;
        listener.set_nonblocking(true)?;
        let mut routes = Vec::new();
        for phase in [Phase::Dealer, Phase::CrossCheck] {
            for (i, purpose) in [Tb1MiningPurpose::Exec, Tb1MiningPurpose::Panel].into_iter().enumerate() {
                for peer in (0..4).filter(|&p| p != slot) {
                    for (sender, recipient) in [(slot, peer), (peer, slot)] {
                        for dealer in 0..4 {
                            if matches!(phase, Phase::Dealer) && dealer != sender {
                                continue;
                            }
                            let link =
                                BootstrapVssLink::new(params, plan, purpose, dealer as u32, sender as u32, recipient as u32, phase)?;
                            routes.push(Route {
                                header: [i as u8, phase as u8, dealer as u8, sender as u8, recipient as u8],
                                link,
                                peer,
                                sent: false,
                            });
                        }
                    }
                }
            }
        }
        let wake = Wake::default();
        let ingress = Ingress::start(listener, wake.clone())?;
        Ok(Some(Self {
            params: params.clone(), ingress, peers, slot, routes, cursor: 0,
            active: Default::default(), dials: Default::default(), wake, turn: 0, selection: None,
        }))
    }

    pub(super) fn complete(&self) -> bool {
        self.routes.iter().all(|r| r.sent)
    }
}

#[cfg(test)]
mod request_deadline;

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn one_frame_write_preserves_bytes_across_short_writes_and_interrupts() {
        struct Sink {
            calls: usize,
            limit: usize,
            bytes: Vec<u8>,
        }
        impl Write for Sink {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                panic!("expected vectored frame")
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
                self.calls += 1;
                if self.limit == 3 && self.calls == 2 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let start = self.bytes.len();
                self.bytes.extend(parts.iter().flat_map(|part| part.iter().copied()).take(self.limit));
                Ok(self.bytes.len() - start)
            }
        }
        let parts: [&[u8]; 5] = [b"TGC4", &[1; 64], &[2; 64], &[0, 3], &[1]];
        let expected = parts.concat();
        for limit in [0, 3, 4, 68, 131, expected.len()] {
            let mut sink = Sink { calls: 0, limit, bytes: Vec::new() };
            let result = write_frame(&mut sink, parts);
            if limit == 0 {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WriteZero);
                continue;
            }
            result.unwrap();
            assert_eq!(sink.bytes, expected);
            assert_eq!(sink.calls, expected.len().div_ceil(limit) + usize::from(limit == 3));
        }
    }

    #[test]
    fn relay_checks_the_view_after_connect_and_each_partial_write() {
        struct Short(Vec<u8>);
        impl Write for Short {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.extend_from_slice(&bytes[..bytes.len().min(2)]);
                Ok(bytes.len().min(2))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        for allowed in [0, 1] {
            let writes = std::cell::Cell::new(0);
            let mut out = Short(Vec::new());
            let err = write_checked_frame(&mut out, [b"SRP1".as_slice(), b"body"], || {
                if writes.get() == allowed {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                writes.set(writes.get() + 1);
                Ok(())
            })
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
            assert_eq!(out.0, &b"SRP1"[..allowed * 2]);
        }
    }

    #[test]
    fn dealer_frame_omits_absent_cross_dealer_and_obeys_original_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut reader, _) = listener.accept().unwrap();
        reader.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut stream = TimedStream::new(socket, Duration::from_secs(2)).unwrap();
        let parts: [&[u8]; 5] = [b"TGC3", &[1; 64], &[2; 64], &[0, 3], &[]];
        write_frame(&mut stream, parts).unwrap();
        stream.idle_since = None;
        stream.deadline = Instant::now();
        assert_eq!(write_frame(&mut stream, parts).unwrap_err().kind(), io::ErrorKind::TimedOut);
        drop(stream);
        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        assert_eq!(received, parts.concat());
    }
}

#[cfg(all(test, feature = "private-integration-config"))]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        config::{drill::PalwDrillSaltV1, params::palw_t12_drill_params_v1},
        palw_attempt_v2::palw_network_domain_v2_for,
        palw_g14_gates_v1::palw_private_moe2_tb1_genesis,
    };
    use misaka_palw_remote::tb1_exposure::Tb1ExposureJournal;
    use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

    #[test]
    fn four_enrolled_workers_recover_all_dealer_pairs_and_cross_checks() {
        let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let plan = Tb1BootstrapPlan {
            isolation: Hash64::from_u64_word(17),
            holder_keys: keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap()),
            exchange_blue: 1,
            complaint_blue: 3,
            reveal_blue: 4,
            consistent_blue: 6,
            ready_blue: 13,
            rounds: [[17, 25, 48], [64, 78, 120]],
        };
        let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let mut params = palw_t12_drill_params_v1(&salt);
        params.genesis = palw_private_moe2_tb1_genesis(&params.genesis, plan.id()).unwrap();
        let reserved = [(); 4].map(|_| TcpListener::bind(("127.0.0.1", 0)).unwrap());
        let addresses = reserved.each_ref().map(|s| s.local_addr().unwrap());
        let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
        let mut holders = Vec::new();
        for (slot, reserved) in reserved.into_iter().enumerate() {
            let dir = dirs[slot].path();
            fs::write(dir.join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
            fs::write(dir.join("vss-peers.json"), serde_json::to_vec(&addresses).unwrap()).unwrap();
            for (name, n) in [("signing.seed", slot + 1), ("storage.key", slot + 56)] {
                let p = dir.join(name);
                fs::write(&p, [n as u8; 32]).unwrap();
                fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
            }
            fs::create_dir(dir.join("outbox")).unwrap();
            enroll_tb1_holder(&params, dir).unwrap();
            drop(reserved);
            holders.push(Holder::open(&params, dir).unwrap());
        }
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        std::thread::scope(|s| {
            for mut holder in holders {
                let handle = runtime.handle().clone();
                s.spawn(move || {
                    let _runtime = handle.enter();
                    let deadline = Instant::now() + Duration::from_secs(45);
                    let exchange = holder.exchange.as_mut().unwrap();
                    while exchange.routes.iter().any(|r| !r.sent) {
                        assert!(Instant::now() < deadline, "VSS exchange deadline, slot {}", exchange.slot);
                        if let Err(e) = exchange.tick(&holder.plan, &mut holder.duties, &holder.key, &holder.storage, || Ok(())) {
                            // A remote cross-check may arrive before the matching dealer record.
                            assert!(
                                matches!(
                                    e.kind(),
                                    io::ErrorKind::NotFound
                                        | io::ErrorKind::UnexpectedEof
                                        | io::ErrorKind::ConnectionReset
                                        | io::ErrorKind::BrokenPipe
                                        | io::ErrorKind::TimedOut
                                        | io::ErrorKind::WouldBlock
                                ),
                                "{e}"
                            );
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
            }
        });
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        for round in plan.rounds(domain.as_bytes()).unwrap() {
            for (recipient, dir) in dirs.iter().enumerate() {
                let key = &keys[recipient];
                let journal =
                    Tb1ExposureJournal::resume(&dir.path().join("custody"), &round.id(), &key.verification_key, recipient as u32)
                        .unwrap();
                use kaspa_consensus_core::palw_tb1::{qualification::Tb1Roster, vss_holder::VssHolder};
                let coords = Tb1BootstrapPlan::coordinates();
                let public = keys.each_ref().map(|k| k.verification_key.clone());
                let roster = Tb1Roster { coordinates: &coords, holder_keys: &public, f: 1 };
                let storage = [recipient as u8 + 56; 32];
                for dealer in 0..4 {
                    let link = |sender, target, phase| {
                        BootstrapVssLink::new(&params, &plan, round.purpose, dealer as u32, sender as u32, target as u32, phase)
                            .unwrap()
                    };
                    let (row, col) = if recipient == dealer {
                        link(dealer, (dealer + 1) % 4, Phase::Dealer).local_dealer_pair(&journal, key, &storage).unwrap()
                    } else {
                        link(dealer, recipient, Phase::Dealer).reopen_dealer_pair(&journal, key, &storage).unwrap()
                    };
                    let mut restored = VssHolder::new(roster, round.id(), dealer as u32, recipient as u32, &row, &col).unwrap();
                    for peer in (0..4).filter(|&i| i != recipient) {
                        link(peer, recipient, Phase::CrossCheck).reopen_cross_check(&journal, key, &storage, &mut restored).unwrap();
                    }
                    assert!(restored.complaint_messages(params.genesis.hash).unwrap().is_empty());
                }
            }
        }
    }
}
