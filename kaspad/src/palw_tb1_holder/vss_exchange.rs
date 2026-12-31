//! One authenticated dealer pair or cross-check per connection. Only the lower slot
//! initiates a connection, in either direction of share delivery. The bounded
//! connect/wait graph therefore never contains a cycle of waiting holders.
use super::*;
use kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose;
use misaka_palw_remote::tb1_exposure::vss_link::{BootstrapVssLink, Phase};
use std::{
    io::{IoSlice, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::Instant,
};

// Share one socket I/O deadline across the handshake, including partial reads.
pub(super) struct TimedStream {
    socket: TcpStream,
    deadline: Instant,
}
impl TimedStream {
    pub(super) fn new(socket: TcpStream, timeout: Duration) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self { socket, deadline: Instant::now() + timeout })
    }
    fn wait(&self, events: libc::c_short) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd { fd: self.socket.as_raw_fd(), events, revents: 0 };
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "TB1 VSS exchange timed out"));
            }
            // The socket is nonblocking. POLLHUP/POLLERR also wake the waiter
            // so the next read/write reports EOF or the underlying socket error.
            let ms = remaining.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
            // SAFETY: fd describes one live socket borrowed throughout poll.
            match unsafe { libc::poll(&mut fd, 1, ms) } {
                0 => continue,
                n if n > 0 => return Ok(()),
                _ => {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::Interrupted {
                        return Err(err);
                    }
                }
            }
        }
    }
}
impl Read for TimedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            self.wait(libc::POLLIN)?;
            match self.socket.read(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }
}
impl Write for TimedStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            self.wait(libc::POLLOUT)?;
            match self.socket.write(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }
    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        loop {
            self.wait(libc::POLLOUT)?;
            match self.socket.write_vectored(parts) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

// A single authorized frame, including its existing tag. Partial writes
// continue on the same TimedStream and never renew the handshake deadline.
pub(super) fn write_frame<const N: usize>(out: &mut impl Write, parts: [&[u8]; N]) -> io::Result<()> {
    write_checked_frame(out, parts, || Ok(()))
}

// The connection or a short write may have consumed the last eligible
// clock edge. Never restart the frame or renew the socket deadline.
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

struct Route {
    header: [u8; 5], // round index, phase, dealer, sender, recipient
    link: BootstrapVssLink,
    peer: usize,
    sent: bool,
}

pub(super) struct VssExchange {
    pub(super) params: Params,
    listener: TcpListener,
    peers: [SocketAddr; 4],
    slot: usize,
    routes: Vec<Route>,
    cursor: usize,
    prefer_incoming: bool,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl VssExchange {
    pub(super) fn open(root: &Path, params: &Params, plan: &Tb1BootstrapPlan, key: &MLDSA87KeyPair) -> io::Result<Option<Self>> {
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
        Ok(Some(Self { params: params.clone(), listener, peers, slot, routes, cursor: 0, prefer_incoming: true }))
    }

    pub(super) fn complete(&self) -> bool {
        self.routes.iter().all(|r| r.sent)
    }

    // Serve repeats even after a delivery succeeded; the peer may have lost
    // the acknowledgement or restarted. Both journals verify the old record.
    pub(super) fn tick(
        &mut self,
        plan: &Tb1BootstrapPlan,
        duties: &mut [BootstrapReleaseDuty; 2],
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<()> {
        let next = (0..self.routes.len())
            .map(|offset| (self.cursor + offset) % self.routes.len())
            .find(|&i| self.slot < self.routes[i].peer && !self.routes[i].sent);
        let accept = self.prefer_incoming || next.is_none();
        self.prefer_incoming = !self.prefer_incoming;
        let incoming = if accept {
            match self.listener.accept() {
                Ok((stream, _)) => Some(stream),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let timeout = Duration::from_secs(2);
        let (socket, outgoing) = match (incoming, next) {
            (Some(stream), _) => (stream, None),
            (None, Some(i)) => {
                self.cursor = (i + 1) % self.routes.len();
                (TcpStream::connect_timeout(&self.peers[self.routes[i].peer], timeout)?, Some(i))
            }
            (None, None) => return Ok(()),
        };
        let mut stream = TimedStream::new(socket, timeout)?;
        let i = if let Some(i) = outgoing {
            stream.write_all(&self.routes[i].header)?;
            i
        } else {
            let mut header = [0; 5];
            stream.read_exact(&mut header)?;
            self.routes
                .iter()
                .position(|r| r.header == header && r.peer < self.slot)
                .ok_or_else(|| invalid("unknown TB1 bootstrap VSS route"))?
        };
        let route = &mut self.routes[i];
        duties[route.header[0] as usize].transfer_vss(&route.link, &mut stream, plan, &self.params, key, storage)?;
        if !route.sent {
            route.sent = true;
            if self.complete() {
                kaspa_core::info!("[palw-tb1-holder] slot {} completed {} authenticated VSS transfers", self.slot, self.routes.len());
            }
        }
        Ok(())
    }
}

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
        std::thread::scope(|s| {
            for mut holder in holders {
                s.spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(45);
                    let exchange = holder.exchange.as_mut().unwrap();
                    while exchange.routes.iter().any(|r| !r.sent) {
                        assert!(Instant::now() < deadline, "VSS exchange deadline, slot {}", exchange.slot);
                        if let Err(e) = exchange.tick(&holder.plan, &mut holder.duties, &holder.key, &holder.storage) {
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
