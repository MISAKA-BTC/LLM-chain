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

// The aggregate is the exact public packet retained before the action debit
// and outbox entry. Reopen it before spending another peer attempt, even if
// some intermediate vote files are unavailable after a restart. The caller
// still checks its own vote, custody and every individual file that exists.
fn short_quorum(
    root: &Path,
    keys: &[[u8; 2592]; 4],
    scope: (Hash64, Hash64, Hash64),
    votes: &[(usize, Vec<u8>)],
) -> io::Result<Option<Vec<u8>>> {
    let (round, close, freeze) = scope;
    let name = format!("fast-cycle-short-aggregate-{round}");
    if let Some(prior) = bounded_packet(&root.join(&name), wire::SHORT_PACKET_BYTES)? {
        if wire::short_header(&prior)? != scope {
            return Err(bad("original short-freeze quorum changed scope"));
        }
        wire::verify_short(keys, &prior)?;
        return Ok(Some(prior));
    }
    if votes.len() < 3 { return Ok(None); }
    let mut packet = wire::short_message(round, close, freeze);
    for (seat, signed) in votes.iter().take(3) {
        if signed.len() != VOTE_BYTES || !signed.starts_with(&packet[..wire::SHORT_MESSAGE_BYTES]) {
            return Err(bad("short-freeze vote differs from selected scope"));
        }
        packet.push(u8::try_from(*seat).map_err(bad)?);
        packet.extend_from_slice(&signed[wire::SHORT_MESSAGE_BYTES..]);
    }
    wire::verify_short(keys, &packet)?;
    retain_once(root, &name, &packet)?;
    Ok(Some(packet))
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
            let freeze = round.freeze.ok_or_else(|| bad("short quorum lost native freeze"))?;
            let scope = (round.round.id(), freeze.close.block, freeze.freeze);
            check_publication(snapshot)(native)?;
            if let Some(packet) = short_quorum(&self.root, &snapshot.holder_keys, scope, &votes)? {
                check_publication(snapshot)(native)?;
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), "short-freeze", &packet)?;
                self.queue_publication(snapshot.lease.id(), cycle.sequence, round.round.id(), "short-freeze".into(), packet)?;
                // Share publication requires the native acceptance of this packet.
                work.packet = true;
                return Ok(work);
            }
            let peers_to_poll: Vec<_> = (seat + 1..4).collect();
            let resident = snapshot.lease.lease.resident();
            // A retained vote, local cooldown or exhausted route must not
            // consume the only opportunity to reach a different V3 voter.
            // One real attempt at most, including on network failure.
            let probes = if resident { peers_to_poll.len() } else { peers_to_poll.len().min(1) };
            for _ in 0..probes {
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
                                tip: snapshot.tip, import: snapshot.import_epoch, route, resident,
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

    fn quorum_fixture(scope: (Hash64, Hash64, Hash64)) -> ([[u8; 2592]; 4], Vec<(usize, Vec<u8>)>) {
        let message = wire::short_message(scope.0, scope.1, scope.2);
        let mut keys = [[0; 2592]; 4];
        let mut votes = Vec::new();
        for (seat, public) in keys.iter_mut().enumerate() {
            let key = ml_dsa_87::generate_key_pair([seat as u8 + 1; 32]);
            *public = *key.verification_key.as_ref();
            let signature = ml_dsa_87::sign(&key.signing_key, &message, wire::SHORT_DOMAIN, [0; 32]).unwrap();
            let mut vote = message.clone();
            vote.extend_from_slice(signature.as_slice());
            votes.push((seat, vote));
        }
        (keys, votes)
    }

    #[test]
    fn retained_short_quorum_survives_missing_votes_and_a_different_available_subset() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let scope = (h(1), h(2), h(3));
        let (keys, votes) = quorum_fixture(scope);
        let read = |rows: &[(usize, Vec<u8>)]| short_quorum(dir.path(), &keys, scope, rows);
        assert!(read(&votes[..2]).unwrap().is_none());
        let first = read(&votes[1..]).unwrap().unwrap();
        assert_eq!(wire::verify_short(&keys, &first).unwrap(), 0b1110);
        for rows in [&votes[1..2], &votes[1..3], &votes[..]] {
            assert_eq!(read(rows).unwrap().as_ref(), Some(&first));
        }
    }

    #[test]
    fn retained_short_quorum_rejects_branch_key_or_signature_changes_without_reassembly() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let scope = (h(1), h(2), h(3));
        let (keys, votes) = quorum_fixture(scope);
        let mut first = short_quorum(dir.path(), &keys, scope, &votes).unwrap().unwrap();
        for changed in [(h(1), h(9), h(3)), (h(1), h(2), h(9))] {
            assert!(short_quorum(dir.path(), &keys, changed, &votes[..1]).is_err());
        }
        let mut replaced = keys;
        replaced.swap(0, 3);
        assert!(short_quorum(dir.path(), &replaced, scope, &votes[..1]).is_err());
        let path = dir.path().join(format!("fast-cycle-short-aggregate-{}", scope.0));
        first[wire::SHORT_PACKET_BYTES - 1] ^= 1;
        std::fs::write(&path, &first).unwrap();
        assert!(short_quorum(dir.path(), &keys, scope, &votes).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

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
