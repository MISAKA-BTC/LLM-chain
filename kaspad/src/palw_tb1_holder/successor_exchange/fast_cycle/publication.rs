//! Bounded peer collection of original short-freeze votes and continued
//! share/certificate publication through the same immutable fee outbox.
use super::*;
use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
pub(super) const SHORT_ROUTE: u8 = 254;

// Local response metadata only. Do not alter the signed frame or the wire route.
pub(super) struct ShortReply {
    pub(super) epoch: u64,
    pub(super) route: Route,
    pub(super) claim: Option<Hash64>,
    pub(super) statement: Hash64,
}
pub(super) const VOTE_BYTES: usize = wire::SHORT_MESSAGE_BYTES + wire::SIGNATURE_BYTES;
pub(super) fn vote_name(round: Hash64, seat: usize) -> String { format!("fast-cycle-short-vote-{round}-{seat}") }
pub(super) fn check_vote(snapshot: &FastCycleSnapshotV1, round: &RoundSnapshotV1, seat: usize, packet: &[u8]) -> io::Result<()> {
    let freeze = round.freeze.ok_or_else(|| bad("short vote lacks native freeze"))?;
    let message = wire::short_message(round.round.id(), freeze.close.block, freeze.freeze);
    if seat >= 4 || packet.len() != VOTE_BYTES || packet[..wire::SHORT_MESSAGE_BYTES] != message {
        return Err(bad("short vote changes the exact original native freeze"));
    }
    ml_dsa_87::portable::verify(
        &MLDSA87VerificationKey::new(snapshot.holder_keys[seat]), &message, wire::SHORT_DOMAIN,
        &MLDSA87Signature::new(packet[wire::SHORT_MESSAGE_BYTES..].try_into().map_err(bad)?),
    ).map_err(|_| bad("short vote is not an original holder signature"))
}
pub(super) fn check_publication(
    snapshot: &FastCycleSnapshotV1,
) -> impl Fn(&dyn ConsensusApi) -> io::Result<()> + Send + Sync + 'static {
    let (tip, epoch) = (snapshot.tip, snapshot.import_epoch);
    let end = snapshot.lease.lease.original_service_until_exclusive_daa;
    move |api| {
        view::current(api, tip, epoch)?;
        if api.get_virtual_daa_score() >= end { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(())
    }
}

fn retain_vote(root: &Path, snapshot: &FastCycleSnapshotV1, round: &RoundSnapshotV1, seat: usize, packet: &[u8]) -> io::Result<()> {
    check_vote(snapshot, round, seat, packet)?;
    retain_checked_vote(root, snapshot, round, seat, packet)
}
pub(super) fn retain_checked_vote(
    root: &Path, snapshot: &FastCycleSnapshotV1, round: &RoundSnapshotV1, seat: usize, packet: &[u8],
) -> io::Result<()> {
    let name = vote_name(round.round.id(), seat);
    if let Some(prior) = bounded_packet(&root.join(&name), VOTE_BYTES)? {
        check_vote(snapshot, round, seat, &prior)?;
        return Ok(());
    }
    retain_once(root, &name, packet)
}
// A successful read may find no publication yet, for example when our
// release is already accepted but a third holder is still outstanding.
// Even a replayed vote or an attempted journal debit consumes the turn.
#[derive(Default)]
pub(super) struct PublicationWork {
    journal: bool,
    vote: bool,
    packet: bool,
}

impl PublicationWork {
    pub(super) fn consumed_turn(self, reserved: bool) -> bool {
        !reserved || self.journal || self.vote || self.packet
    }
}

impl ActiveWorker {
    pub(super) fn finish_short(
        &mut self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1, seat: usize,
    ) -> io::Result<()> {
        let Some(response) = self.short_replies.take_if(|key| key.route.lease == snapshot.lease.id())
            else { return Ok(()) };
        let ShortReply { epoch, route, claim, statement } = response.key;
        if epoch != snapshot.import_epoch || route.sender as usize != seat { return Ok(()); }
        let Some((cycle, round)) = route.retained_round(snapshot.lease.id(), &snapshot.cycles, claim)?
            else { return Ok(()) };
        if native.get_virtual_daa_score() >= snapshot.lease.lease.original_service_until_exclusive_daa
            || Stage::selected(&self.authority, snapshot, cycle, round) != Some(Stage::Publication)
            || round.short_freeze.is_some()
            || cycle.review.is_some_and(|review| review.bounds().map_or(true, |b| snapshot.clock.0 > b[6]))
        {
            return Ok(());
        }
        let Some(freeze) = round.freeze else { return Ok(()) };
        // Even if a reorg returns the same round id, a different close or
        // qualification must never inherit an outstanding peer signature.
        if digest(&wire::short_message(route.round, freeze.close.block, freeze.freeze)) != statement {
            return Ok(());
        }
        let packet = match response.bytes {
            Ok(data) => data,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                | io::ErrorKind::ConnectionReset | io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe) => return Ok(()),
            Err(e) => return Err(e),
        };
        view::current(native, snapshot.tip, epoch)?;
        retain_vote(&self.root, snapshot, round, usize::from(route.recipient), &packet)?;
        view::current(native, snapshot.tip, epoch)
    }

    pub(super) fn poll_publication(
        &mut self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1, round: &RoundSnapshotV1, purpose: usize, seat: usize,
        peers: &[SocketAddr; 4], custody: &DealerCustody<'_>,
    ) -> io::Result<PublicationWork> {
        let mut work = PublicationWork::default();
        let vote = custody.short_vote(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
            work.journal = true;
            self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
        })?;
        if let Some(vote) = vote {
            work.vote = true;
            retain_vote(&self.root, snapshot, round, seat, &vote)?;
            // Recover an already complete quorum before attempting another
            // connection. The missing fourth peer may have exhausted its
            // own finite retry budget long before the worker restarted.
            let mut votes = Vec::new();
            for voter in 0..4 {
                if let Some(packet) = bounded_packet(&self.root.join(vote_name(round.round.id(), voter)), VOTE_BYTES)? {
                    check_vote(snapshot, round, voter, &packet)?;
                    votes.push((voter, packet));
                }
            }
            let peers_to_poll: Vec<_> = (seat + 1..4).collect();
            let resident = snapshot.lease.lease.resident();
            // A retained vote, local cooldown or exhausted route must not
            // consume the only opportunity to reach a different V3 voter.
            // One real attempt at most, including on network failure.
            let probes = if resident { peers_to_poll.len() } else { peers_to_poll.len().min(1) };
            for _ in 0..probes {
                if votes.len() >= 3 { break; }
                let peer = peers_to_poll[self.next_route % peers_to_poll.len()];
                self.next_route = self.next_route.wrapping_add(1);
                if self.short_replies.busy(peer) || self.dials.busy(peer) || self.sessions.waiting_for_view(peer) { continue; }
                if !votes.iter().any(|(voter, _)| *voter == peer) {
                    let route = Route { lease: snapshot.lease.id(), sequence: cycle.sequence, purpose: purpose as u8,
                        round: round.round.id(), sender: seat as u8, recipient: peer as u8, cross: SHORT_ROUTE };
                    let id = route.id()?;
                    if !self.private_attempts.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                        let body = borsh::to_vec(&route)?;
                        if resident && !self.authority.private_route_available(&body)? { continue; }
                        self.dials.preflight(peer)?;
                        let permit = super::super::response::Frame::Fixed(VOTE_BYTES).reserve()?;

                        self.private_attempts.insert(id, Instant::now());
                        let timeout = Duration::from_secs(2);
                        let exchange = (|| -> io::Result<()> {
                            view::current(native, snapshot.tip, snapshot.import_epoch)?;
                            self.authority.private_attempt(&self.root, snapshot.point.daa_score, &body)?;
                            view::current(native, snapshot.tip, snapshot.import_epoch)?;
                            // Reopen the exact saved vote after connect. A
                            // lost continuation cannot create another debit.
                            let key = continuation::Private {
                                tip: snapshot.tip, import: snapshot.import_epoch, route,
                                claim: cycle.review.as_ref().map(|r| r.claim), vote: Some(digest(&vote)),
                            };
                            self.dials.start_reserved(key, peer, peers[peer], timeout, self.wake.clone(), Some(permit))
                        })();
                        if let Err(error) = exchange {
                            if !matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::ConnectionRefused
                                | io::ErrorKind::ConnectionReset | io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe)
                            { return Err(error) }
                        }
                        break;
                    }
                }
            }
            if votes.len() >= 3 {
                view::current(native, snapshot.tip, snapshot.import_epoch)?;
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
                    if wire::short_header(&prior)? != wire::short_header(&packet)? { return Err(bad("original short-freeze quorum changed scope")); }
                    packet = prior;
                } else { retain_once(&self.root, &name, &packet)?; }
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), "short-freeze", &packet)?;
                self.queue_publication(snapshot.lease.id(), cycle.sequence, round.round.id(), "short-freeze".into(), packet)?;
            }
        }
        let packets = custody.release_packets(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
            work.journal = true;
            self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
        })?;
        work.packet = !packets.is_empty();
        for (name, packet) in packets {
            self.queue_publication(snapshot.lease.id(), cycle.sequence, round.round.id(), name, packet)?;
        }
        Ok(work)
    }
    fn queue_publication(&mut self, lease: Hash64, sequence: u64, round: Hash64, name: String, payload: Vec<u8>) -> io::Result<()> {
        let action = digest(&borsh::to_vec(&(lease, sequence, round, &name))?);
        self.retain_pending(Pending { lease, sequence, round, action, name, payload })
    }
    pub(super) fn answer_short(
        &mut self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1, round: &RoundSnapshotV1, seat: usize,
        custody: &DealerCustody<'_>, stream: TimedStream,
    ) -> io::Result<()> {
        check_publication(snapshot)(native)?;
        let own = custody.short_vote(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
            self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
        })?.ok_or(io::ErrorKind::WouldBlock)?;
        retain_vote(&self.root, snapshot, round, seat, &own)?;
        self.short_replies.dispatch(native, stream, [&own], None, check_publication(snapshot))?;
        view::current(native, snapshot.tip, snapshot.import_epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_retained_publication_yields_to_an_independent_round_in_the_same_lease() {
        let h = Hash64::from_u64_word;
        let lease = h(1);
        let rounds = [(h(2), true), (h(3), false)];
        let mut turns = turns::Turns::default();
        let (index, first, _) = turns.select(lease, rounds.into_iter()).unwrap();
        assert_eq!(first, h(2));
        turns.advance(lease, first, 7);
        let waiting = PublicationWork::default();
        assert!(!waiting.consumed_turn(true));
        let other = turns.select_available(lease, rounds.into_iter(), |i| i != index).unwrap();
        assert_eq!(other, (1, h(3), 0));
        // The skipped obligation remains eligible with its own peer offset.
        assert_eq!(turns.select(lease, rounds.into_iter()), Some((0, h(2), 7)));
    }

    #[test]
    fn idle_publication_can_yield_once_but_reservation_vote_or_packet_ends_the_turn() {
        let leases = [1, 2, 3].map(Hash64::from_u64_word).into_iter().collect();
        for (reserved, work, expected) in [
            (true, PublicationWork::default(), 2),
            (false, PublicationWork::default(), 1),
            (true, PublicationWork { journal: true, ..Default::default() }, 1),
            (true, PublicationWork { vote: true, ..Default::default() }, 1),
            (true, PublicationWork { packet: true, ..Default::default() }, 1),
        ] {
            let mut first = Some(work);
            let mut count = 0;
            turns::visit(&leases, &mut None, |_| {
                count += 1;
                Ok(first.take().unwrap_or_default().consumed_turn(reserved))
            }).unwrap();
            assert_eq!(count, expected);
        }
    }
}
