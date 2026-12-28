//! Share the local predecessor ballot over the four existing custody endpoints.
//! Each fixed-size push is one-way: two seats can send concurrently and drain
//! their listeners on the next poll without waiting for each other's replies.
use super::{dial::Dials, retain_once};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::common_role::handover::{
        ScheduleOpening,
        authorization::{CERTIFICATE_BYTES, Statement, VOTE_BYTES},
    },
};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    net::SocketAddr,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"HCV1";
const IO_TIMEOUT: Duration = Duration::from_millis(500);
mod fanout;

pub(super) struct Ballot {
    pub directory: PathBuf,
    pub statement: Statement,
    pub opening: ScheduleOpening,
    pub own_vote: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Exchange {
    fanout: fanout::Fanout,
    quorum: Option<(Hash64, Hash64)>,
    dials: Dials<(Hash64, usize)>,
}

pub(in crate::palw_tb1_holder) fn current(native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64) -> io::Result<()> {
    // A stable pruning record alone does not exclude transitional IBD.
    // Common votes and independent duties must use the same selection gate.
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, import_epoch)
}

/// Durable intent is one-use. Recheck after reading the original and before
/// reserving, then again after the intent sync. Once a signature exists, save
/// it even if the view changed. Publication is a separate, guarded decision.
pub(super) fn local_vote(
    current: impl Fn() -> io::Result<()>,
    read: impl FnOnce() -> io::Result<Option<Vec<u8>>>,
    reserve: impl FnOnce(bool) -> io::Result<()>,
    sign: impl FnOnce() -> io::Result<Vec<u8>>,
    verify: impl FnOnce(&[u8]) -> io::Result<()>,
    save: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    current()?;
    let retained = read()?;
    let fresh = retained.is_none();
    current()?;
    reserve(!fresh)?;
    let vote = match retained {
        Some(vote) => vote,
        None => {
            current()?;
            sign()?
        }
    };
    verify(&vote)?;
    if fresh {
        save(&vote)?;
    }
    current()?;
    Ok(vote)
}

/// Split the two 128-digit identifiers across components so each fits NAME_MAX.
pub(super) fn directory(root: &Path, statement: &Statement) -> io::Result<PathBuf> {
    let dir = root.join(format!("handover-{}", statement.genesis));
    match std::fs::create_dir(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&dir)?;
    std::fs::File::open(root)?.sync_all()?;
    Ok(dir)
}

pub(super) fn name(statement: &Statement, seat: usize) -> String {
    format!("{}-{seat}.vote", statement.parent_authority)
}

impl Exchange {
    pub(super) fn finished(&self) -> bool { self.dials.finished() }
    pub(super) fn cancel_dials(&mut self) {
        // Only the rolling connection budget survives a change of duty.
        self.dials = Default::default();
        self.quorum = None;
    }
    pub(super) fn reap(&mut self) { self.dials.reap(); }

    pub fn poll(
        &mut self,
        ballot: &Ballot,
        seat: usize,
        peers: &[SocketAddr; 4],
        keys: &[[u8; 2592]; 4],
        wake: &super::dial::Wake,
        native: &dyn ConsensusApi,
        (tip, import, generation): (Hash64, u64, u64),
        writes: &mut super::response::OneWay,
    ) -> io::Result<()> {
        let end = ballot.statement.deadline_exclusive_daa;
        let check = move |api: &dyn ConsensusApi| super::Exchange::ballot_current(api, tip, import, generation, end);
        let check_view = || check(native);
        check_view()?;
        let mut result = self.collect_quorum(ballot, keys, &check_view);
        let key = (ballot.statement.id(), seat);
        self.dials.retain(|scope, peer, address| scope == key && peers[peer] == address);
        // No new connects until this bounded pass has visited every ready
        // peer. A socket failure is local, a view failure ends the pass.
        while let Some(ready) = self.dials.take(|_| true) {
            let peer = ready.peer;
            check_view()?;
            let outgoing = ready.stream(IO_TIMEOUT).and_then(|stream| {
                let route = [seat as u8, peer as u8];
                writes.dispatch(native, peer, stream, frame(&route, &key.0, &ballot.own_vote), check)
            });
            result = result.and(outgoing);
        }
        if !self.fanout.available(Instant::now()) { return result; }
        check_view()?;
        let free = std::array::from_fn(|peer| !self.dials.busy(peer) && !writes.busy(peer));
        result.and(self.fanout.start(Instant::now(), seat, free, |peer| {
            self.dials.start(key, peer, peers[peer], IO_TIMEOUT, wake.clone())
        }))
    }

    pub(super) fn handle_body(
        &mut self,
        r: &mut impl Read,
        ballot: &Ballot,
        local: usize,
        keys: &[[u8; 2592]; 4],
        check_view: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let (signer, vote) = receive_body(r, &ballot.statement, local, keys)?;
        check_view()?;
        retain_once(&ballot.directory, &name(&ballot.statement, signer), &vote)?;
        // Poll ran before ingress. Make the third vote usable by this
        // tick's funding pass, even if the next candidate is too late.
        self.collect_quorum(ballot, keys, check_view)
    }

    fn collect_quorum(&mut self, ballot: &Ballot, keys: &[[u8; 2592]; 4], check_view: impl Fn() -> io::Result<()>) -> io::Result<()> {
        let statement = &ballot.statement;
        let id = statement.id();
        let root = &ballot.directory;
        let filename = format!("{}.packet", statement.parent_authority);
        let path = root.join(&filename);
        let record = Recorded::open(&path)?;
        let cached = self.quorum.filter(|(scope, _)| *scope == id);
        let packet = if let Some(packet) = record.bytes {
            let digest = packet_digest(&packet);
            if let Some((_, pinned)) = cached {
                if pinned != digest {
                    return Err(conflict());
                }
                if record.assembled && record.published {
                    // Neither this hint nor the assembly authorizes a payment.
                    // The funding path reopens and verifies the published file.
                    return Ok(());
                }
            }
            statement.verify_packet(&ballot.opening, keys, &packet)?;
            packet
        } else {
            if cached.is_some() {
                // Both originals disappeared. A later fourth voter could
                // produce a different three-seat subset for the same ID.
                return Err(conflict());
            }
            let mut records = Vec::with_capacity(4);
            for seat in 0..4 {
                let vote = match read_record::<VOTE_BYTES>(&root.join(name(statement, seat))) {
                    Ok(vote) => vote,
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
                    Err(e) => return Err(e),
                };
                records.push(vote);
            }
            let slots = std::array::from_fn(|i| records[i].as_ref().map(|v| v.as_slice()));
            let Some(packet) = statement.packet_from_votes(&ballot.opening, keys, slots)? else { return Ok(()) };
            packet
        };
        // Fix the exact signed subset before publication. Also backfill
        // legacy, verified packets without choosing a new subset.
        if !record.assembled {
            check_view()?;
            retain_once(root, &format!("{}.assembly", statement.parent_authority), &packet)?;
        }
        if !record.published {
            check_view()?;
            retain_once(root, &filename, &packet)?;
        }
        check_view()?;
        self.quorum = Some((id, packet_digest(&packet)));
        Ok(())
    }
}

fn packet_digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

fn conflict() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or conflicting TB1 predecessor quorum original")
}

struct Recorded {
    bytes: Option<Vec<u8>>,
    assembled: bool,
    published: bool,
}

impl Recorded {
    fn open(path: &Path) -> io::Result<Self> {
        let published = read_record::<CERTIFICATE_BYTES>(path)?.map(Vec::from);
        let assembled = read_record::<CERTIFICATE_BYTES>(&path.with_extension("assembly"))?.map(Vec::from);
        if published.is_some() && assembled.is_some() && published != assembled {
            return Err(conflict());
        }
        Ok(Self { published: published.is_some(), assembled: assembled.is_some(), bytes: published.or(assembled) })
    }
}

// A staged packet can only be restored by collect_quorum on the current
// selected view. Keep the original published-only format readable.
pub(super) fn read_packet(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let record = Recorded::open(path)?;
    Ok(if record.published { record.bytes } else { None })
}

pub(super) fn read_record<const N: usize>(path: &Path) -> io::Result<Option<[u8; N]>> {
    let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != N as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 ballot file length"));
    }
    let mut data = [0; N];
    file.read_exact(&mut data)?;
    Ok(Some(data))
}

fn frame<'a>(route: &'a [u8; 2], id: &'a Hash64, vote: &'a [u8]) -> [&'a [u8]; 4] {
    [TAG, route, id.as_byte_slice(), vote]
}

fn receive_body(
    r: &mut impl Read,
    statement: &Statement,
    local: usize,
    keys: &[[u8; 2592]; 4],
) -> io::Result<(usize, [u8; VOTE_BYTES])> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "incorrect predecessor ballot route or statement");
    let mut route = [0; 2];
    let mut id = [0; 64];
    r.read_exact(&mut route)?;
    let signer = usize::from(route[0]);
    if signer >= 4 || signer == local || usize::from(route[1]) != local {
        return Err(bad());
    }
    r.read_exact(&mut id)?;
    if Hash64::from_bytes(id) != statement.id() {
        return Err(bad());
    }
    let mut vote = [0; VOTE_BYTES];
    r.read_exact(&mut vote)?;
    statement.verify_vote(keys, signer, &vote)?;
    Ok((signer, vote))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::DOMAIN;
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn view_change_during_vote_read_or_intent_never_creates_a_new_signature() {
        use std::cell::Cell;
        for stop_after_read in [true, false] {
            let live = Cell::new(true);
            let reserved = Cell::new(false);
            let result = local_vote(
                || live.get().then_some(()).ok_or_else(|| io::ErrorKind::WouldBlock.into()),
                || {
                    live.set(!stop_after_read);
                    Ok(None)
                },
                |already_signed| {
                    assert!(!already_signed);
                    reserved.set(true);
                    live.set(false);
                    Ok(())
                },
                || panic!("stale vote signed"),
                |_| panic!("no signature"),
                |_| panic!("no original"),
            );
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(reserved.get(), !stop_after_read);
        }
    }

    #[test]
    fn transition_after_signing_preserves_the_only_original_before_relay_and_resumes_without_resigning() {
        use std::cell::Cell;
        let live = Cell::new(true);
        let mut saved = None;
        let current = || live.get().then_some(()).ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock));
        let result = local_vote(
            current,
            || Ok(None),
            |already_signed| { assert!(!already_signed); Ok(()) },
            || { live.set(false); Ok(vec![1, 7]) },
            |vote| { assert_eq!(vote, &[1, 7]); Ok(()) },
            |vote| { saved = Some(vote.to_vec()); Ok(()) },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        live.set(true);
        let vote = local_vote(
            current,
            || Ok(saved),
            |already_signed| { assert!(already_signed); Ok(()) },
            || panic!("duplicate signature"),
            |vote| { assert_eq!(vote, &[1, 7]); Ok(()) },
            |_| panic!("rewritten original"),
        ).unwrap();
        assert_eq!(vote, [1, 7]);
    }

    #[test]
    fn uncertain_or_inconsistent_ballot_stays_blocked_without_replacement() {
        for retained in [None, Some(vec![1, 8])] {
            let result = local_vote(
                || Ok(()),
                || Ok(retained),
                |signed| signed.then_some(()).ok_or_else(|| io::ErrorKind::InvalidData.into()),
                || panic!("uncertain intent must not sign"),
                |_| Err(io::ErrorKind::InvalidData.into()),
                |_| panic!("cannot replace a conflicting original"),
            );
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn standby_discards_quorum_without_refilling_the_dial_budget() {
        let mut exchange = Exchange::default();
        let now = Instant::now();
        exchange.fanout.start(now, 0, [true; 4], |_| Ok(())).unwrap();
        exchange.quorum = Some((Hash64::from_u64_word(10), Hash64::from_u64_word(11)));
        exchange.cancel_dials();
        assert!(exchange.quorum.is_none());
        exchange.fanout.start(now, 1, [true; 4], |_| panic!("standby refilled budget")).unwrap();
    }

    #[test]
    fn unpublished_or_conflicting_assembly_cannot_be_read_for_funding() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("quorum.packet");
        let assembly = path.with_extension("assembly");
        let staged = vec![3u8; CERTIFICATE_BYTES];
        std::fs::write(&assembly, &staged).unwrap();
        assert!(read_packet(&path).unwrap().is_none());
        std::fs::write(&path, vec![4u8; CERTIFICATE_BYTES]).unwrap();
        assert_eq!(read_packet(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        std::fs::write(&assembly, &staged[..CERTIFICATE_BYTES - 1]).unwrap();
        assert_eq!(read_packet(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), vec![4u8; CERTIFICATE_BYTES]);
    }

    #[test]
    fn accepts_independent_three_seat_route_and_rejects_mismatched_peer_rows() {
        let h = Hash64::from_u64_word;
        let opening = ScheduleOpening {
            blue_stride: 3,
            daa_stride: 5,
            rounds: std::array::from_fn(|_| kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound {
                vss_and_freeze_blue: [1, 2, 3, 4, 5, 6],
                release_from_daa: 14,
                deadline_exclusive_daa: 19,
                freeze_policy: h(22),
            }),
        };
        let statement = Statement {
            genesis: h(11),
            policy: h(12),
            parent_authority: h(13),
            parent_assignment: h(14),
            role_round: h(15),
            freeze: h(16),
            role_result: h(17),
            generation: 8,
            key_commitments: [h(19); 4],
            plan: h(20),
            schedule: opening.commitment(),
            deadline_exclusive_daa: 80,
        };
        let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let pubkeys = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        let root = tempfile::tempdir().unwrap();
        let directory = directory(root.path(), &statement).unwrap();
        let mut vote = vec![0];
        vote.extend_from_slice(ml_dsa_87::sign(&keys[0].signing_key, &statement.message(), DOMAIN, [0; 32]).unwrap().as_slice());
        let ballot = Ballot { statement, directory, opening, own_vote: vote };
        let path = ballot.directory.join(format!("{}.packet", ballot.statement.parent_authority));
        let mut exchange = Exchange::default();
        let statement = &ballot.statement;
        for signer in [1, 2, 3] {
            let mut vote = vec![signer as u8];
            vote.extend_from_slice(
                ml_dsa_87::sign(&keys[signer].signing_key, &statement.message(), DOMAIN, [0; 32]).unwrap().as_slice(),
            );
            let mut wire = Vec::new();
            let route = [signer as u8, 0];
            let id = statement.id();
            assert!(super::super::write_checked_frame(&mut wire, frame(&route, &id, &vote), || Err(io::ErrorKind::WouldBlock.into())).is_err());
            assert!(wire.is_empty());
            super::super::write_checked_frame(&mut wire, frame(&route, &id, &vote), || Ok(())).unwrap();
            let (from, verified) = receive_body(&mut &wire[4..], statement, 0, &pubkeys).unwrap();
            assert_eq!(from, signer);
            assert_eq!(verified.as_slice(), vote.as_slice());
            if signer == 3 {
                // A view change between durable receipt and assembly must
                // preserve the vote without publishing a stale certificate.
                let checked = std::cell::Cell::new(false);
                let stale = exchange.handle_body(&mut &wire[4..], &ballot, 0, &pubkeys, || {
                    if checked.replace(true) { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) }
                });
                assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
                assert!(!path.exists());
                assert_eq!(std::fs::read(ballot.directory.join(name(statement, from))).unwrap(), vote);
            }
            exchange.handle_body(&mut &wire[4..], &ballot, 0, &pubkeys, || Ok(())).unwrap();
            assert_eq!(std::fs::read(ballot.directory.join(name(statement, from))).unwrap(), vote);
            assert_eq!(path.exists(), signer == 3, "complete the quorum before the next poll");
            assert!(receive_body(&mut &wire[4..wire.len() - 1], statement, 0, &pubkeys).is_err());
            assert!(receive_body(&mut &wire[4..], statement, 2, &pubkeys).is_err());
            wire[4] = (signer % 3 + 1) as u8;
            assert!(receive_body(&mut &wire[4..], statement, 0, &pubkeys).is_err());
            wire[4] = signer as u8;
            wire[6] ^= 1;
            assert!(receive_body(&mut &wire[4..], statement, 0, &pubkeys).is_err());
        }
        Exchange::default().collect_quorum(&ballot, &pubkeys, || Ok(())).unwrap();
        let saved = std::fs::read(&path).unwrap();
        retain_once(&ballot.directory, &name(&ballot.statement, 0), &ballot.own_vote).unwrap();
        Exchange::default().collect_quorum(&ballot, &pubkeys, || Ok(())).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        // Seat zero arrived after the original [1, 2, 3] quorum.
        // A restart must never choose [0, 1, 2] to repair publication.
        let assembly = path.with_extension("assembly");
        assert_eq!(std::fs::read(&assembly).unwrap(), saved);
        std::fs::remove_file(&path).unwrap();
        assert!(read_packet(&path).unwrap().is_none());
        let stale = exchange.collect_quorum(&ballot, &pubkeys, || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!path.exists());
        exchange.collect_quorum(&ballot, &pubkeys, || Ok(())).unwrap();
        assert_eq!(read_packet(&path).unwrap().unwrap(), saved);
        std::fs::remove_file(&path).unwrap();
        Exchange::default().collect_quorum(&ballot, &pubkeys, || Ok(())).unwrap();
        assert_eq!(read_packet(&path).unwrap().unwrap(), saved);
        // Upgrade a legacy published-only record without rewriting it.
        std::fs::remove_file(&assembly).unwrap();
        assert_eq!(read_packet(&path).unwrap().unwrap(), saved);
        Exchange::default().collect_quorum(&ballot, &pubkeys, || Ok(())).unwrap();
        assert_eq!(std::fs::read(&assembly).unwrap(), saved);
        let mut amended_opening = ballot.opening.clone();
        amended_opening.rounds[2].vss_and_freeze_blue[5] += 1;
        let mut amended: Statement = borsh::from_slice(&borsh::to_vec(&ballot.statement).unwrap()).unwrap();
        amended.schedule = amended_opening.commitment();
        amended.plan = h(25);
        assert_ne!(amended.id(), ballot.statement.id());
        assert_eq!(name(&amended, 0), name(&ballot.statement, 0));
        assert!(amended.verify_packet(&amended_opening, &pubkeys, &saved).is_err());
        assert!(ballot.statement.verify_packet(&amended_opening, &pubkeys, &saved).is_err());
        let mut amended_vote = vec![0];
        amended_vote.extend_from_slice(ml_dsa_87::sign(&keys[0].signing_key, &amended.message(), DOMAIN, [0; 32]).unwrap().as_slice());
        assert!(retain_once(&ballot.directory, &name(&amended, 0), &amended_vote).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        let mut damaged = saved;
        damaged[0] ^= 1;
        std::fs::write(&path, &damaged).unwrap();
        assert!(read_packet(&path).is_err());
        assert!(exchange.collect_quorum(&ballot, &pubkeys, || Ok(())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
        assert!(Exchange::default().collect_quorum(&ballot, &pubkeys, || Ok(())).is_err());
    }
}
