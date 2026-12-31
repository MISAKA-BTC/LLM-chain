use super::*;
fn write_frame(stream: &mut impl Write, proof: &Consent) -> io::Result<()> {
    let raw = borsh::to_vec(proof)?;
    if raw.len() > MAX_CONSENT {
        return Err(bad("lease consent frame exceeds finite wire bound"));
    }
    stream.write_all(&(raw.len() as u32).to_be_bytes())?;
    stream.write_all(&raw)
}
fn read_frame(stream: &mut impl Read) -> io::Result<Consent> {
    let mut prefix = [0u8; 4];
    stream.read_exact(&mut prefix)?;
    let n = u32::from_be_bytes(prefix) as usize;
    if n == 0 || n > MAX_CONSENT {
        return Err(bad("invalid lease consent frame extent"));
    }
    let mut raw = vec![0u8; n];
    stream.read_exact(&mut raw)?;
    borsh::from_slice(&raw)
}
impl LeaseSource {
    fn reserve_exchange(&self, lease: Hash64, seat: usize, raw: &[u8]) -> io::Result<bool> {
        let binding = digest(raw);
        let now = kaspa_core::time::unix_now();
        let mut used = 0u16;
        let mut previous = None;
        let mut gap = false;
        for i in 0..self.terms.maximum_exchange_attempts_per_peer {
            let name = format!("resident-cycle-lease-send-{}-{lease}-{seat}-{i}", self.id);
            if let Some(old) = bounded_packet(&self.root.join(&name), 72)? {
                let (saved, at): (Hash64, u64) = borsh::from_slice(&old)?;
                if gap || saved != binding || previous.is_some_and(|p| at < p) {
                    return Err(bad("lease exchange journal changed or has a gap"));
                }
                previous = Some(at);
                used += 1;
            } else {
                gap = true;
            }
        }
        if used == self.terms.maximum_exchange_attempts_per_peer {
            return Ok(false);
        }
        let backoff = 1000u64.checked_shl(u32::from(used.saturating_sub(1))).unwrap_or(u64::MAX).min(30000);
        if previous.is_some_and(|at| now.checked_sub(at).is_none_or(|elapsed| elapsed < backoff)) {
            return Ok(false);
        }
        let name = format!("resident-cycle-lease-send-{}-{lease}-{seat}-{used}", self.id);
        retain_once(&self.root, &name, &borsh::to_vec(&(binding, now))?)?;
        Ok(true)
    }
    pub fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        key: &MLDSA87KeyPair,
        new_payload_allowed: bool,
    ) -> io::Result<()> {
        let Some((attempt, context)) = self.draft_native(native, params, tip, epoch)? else { return Ok(()) };
        if self.has_current_lease(native, tip, epoch, attempt.lease.role_assignment)? {
            return Ok(());
        }
        if !new_payload_allowed && !self.attempts.iter().any(|a| a.lease.role_assignment == attempt.lease.role_assignment) {
            return Ok(());
        }
        if !native.palw_fast_cycle_lease_preflight_v1(tip, &attempt.lease)? {
            return Ok(());
        }
        let local = self.sign(native, params, tip, epoch, &attempt, key)?;
        self.retain_peer(&local, &context)?;
        if attempt.seat != 0 {
            return Ok(());
        }
        let peers = match settings {
            Settings::Pinned(p) if p.successor == attempt.lease.role_assignment && p.slot == 0 => p.peers,
            Settings::Follow(p) => {
                p.route(&context.workers, key.verification_key.as_slice())?
                    .filter(|r| r.0 == 0)
                    .ok_or_else(|| bad("lease peers differ from native operational keys"))?
                    .1
            }
            _ => return Err(bad("lease collector has no authorized peer route")),
        };
        super::super::super::check_peers(&peers)?;
        for _ in 0..3 {
            let seat = 1 + self.next_peer % 3;
            self.next_peer = (self.next_peer + 1) % 3;
            let name = self.peer_name(attempt.lease.id(), seat as u8);
            if let Some(raw) = bounded_packet(&self.root.join(name), MAX_CONSENT)? {
                let saved: Consent = borsh::from_slice(&raw)?;
                native::verify_seat(&saved, &context)?;
                if saved.attempt.lease != attempt.lease || usize::from(saved.attempt.seat) != seat {
                    return Err(bad("retained peer consent changes lease or seat"));
                }
                continue;
            }
            if !self.reserve_exchange(attempt.lease.id(), seat, &borsh::to_vec(&local)?)? {
                continue;
            }
            let socket = match TcpStream::connect_timeout(&peers[seat], Duration::from_secs(2)) {
                Ok(socket) => socket,
                Err(e)
                    if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) =>
                {
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            let mut stream = TimedStream::new(socket, Duration::from_secs(2))?;
            stream.write_all(TAG)?;
            write_frame(&mut stream, &local)?;
            let proof = read_frame(&mut stream)?;
            // Retain valid immutable peer bytes even when the selected tip moves
            // during transport. Native lineage and funding are rechecked before use.
            if proof.attempt.lease != attempt.lease || usize::from(proof.attempt.seat) != seat {
                return Err(bad("peer returned consent for another lease or seat"));
            }
            self.retain_peer(&proof, &context)?;
            return Ok(());
        }
        Ok(())
    }
    pub fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        key: &MLDSA87KeyPair,
        new_payload_allowed: bool,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        let peer = read_frame(stream)?;
        let Some((local, context)) = self.draft_native(native, params, tip, epoch)? else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        if peer.attempt.seat != 0 || local.seat == 0 || peer.attempt.lease != local.lease {
            return Err(bad("lease exchange does not match the native collector and local seat"));
        }
        native::verify_seat(&peer, &context)?;
        if !new_payload_allowed && !self.attempts.iter().any(|a| a.lease.role_assignment == local.lease.role_assignment) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let response = self.sign(native, params, tip, epoch, &local, key)?;
        self.retain_peer(&peer, &context)?;
        self.retain_peer(&response, &context)?;
        write_frame(stream, &response)
    }
}
