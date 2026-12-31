//! Bounded peer collection of original short-freeze votes and continued
//! share/certificate publication through the same immutable fee outbox.
use super::*;
use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
pub(super) const SHORT_ROUTE: u8 = 254;
const VOTE_BYTES: usize = wire::SHORT_MESSAGE_BYTES + wire::SIGNATURE_BYTES;
fn vote_name(round: Hash64, seat: usize) -> String {
    format!("fast-cycle-short-vote-{round}-{seat}")
}
fn check_vote(snapshot: &FastCycleSnapshotV1, round: &RoundSnapshotV1, seat: usize, packet: &[u8]) -> io::Result<()> {
    let freeze = round.freeze.ok_or_else(|| bad("short vote lacks native freeze"))?;
    let message = wire::short_message(round.round.id(), freeze.close.block, freeze.freeze);
    if seat >= 4 || packet.len() != VOTE_BYTES || packet[..wire::SHORT_MESSAGE_BYTES] != message {
        return Err(bad("short vote changes the exact original native freeze"));
    }
    ml_dsa_87::portable::verify(
        &MLDSA87VerificationKey::new(snapshot.holder_keys[seat]),
        &message,
        wire::SHORT_DOMAIN,
        &MLDSA87Signature::new(packet[wire::SHORT_MESSAGE_BYTES..].try_into().map_err(bad)?),
    )
    .map_err(|_| bad("short vote is not an original holder signature"))
}
fn retain_vote(root: &Path, snapshot: &FastCycleSnapshotV1, round: &RoundSnapshotV1, seat: usize, packet: &[u8]) -> io::Result<()> {
    check_vote(snapshot, round, seat, packet)?;
    let name = vote_name(round.round.id(), seat);
    if let Some(prior) = bounded_packet(&root.join(&name), VOTE_BYTES)? {
        check_vote(snapshot, round, seat, &prior)?;
        return Ok(());
    }
    retain_once(root, &name, packet)
}
impl ActiveWorker {
    pub(super) fn poll_publication(
        &mut self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        purpose: usize,
        seat: usize,
        peers: &[SocketAddr; 4],
        custody: &DealerCustody<'_>,
    ) -> io::Result<()> {
        let vote = custody.short_vote(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
            self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
        })?;
        if let Some(vote) = vote {
            retain_vote(&self.root, snapshot, round, seat, &vote)?;
            let peers_to_poll: Vec<_> = (seat + 1..4).collect();
            if !peers_to_poll.is_empty() {
                let peer = peers_to_poll[self.next_route % peers_to_poll.len()];
                self.next_route = self.next_route.wrapping_add(1);
                if bounded_packet(&self.root.join(vote_name(round.round.id(), peer)), VOTE_BYTES)?.is_none() {
                    let route = Route {
                        lease: snapshot.lease.id(),
                        sequence: cycle.sequence,
                        purpose: purpose as u8,
                        round: round.round.id(),
                        sender: seat as u8,
                        recipient: peer as u8,
                        cross: SHORT_ROUTE,
                    };
                    let id = route.id()?;
                    if !self.private_attempts.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                        self.private_attempts.insert(id, Instant::now());
                        let body = borsh::to_vec(&route)?;
                        self.authority.private_attempt(&self.root, snapshot.point.daa_score, &body)?;
                        let timeout = Duration::from_secs(2);
                        let exchange = (|| -> io::Result<()> {
                            view::current(native, snapshot.tip, snapshot.import_epoch)?;
                            let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], timeout)?, timeout)?;
                            super::super::write_frame(&mut stream, [TAG, &body, &vote])?;
                            let mut other = vec![0; VOTE_BYTES];
                            stream.read_exact(&mut other)?;
                            view::current(native, snapshot.tip, snapshot.import_epoch)?;
                            retain_vote(&self.root, snapshot, round, peer, &other)
                        })();
                        if let Err(error) = exchange {
                            if !matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock
                                    | io::ErrorKind::TimedOut
                                    | io::ErrorKind::ConnectionRefused
                                    | io::ErrorKind::ConnectionReset
                                    | io::ErrorKind::UnexpectedEof
                                    | io::ErrorKind::BrokenPipe
                            ) {
                                return Err(error);
                            }
                        }
                    }
                }
            }
            let mut votes = Vec::new();
            for seat in 0..4 {
                if let Some(packet) = bounded_packet(&self.root.join(vote_name(round.round.id(), seat)), VOTE_BYTES)? {
                    check_vote(snapshot, round, seat, &packet)?;
                    votes.push((seat, packet));
                }
            }
            if votes.len() >= 3 {
                let freeze = round.freeze.ok_or_else(|| bad("short quorum lost native freeze"))?;
                let mut packet = wire::short_message(round.round.id(), freeze.close.block, freeze.freeze);
                for (seat, signed) in votes.into_iter().take(3) {
                    packet.push(seat as u8);
                    packet.extend_from_slice(&signed[wire::SHORT_MESSAGE_BYTES..]);
                }
                wire::verify_short(&snapshot.holder_keys, &packet)?;
                let name = format!("fast-cycle-short-aggregate-{}", round.round.id());
                if let Some(prior) = bounded_packet(&self.root.join(&name), wire::SHORT_PACKET_BYTES)? {
                    wire::verify_short(&snapshot.holder_keys, &prior)?;
                    if wire::short_header(&prior)? != wire::short_header(&packet)? {
                        return Err(bad("original short-freeze quorum changed scope"));
                    }
                    packet = prior;
                } else {
                    retain_once(&self.root, &name, &packet)?;
                }
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), "short-freeze", &packet)?;
                self.queue_publication(snapshot.lease.id(), cycle.sequence, round.round.id(), "short-freeze".into(), packet)?;
            }
        }
        for (name, packet) in
            custody.release_packets(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
            })?
        {
            self.queue_publication(snapshot.lease.id(), cycle.sequence, round.round.id(), name, packet)?;
        }
        Ok(())
    }
    fn queue_publication(&mut self, lease: Hash64, sequence: u64, round: Hash64, name: String, payload: Vec<u8>) -> io::Result<()> {
        let action = digest(&borsh::to_vec(&(lease, sequence, round, &name))?);
        self.retain_pending(Pending { lease, sequence, round, action, name, payload })
    }
    pub(super) fn receive_short(
        &mut self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        route: &Route,
        seat: usize,
        custody: &DealerCustody<'_>,
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        if route.cross != SHORT_ROUTE || usize::from(route.recipient) != seat || route.sender >= route.recipient {
            return Err(bad("short-freeze route changes original peer order"));
        }
        let mut peer = vec![0; VOTE_BYTES];
        stream.read_exact(&mut peer)?;
        check_vote(snapshot, round, usize::from(route.sender), &peer)?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        retain_vote(&self.root, snapshot, round, usize::from(route.sender), &peer)?;
        let own = custody
            .short_vote(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
            })?
            .ok_or(io::ErrorKind::WouldBlock)?;
        retain_vote(&self.root, snapshot, round, seat, &own)?;
        stream.write_all(&own)?;
        stream.flush()?;
        view::current(native, snapshot.tip, snapshot.import_epoch)
    }
}
