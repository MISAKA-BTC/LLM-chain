//! Initial TB1 carriage custody. The caller holds the resident Holder mutex
//! and supplies the selected, already verified native action. No byte-string
//! signing API, clock override or alternate signer is exposed.
mod exchange;
pub(super) mod wire;
pub(super) use exchange::Session;

use super::{
    ConfiguredHolder, Worker, read_key,
    successor_exchange::{funding::bounded_packet, retain_once},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::palw_operator_id_v2,
    palw_tb1::{
        carriage::{self, Authority, Proof, QUORUM, Reservation, Rules, SigningAction, SigningRequest, Statement, TimeVote},
        carriage_block::Candidate,
        carriage_genesis,
        direct::Config,
    },
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair};
use std::{fs, io, os::unix::fs::MetadataExt, path::Path};

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn uncertain() -> io::Error {
    invalid("SigningStateUncertain: incomplete or conflicting TB1 carriage reservation")
}

/// Only the component holding the original directory lease can serve this
/// request. Recheck the transaction, duty, DAA, slot, original consumption,
/// payment and capacity on the same native view at each callback.
pub(super) struct Context<'a> {
    pub root: &'a Path,
    pub params: &'a Params,
    pub candidate: &'a Candidate,
    pub authority: &'a Authority,
}

fn check_root(root: &Path, lease: &fs::File) -> io::Result<()> {
    let dir = root.symlink_metadata()?;
    let held = lease.metadata()?;
    let local = root.join(".holder-service.lock").symlink_metadata()?;
    if !dir.is_dir()
        || root.canonicalize()? != root
        || dir.mode() & 0o077 != 0
        || dir.uid() != unsafe { libc::geteuid() }
        || !local.is_file()
        || local.nlink() != 1
        || (held.dev(), held.ino()) != (local.dev(), local.ino())
    {
        return Err(invalid("wrong TB1 carriage custody directory"));
    }
    Ok(())
}

fn local_window(rules: &Rules, statement: &Statement, now: u64) -> io::Result<()> {
    if rules.slot(now)? != statement.slot
        || now <= statement.parent.clock_ms
        || now < statement.stamp_ms.saturating_sub(rules.max_skew_ms)
        || now >= statement.original.deadline_ms
    {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "outside current TB1 carriage signing window"));
    }
    Ok(())
}

fn operator(root: &Path, params: &Params, authority: &Authority, seat: u8) -> io::Result<MLDSA87KeyPair> {
    let config = Config::selected(params)?;
    let seats = config.resolve(params)?;
    let i = usize::from(seat);
    // resolve() matched each Genesis BondRegistered.operator_pubkey to its
    // registered operator identity and outpoint. Verify the complete roster.
    if i >= seats.len() || seats.iter().zip(&authority.keys).any(|(row, key)| row.operator != palw_operator_id_v2(key)) {
        return Err(invalid("TB1 carriage roster differs from Genesis operator bindings"));
    }
    let key = seat_key(root, config.seats[i].index)?;
    if key.verification_key.as_slice() != authority.keys[i] {
        return Err(invalid("TB1 carriage operator key does not own the requested seat"));
    }
    Ok(key)
}

fn seat_key(root: &Path, index: u32) -> io::Result<MLDSA87KeyPair> {
    let path = root.join(format!("bond-{index}-operator.seed"));
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.mode() & 0o777 != 0o600 || meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(invalid("unprotected TB1 carriage operator key"));
    }
    Ok(ml_dsa_87::generate_key_pair(read_key(&path)?))
}

// A clock vote and the carrier signature may coexist for a single statement.
// Store at most two immutable, ordered reservation/result pairs per signer.
// Each reservation includes its predecessor; a later record cannot repair
// missing earlier evidence or permit signing a second time.
#[derive(BorshSerialize, BorshDeserialize)]
enum Signed {
    Time(Box<TimeVote>),
    Carrier(Box<Proof>),
}

struct Journal<'a> {
    root: &'a Path,
    rules: &'a Rules,
    authority: &'a Authority,
    statement: Statement,
    seat: u8,
    key: Hash64,
}

struct History {
    prior: Option<Reservation>,
    time: Option<Box<TimeVote>>,
    carrier: Option<Box<Proof>>,
}

impl<'a> Journal<'a> {
    fn open(root: &'a Path, rules: &'a Rules, authority: &'a Authority, statement: Statement, seat: u8) -> io::Result<Self> {
        // The index uses only domain, Genesis, absolute slot and signer.
        // A fresh vote always takes its own reading, never the proposal time.
        let key = statement.time_request(rules, authority, seat, statement.stamp_ms)?.key();
        Ok(Self { root, rules, authority, statement, seat, key })
    }

    fn name(&self, n: u8, suffix: &str) -> String {
        format!("tb1-carriage-v1-{}-{n}.{suffix}", self.key)
    }

    fn restore(&self) -> io::Result<History> {
        let mut history = History { prior: None, time: None, carrier: None };
        for n in 0..2 {
            let intent = bounded_packet(&self.root.join(self.name(n, "intent")), 512)?;
            let signed = bounded_packet(&self.root.join(self.name(n, "signed")), carriage::PROOF_BYTES + 1)?;
            let (intent, signed) = match (intent, signed) {
                (None, None) => continue,
                (Some(intent), Some(signed)) if n == 0 || history.prior.is_some() => (intent, signed),
                _ => return Err(uncertain()),
            };
            let saved: Reservation = borsh::from_slice(&intent)?;
            let request = match borsh::from_slice::<Signed>(&signed)? {
                Signed::Time(vote) => {
                    if vote.seat != self.seat {
                        return Err(uncertain());
                    }
                    let request = self.statement.time_request(self.rules, self.authority, vote.seat, vote.time_ms)?;
                    request.verify(self.authority, &vote.signature)?;
                    history.time = Some(vote);
                    request
                }
                Signed::Carrier(proof) => {
                    let request = self.statement.carrier_request(self.rules, self.authority, &proof.votes)?;
                    request.verify(self.authority, &proof.signature)?;
                    history.carrier = Some(proof);
                    request
                }
            };
            if request.key() != self.key || request.reserve(history.prior)? != SigningAction::Persist(saved) {
                return Err(uncertain());
            }
            history.prior = Some(saved);
        }
        Ok(history)
    }

    fn issue(
        &self,
        key: &MLDSA87KeyPair,
        request: SigningRequest,
        prior: Option<Reservation>,
        mut guard: impl FnMut() -> io::Result<()>,
        packet: impl FnOnce([u8; MLDSA87_SIGNATURE_LEN]) -> Signed,
    ) -> io::Result<Signed> {
        if self.key != request.key()
            || self.seat != request.seat()
            || key.verification_key.as_slice() != self.authority.keys[usize::from(self.seat)]
        {
            return Err(invalid("different TB1 carriage signer"));
        }
        let SigningAction::Persist(next) = request.reserve(prior)? else { return Err(uncertain()) };
        let index = u8::from(prior.is_some());
        let name = self.name(index, "intent");
        if bounded_packet(&self.root.join(&name), 512)?.is_some() {
            return Err(uncertain());
        }
        guard()?;
        retain_once(self.root, &name, &borsh::to_vec(&next)?)?;
        guard()?;
        let signature = crate::gc2_bootstrap::sign_leaf(&key.signing_key, request.message(), request.domain(), [0; 32])?;
        request.verify(self.authority, signature.as_slice())?;
        let result = packet(signature.as_slice().try_into().map_err(|_| uncertain())?);
        // Keep the signed bytes even if the parent changed while signing.
        retain_once(self.root, &self.name(index, "signed"), &borsh::to_vec(&result)?)?;
        guard()?;
        Ok(result)
    }
}

impl Context<'_> {
    fn open(&self, holder: &mut ConfiguredHolder, seat: u8) -> io::Result<(Journal<'_>, MLDSA87KeyPair)> {
        if !matches!(holder.worker, Worker::WaitingDirect(_) | Worker::Successor(_)) {
            return Err(invalid("TB1 carriage needs a resident direct Holder"));
        }
        check_root(self.root, holder._directory_lease.as_ref().ok_or_else(uncertain)?)?;
        carriage_genesis::check(self.params)?;
        let rules = self.params.palw_tb1_carriage.as_ref().ok_or_else(|| invalid("no Genesis TB1 carriage contract"))?;
        let network = palw_network_domain_v2_for(self.params.net.to_string().as_bytes(), Some(self.params.genesis.hash));
        let selected = self.candidate.statement();
        if selected.parent.network != network || selected.parent.genesis != self.params.genesis.hash {
            return Err(invalid("different TB1 carriage Genesis"));
        }
        let statement = carriage::prepare(rules, &selected.parent, self.authority, &selected.original, selected.stamp_ms)?;
        if &statement != selected {
            return Err(invalid("changed native TB1 carriage statement"));
        }
        let journal = Journal::open(self.root, rules, self.authority, statement, seat)?;
        Ok((journal, operator(self.root, self.params, self.authority, seat)?))
    }

    pub(super) fn time_vote(
        &self,
        holder: &mut ConfiguredHolder,
        seat: u8,
        mut recheck: impl FnMut() -> io::Result<()>,
    ) -> io::Result<TimeVote> {
        let time_ms = kaspa_core::time::unix_now();
        let (journal, key) = self.open(holder, seat)?;
        let mut guard = || {
            recheck()?;
            local_window(journal.rules, &journal.statement, kaspa_core::time::unix_now())
        };
        guard()?;
        let history = journal.restore()?;
        if let Some(vote) = history.time {
            guard()?;
            return Ok(*vote);
        }
        let request = journal.statement.time_request(journal.rules, self.authority, seat, time_ms)?;
        match journal
            .issue(&key, request, history.prior, guard, |signature| Signed::Time(Box::new(TimeVote { seat, time_ms, signature })))?
        {
            Signed::Time(vote) => Ok(*vote),
            _ => Err(uncertain()),
        }
    }

    /// A restarted producer needs no second vote collection to re-send a
    /// completed proof. It still needs the same fully checked candidate.
    pub(super) fn retained_carrier(
        &self,
        holder: &mut ConfiguredHolder,
        mut recheck: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Option<Proof>> {
        let (journal, _) = self.open(holder, self.candidate.statement().seat)?;
        recheck()?;
        let history = journal.restore()?;
        recheck()?;
        local_window(journal.rules, &journal.statement, kaspa_core::time::unix_now())?;
        Ok(history.carrier.map(|proof| *proof))
    }

    pub(super) fn carrier(
        &self,
        holder: &mut ConfiguredHolder,
        votes: [TimeVote; QUORUM],
        mut recheck: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Proof> {
        let seat = self.candidate.statement().seat;
        let (journal, key) = self.open(holder, seat)?;
        let mut guard = || {
            recheck()?;
            local_window(journal.rules, &journal.statement, kaspa_core::time::unix_now())
        };
        guard()?;
        let history = journal.restore()?;
        let request = journal.statement.carrier_request(journal.rules, self.authority, &votes)?;
        if let Some(proof) = history.carrier {
            if request.reserve(history.prior)? != SigningAction::ReplayOnly {
                return Err(uncertain());
            }
            guard()?;
            return Ok(*proof);
        }
        match journal.issue(&key, request, history.prior, guard, |signature| Signed::Carrier(Box::new(Proof { votes, signature })))? {
            Signed::Carrier(proof) => Ok(*proof),
            _ => Err(uncertain()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carriage::{Original, Purpose, SelectedParent, Stage};

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }

    pub(super) fn inputs() -> (Rules, Authority, Statement, MLDSA87KeyPair) {
        let key = ml_dsa_87::generate_key_pair([19; 32]);
        let rules = Rules {
            version: 1,
            origin_ms: 1_000,
            interval_ms: 1_000,
            slot_limit: 9,
            order: [0, 1, 2, 3],
            max_faults: 1,
            quorum: 3,
            max_skew_ms: 10,
            signature_ms: 10,
            propagation_ms: 20,
            verification_ms: 10,
        };
        let parent = SelectedParent {
            network: h(1),
            genesis: h(2),
            rules: rules.id(),
            block: h(3),
            state_root: h(4),
            clock_ms: 1_000,
            daa: 1,
            last_slot: None,
        };
        let mut authority = Authority {
            kind: Stage::Genesis,
            id: h(5),
            term: h(6),
            first_slot: 0,
            end_slot: 9,
            active_mask: 15,
            keys: std::array::from_fn(|i| [1 + i as u8; 2592]),
        };
        authority.keys[0] = key.verification_key.as_slice().try_into().unwrap();
        let original = Original {
            purpose: Purpose::Register,
            round: None,
            id: h(7),
            fees: h(8),
            reservation: h(9),
            deadline_ms: 1_900,
            deadline_daa: 10,
        };
        let s = carriage::prepare(&rules, &parent, &authority, &original, 1_200).unwrap();
        (rules, authority, s, key)
    }

    fn vote(signature: [u8; MLDSA87_SIGNATURE_LEN]) -> Signed {
        Signed::Time(Box::new(TimeVote { seat: 0, time_ms: 1_201, signature }))
    }

    #[test]
    fn carriage_custody_rejects_another_directory_and_expired_resend() {
        let (rules, _, statement, _) = inputs();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let lease = ConfiguredHolder::lease_directory(&root).unwrap();
        check_root(&root, &lease).unwrap();
        let other = tempfile::tempdir().unwrap();
        let other_lease = ConfiguredHolder::lease_directory(other.path()).unwrap();
        assert!(check_root(&root, &other_lease).is_err());
        assert!(local_window(&rules, &statement, 1_189).is_err());
        local_window(&rules, &statement, 1_899).unwrap();
        assert!(local_window(&rules, &statement, 1_900).is_err());
        assert!(local_window(&rules, &statement, 2_001).is_err());
    }

    #[test]
    fn carriage_replays_the_complete_proof_without_new_votes_or_signatures() {
        let (rules, mut authority, mut s, key) = inputs();
        let dir = tempfile::tempdir().unwrap();
        let keys: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([19 + i as u8; 32]));
        authority.keys = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        s = carriage::prepare(&rules, &s.parent, &authority, &s.original, s.stamp_ms).unwrap();
        let open = || Journal::open(dir.path(), &rules, &authority, s, 0).unwrap();
        let own = s.time_request(&rules, &authority, 0, 1_201).unwrap();
        open().issue(&key, own, None, || Ok(()), vote).unwrap();
        let first = open().restore().unwrap();
        let other = |seat: u8| {
            let request = s.time_request(&rules, &authority, seat, 1_202).unwrap();
            let sig =
                crate::gc2_bootstrap::sign_leaf(&keys[usize::from(seat)].signing_key, request.message(), request.domain(), [0; 32])
                    .unwrap();
            TimeVote { seat, time_ms: 1_202, signature: sig.as_slice().try_into().unwrap() }
        };
        let votes = [*first.time.unwrap(), other(1), other(2)];
        let request = s.carrier_request(&rules, &authority, &votes).unwrap();
        let sent = open()
            .issue(&key, request, first.prior, || Ok(()), |signature| Signed::Carrier(Box::new(Proof { votes, signature })))
            .unwrap();
        let restored = open().restore().unwrap();
        assert_eq!(request.reserve(restored.prior).unwrap(), SigningAction::ReplayOnly);
        let saved = restored.carrier.unwrap();
        carriage::verify(&rules, &s.parent, &authority, &s.original, s.stamp_ms, &saved).unwrap();
        assert_eq!(borsh::to_vec(&Signed::Carrier(saved)).unwrap(), borsh::to_vec(&sent).unwrap());
        fs::remove_file(dir.path().join(open().name(0, "signed"))).unwrap();
        assert!(open().restore().is_err());
    }

    #[test]
    fn carriage_crash_after_intent_never_restarts_the_signing_attempt() {
        let (rules, authority, statement, key) = inputs();
        let dir = tempfile::tempdir().unwrap();
        let open = || Journal::open(dir.path(), &rules, &authority, statement, 0).unwrap();
        let request = statement.time_request(&rules, &authority, 0, 1_201).unwrap();
        let mut checks = 0;
        let stopped = open().issue(
            &key,
            request,
            None,
            || {
                checks += 1;
                if checks == 2 {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            },
            |_| panic!("must not sign after selected-parent change"),
        );
        assert!(stopped.is_err());
        assert_eq!(checks, 2);
        assert!(open().restore().is_err());
        assert!(open().issue(&key, request, None, || Ok(()), vote).is_err());
        assert!(!dir.path().join(open().name(0, "signed")).exists());
    }

    #[test]
    fn carriage_restart_returns_only_the_stored_vote_for_the_original_parent() {
        let (rules, authority, statement, key) = inputs();
        let dir = tempfile::tempdir().unwrap();
        let open = |s| Journal::open(dir.path(), &rules, &authority, s, 0).unwrap();
        let request = statement.time_request(&rules, &authority, 0, 1_201).unwrap();
        let mut checks = 0;
        // Reorg after the signing call: save the exact output, withhold it.
        assert!(
            open(statement)
                .issue(
                    &key,
                    request,
                    None,
                    || {
                        checks += 1;
                        if checks == 3 {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        Ok(())
                    },
                    vote
                )
                .is_err()
        );
        assert_eq!(checks, 3);
        let history = open(statement).restore().unwrap();
        let saved = history.time.unwrap();
        assert_eq!(saved.time_ms, 1_201);
        request.verify(&authority, &saved.signature).unwrap();
        assert_eq!(request.reserve(history.prior).unwrap(), SigningAction::ReplayOnly);
        assert!(open(statement).issue(&key, request, history.prior, || Ok(()), vote).is_err());
        let mut changed = statement;
        changed.parent.block = h(50);
        assert!(open(changed).restore().is_err());
        changed = statement;
        changed.original.reservation = h(51);
        assert!(open(changed).restore().is_err());
        fs::remove_file(dir.path().join(open(statement).name(0, "intent"))).unwrap();
        assert!(open(statement).restore().is_err());
    }
}
