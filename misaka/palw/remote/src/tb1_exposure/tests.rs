use super::*;
use kaspa_consensus_core::palw_tb1::{
    Tb1Field,
    qualification::{Tb1DealerEnd, Tb1PreparationCut, Tb1Ready, Tb1Roster, Tb1VssEnd},
    releases::{Tb1ReleaseContext, Tb1ReleaseCut, Tb1ReleaseSet, Tb1SignedRelease},
    signatures::{READY_CONTEXT, RELEASE_CONTEXT, ready_message},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair};
use std::{collections::BTreeMap, fs, os::unix::process::ExitStatusExt, process::Command, sync::LazyLock};
use tempfile::tempdir;

const ROUND: &[u8] = b"private custody EXEC";
const Q: [usize; 3] = [0, 1, 2];
static QUALIFIED: LazyLock<Tb1Qualification<'static>> = LazyLock::new(qualified);
fn original() -> Tb1ReleaseContext<'static> {
    Tb1ReleaseContext { round_ref: ROUND, qual_root: QUALIFIED.root(), freeze_id: [31; 64] }
}
const LIMIT: usize = 2048;
const CHILD_DIR: &str = "MISAKA_PRIVATE_TB1_CUSTODY_TEST_DIRECTORY";
static KEYS: LazyLock<Vec<MLDSA87KeyPair>> = LazyLock::new(|| (0..4).map(|slot| ml_dsa_87::generate_key_pair([slot; 32])).collect());
static PUBLIC: LazyLock<Vec<MLDSA87VerificationKey>> = LazyLock::new(|| KEYS.iter().map(|k| k.verification_key.clone()).collect());
static COORDINATES: LazyLock<Vec<Tb1Field>> = LazyLock::new(|| (1..=4).map(field).collect());

// The reader fixture has selected chains 1-2-3 and 1-4-5. Signatures and storage are real.
use kaspa_consensus_core::{errors::consensus::ConsensusResult, palw_native_settlement_v1::NativeSettlementSnapshotV1};
use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
struct Branch {
    tip: u64,
    finalized: Option<u64>,
}
const A: Branch = Branch { tip: 3, finalized: Some(2) };
const B: Branch = Branch { tip: 5, finalized: Some(4) };
fn block(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn freeze(context: Tb1ReleaseContext<'_>) -> Tb1HolderFreeze {
    Tb1HolderFreeze {
        accepting_block: block(2),
        qual_root: context.qual_root,
        freeze_id: context.freeze_id,
        release_from_daa: 17,
        deadline_exclusive_daa: 25,
    }
}
impl ConsensusApi for Branch {
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), true))
    }

    fn palw_tb1_short_freeze(&self, tip: Hash64, round: Hash64) -> io::Result<Option<[Hash64; 3]>> {
        assert_eq!(tip, self.get_sink());
        Ok((tip == block(3) && round == block(100)).then_some([tip, block(2), Hash64::from_bytes([31; 64])]))
    }

    fn get_header(&self, hash: Hash64) -> ConsensusResult<std::sync::Arc<kaspa_consensus_core::header::Header>> {
        let mut header = kaspa_consensus_core::header::Header::from(&kaspa_consensus_core::config::genesis::SIMNET_GENESIS);
        header.hash = hash;
        header.daa_score = 19;
        Ok(std::sync::Arc::new(header))
    }
    fn get_sink(&self) -> Hash64 {
        block(self.tip)
    }
    fn get_native_settlement_snapshot(&self) -> ConsensusResult<Option<NativeSettlementSnapshotV1>> {
        Ok(Some(NativeSettlementSnapshotV1 {
            version: 1,
            ruleset_id: Default::default(),
            policy_id: block(22),
            retirement_daa: 0,
            generation: self.get_sink(),
            frontier: Some(self.get_sink()),
            latest: Some(self.get_sink()),
            safe: self.finalized.map(block),
            finalized: self.finalized.map(block),
            depth: 1,
            unique_work: "1".into(),
            stop: None,
        }))
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        Ok(low == high || low == block(1) || (low == block(2) && high == block(3)) || (low == block(4) && high == block(5)))
    }
}

#[test]
fn short_share_requires_matching_certificate_and_halts_on_close_reorg() {
    let dir = tempdir().unwrap();
    let id = [18; 64];
    let slot = 0;
    type Journal = HolderJournal<Vec<u8>>;
    Journal::provision_bound(dir.path(), id, slot).unwrap();
    let branch = Branch { tip: 3, finalized: Some(1) };
    let (mut journal, _) = Journal::resume_bound(dir.path(), id, Vec::new(), slot).unwrap();
    let cut = freeze(original());
    let epoch = stable_import_epoch(&branch).unwrap();
    journal.short_round = Some(block(101));
    assert!(journal.reserve_message(&branch, cut, b"release", epoch, None).is_err());
    journal.short_round = Some(block(100));
    let other = Tb1HolderFreeze { freeze_id: [32; 64], ..cut };
    assert!(journal.reserve_message(&branch, other, b"release", epoch, None).is_err());
    assert!(journal.read_record().unwrap().is_none());
    journal.reserve_message(&branch, cut, b"release", epoch, None).unwrap();
    drop(journal);
    let (mut journal, anchor) = Journal::resume_bound(dir.path(), id, Vec::new(), slot).unwrap();
    assert_eq!(anchor, Some(block(2)));
    journal.short_round = Some(block(100));
    journal.observe_branch(&branch).unwrap();
    let previous = journal.read_record().unwrap();
    assert!(journal.reserve_message(&branch, cut, b"different release", epoch, previous).is_err());
    let error = journal.observe_branch(&B).unwrap_err();
    assert!(matches!(custody_cause(&error), Tb1CustodyError::Halted));
    drop(journal);
    let (reopened, _) = Journal::resume_bound_with_policy(dir.path(), id, Vec::new(), slot, Some(block(100))).unwrap();
    assert!(matches!(reopened.check_halt(), Err(Tb1CustodyError::Halted)));
}

#[test]
fn successor_restart_observes_both_withdrawn_exposures_without_a_selected_receipt() {
    use libcrux_ml_dsa::ml_dsa_65;
    let root = tempdir().unwrap();
    let dir = root.path().join("testnet12-successor-custody");
    fs::create_dir(&dir).unwrap();
    let key = ml_dsa_65::generate_key_pair([17; 32]).verification_key;
    let ids = [[1; 64], [2; 64]];
    for id in ids {
        SuccessorExposureJournal::provision_bound(&dir, id, 0).unwrap();
        let (mut journal, _) = SuccessorExposureJournal::resume_bound(&dir, id, key.clone(), 0).unwrap();
        journal.reserve_message(&A, freeze(original()), b"release", stable_import_epoch(&A).unwrap(), None).unwrap();
    }
    let mut restarted = successor_dealer::SuccessorReleaseJournals::default();
    assert!(restarted.observe(&B, root.path(), 0, || Ok(key.clone())).is_err());
    drop(restarted);
    for id in ids {
        let error = SuccessorExposureJournal::resume_bound(&dir, id, key.clone(), 0).err().unwrap();
        assert!(matches!(custody_cause(&error), Tb1CustodyError::Halted));
    }
}

fn field(value: u8) -> Tb1Field {
    let mut bytes = [0; 66];
    bytes[65] = value;
    Tb1Field::from_bytes(&bytes).unwrap()
}

fn qualified() -> Tb1Qualification<'static> {
    qualified_for(ROUND)
}

fn qualified_for(round_ref: &[u8]) -> Tb1Qualification<'_> {
    let ends: Vec<_> = (0..4)
        .map(|d| Some(Tb1DealerEnd { end: Tb1VssEnd { transcript_root: [d; 64], end_anchor: [12; 64] }, position: 8 }))
        .collect();
    let mut ready = Vec::new();
    for dealer in Q {
        for slot in 0..3 {
            ready.push(Tb1Ready {
                round_ref,
                dealer_slot: dealer,
                holder_slot: slot,
                end: ends[dealer].unwrap().end,
                position: 10,
                signature: &[],
            });
        }
    }
    let signatures: Vec<_> = ready
        .iter()
        .map(|r| {
            ml_dsa_87::sign(&KEYS[r.holder_slot].signing_key, &ready_message(r, LIMIT).unwrap(), READY_CONTEXT, [52; 32]).unwrap()
        })
        .collect();
    for (row, sig) in ready.iter_mut().zip(&signatures) {
        row.signature = sig.as_slice();
    }
    let cut = Tb1PreparationCut { round_ref, deadline_position: 12, observed_through: 12, dealer_ends: &ends, ready: &ready };
    Tb1Qualification::resolve(
        Tb1Roster { coordinates: &COORDINATES, holder_keys: &PUBLIC, f: 1 },
        round_ref,
        [21; 64], // reserved resources reference
        &Q,
        &cut,
        12,
        LIMIT,
    )
    .unwrap()
}

#[test]
fn round16_close_requires_its_fixed_position_and_a_stable_selected_view() {
    use super::publication::NativePublicationGate;
    use kaspa_consensus_core::{
        header::Header,
        palw_tb1::freeze::{Tb1MiningClosure, Tb1MiningPurpose, Tb1MiningRound},
        trusted::ExternalGhostdagData,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct CloseView {
        round: Tb1MiningRound,
        branch: Branch,
        blue: u64,
        daa: u64,
        marker: [u8; 64],
        move_at_commitment: bool,
        lose_finality_at_second_tip_header: bool,
        reads: AtomicUsize,
        commitments: AtomicUsize,
    }
    impl ConsensusApi for CloseView {
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }

        fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
            let mut header = (*self.branch.get_header(hash)?).clone();
            if hash == block(2) {
                header.blue_score = self.blue;
                header.daa_score = self.daa;
            } else {
                self.reads.fetch_add(1, Ordering::Relaxed);
                header.blue_score = self.round.close_blue_score + 2;
                header.daa_score = self.round.release_from_daa;
            }
            Ok(Arc::new(header))
        }
        fn get_ghostdag_data(&self, _: Hash64) -> ConsensusResult<ExternalGhostdagData> {
            Ok(ExternalGhostdagData {
                blue_score: self.blue,
                blue_work: Default::default(),
                selected_parent: block(1),
                mergeset_blues: Vec::new(),
                mergeset_reds: Vec::new(),
                blues_anticone_sizes: Default::default(),
            })
        }
        fn palw_coinbase_commits_to(&self, chain: [u8; 64], hash: Hash64, commitment: &[u8; 64]) -> ConsensusResult<bool> {
            self.commitments.fetch_add(1, Ordering::Relaxed);
            Ok(chain == self.round.chain_id && hash == block(2) && commitment == &self.marker)
        }
        fn get_sink(&self) -> Hash64 {
            if self.move_at_commitment && self.commitments.load(Ordering::Relaxed) > 0 { B.get_sink() } else { self.branch.get_sink() }
        }
        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            self.branch.is_chain_ancestor_of(low, high)
        }
        fn get_native_settlement_snapshot(&self) -> ConsensusResult<Option<NativeSettlementSnapshotV1>> {
            let mut snapshot = self.branch.get_native_settlement_snapshot()?.unwrap();
            if self.lose_finality_at_second_tip_header && self.reads.load(Ordering::Relaxed) >= 2 {
                snapshot.finalized = Some(block(1));
            }
            Ok(Some(snapshot))
        }
    }

    let round = Tb1MiningRound {
        chain_id: [32; 64],
        roster_root: Tb1Roster { coordinates: &COORDINATES, holder_keys: &PUBLIC, f: 1 }.root().unwrap(),
        role_epoch: 1,
        logical_round: 16,
        purpose: Tb1MiningPurpose::Panel,
        schedule_id: [33; 64],
        close_blue_score: 181382,
        release_from_daa: 90741,
        deadline_exclusive_daa: 256802,
    };
    let id = round.id();
    let q = qualified_for(&id);
    let closure = Tb1MiningClosure { round, qual_root: q.root(), consumer_set_root: [34; 64], policy_root: [35; 64] };
    let view = || CloseView {
        round,
        branch: A,
        blue: round.close_blue_score,
        daa: round.release_from_daa - 1,
        marker: closure.commitment(block(1)),
        move_at_commitment: false,
        lose_finality_at_second_tip_header: false,
        reads: AtomicUsize::new(0),
        commitments: AtomicUsize::new(0),
    };
    let resolve = |native: &CloseView| Tb1HolderFreeze::resolve(native, block(2), &closure, &q).map(|freeze| freeze.freeze_id);
    let observe = |native: &CloseView| NativePublicationGate::observe(native, block(2), &closure, &q).map(|_| ());
    assert_eq!(resolve(&view()).unwrap(), closure.commitment(block(1)));
    assert!(resolve(&CloseView { blue: round.close_blue_score + 1, ..view() }).is_err());
    assert!(resolve(&CloseView { daa: round.release_from_daa, ..view() }).is_err());
    assert!(resolve(&CloseView { marker: closure.commitment(block(4)), ..view() }).is_err());
    assert!(resolve(&CloseView { branch: B, ..view() }).unwrap_err().to_string().contains("outside selected history"));
    assert_eq!(resolve(&CloseView { move_at_commitment: true, ..view() }).unwrap_err().kind(), ErrorKind::WouldBlock);
    observe(&view()).unwrap();
    assert_eq!(observe(&CloseView { lose_finality_at_second_tip_header: true, ..view() }).unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn shares(slot: usize) -> Vec<(usize, Tb1Field)> {
    Q.map(|d| (d, field(10 + d as u8 + 3 * (slot as u8 + 1)))).to_vec()
}

#[test]
fn custody_process() {
    let Some(dir) = std::env::var_os(CHILD_DIR) else { return };
    let slot: usize = std::env::var("MISAKA_TB1_TEST_SLOT").unwrap().parse().unwrap();
    let mode = std::env::var("MISAKA_TB1_TEST_MODE").unwrap();
    let context = if mode == "competing-freeze" { Tb1ReleaseContext { freeze_id: [32; 64], ..original() } } else { original() };
    let shares = shares(slot);
    let row = Tb1HolderRelease { context, holder_slot: slot, shares: &shares };
    let dir = Path::new(&dir);
    let resumed = Tb1ExposureJournal::resume(dir, ROUND, &PUBLIC[slot], slot as u32);
    if mode == "expect-halted" {
        assert!(matches!(resumed.err().as_ref().map(custody_cause), Some(Tb1CustodyError::Halted)));
        return;
    }
    if mode == "expect-torn-marker" {
        assert!(matches!(resumed.err().as_ref().map(custody_cause), Some(Tb1CustodyError::Corrupt(_))));
        return;
    }
    let mut journal = resumed.unwrap();
    match mode.as_str() {
        "partial-abort" => {
            journal.reserve_signing_message(&A, freeze(context), &QUALIFIED, &row, LIMIT).unwrap();
            let size = journal.file.metadata().unwrap().len();
            let limit = libc::rlimit { rlim_cur: size + 1, rlim_max: size + 1 };
            // SAFETY: signal disposition and file limits apply only to this disposable child.
            unsafe {
                assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
                assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
            }
            for error in [
                journal.observe_branch(&B).unwrap_err(),
                journal.sign_release(&A, freeze(context), &QUALIFIED, &row, LIMIT, &KEYS[slot], [53; 32]).err().unwrap(),
            ] {
                assert_eq!(custody_cause(&error).action(), Tb1CustodyAction::KeepHalted);
                assert!(
                    matches!(custody_cause(&error), Tb1CustodyError::HaltPersistenceFailed(source) if source.raw_os_error() == Some(libc::EFBIG))
                );
            }
            assert_eq!(journal.file.metadata().unwrap().len(), size + 1);
        }
        "kill-before-signature" => {
            journal.reserve_signing_message(&A, freeze(context), &qualified(), &row, LIMIT).unwrap();
            // SAFETY: SIGKILL terminates only this disposable test subprocess.
            unsafe { libc::raise(libc::SIGKILL) };
            unreachable!();
        }
        "competing-freeze" => {
            let refusal = journal.sign_release(&A, freeze(context), &qualified(), &row, LIMIT, &KEYS[slot], [53; 32]);
            assert!(matches!(refusal, Err(reason) if reason.to_string().contains("different exposure")));
        }
        "sign-original" => {
            let sig = journal.sign_release(&A, freeze(context), &qualified(), &row, LIMIT, &KEYS[slot], [53; 32]).unwrap();
            let mut file = OpenOptions::new().write(true).create_new(true).open(dir.join(format!("holder-{slot}.sig"))).unwrap();
            file.write_all(sig.as_slice()).unwrap();
        }
        _ => panic!("unknown custody test mode"),
    }
}

fn child(dir: &Path, slot: usize, mode: &str) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["tb1_exposure::tests::custody_process", "--exact", "--nocapture"])
        .env(CHILD_DIR, dir)
        .env("MISAKA_TB1_TEST_SLOT", slot.to_string())
        .env("MISAKA_TB1_TEST_MODE", mode)
        .output()
        .unwrap();
    if mode == "kill-before-signature" {
        assert_eq!(output.status.signal(), Some(libc::SIGKILL));
    } else {
        assert!(output.status.success(), "{mode}: {}", String::from_utf8_lossy(&output.stderr));
    }
}

#[test]
fn three_holders_killed_before_signing_recover_only_the_original_release() {
    let root = tempdir().unwrap();
    let dir = root.path();
    for (slot, key) in PUBLIC.iter().take(3).enumerate() {
        Tb1ExposureJournal::provision(dir, ROUND, key, slot as u32).unwrap();
        child(dir, slot, "kill-before-signature");
        assert!(!dir.join(format!("holder-{slot}.sig")).exists());
        assert_eq!(Tb1ExposureJournal::provision(dir, ROUND, key, slot as u32).unwrap_err().kind(), ErrorKind::AlreadyExists);
        child(dir, slot, "competing-freeze");
        child(dir, slot, "sign-original");
    }
    let shares: Vec<_> = (0..3).map(shares).collect();
    let signatures: Vec<_> = (0..3).map(|s| fs::read(dir.join(format!("holder-{s}.sig"))).unwrap()).collect();
    let signed: BTreeMap<_, _> = (0..3)
        .map(|slot| {
            (
                slot,
                Tb1SignedRelease {
                    row: Tb1HolderRelease { context: original(), holder_slot: slot, shares: &shares[slot] },
                    accepted_position: 18,
                    signature: &signatures[slot],
                },
            )
        })
        .collect();
    let qualified = qualified();
    let cut = Tb1ReleaseCut {
        context: original(),
        closed_at: 14,
        stable_at: 16,
        release_from: 17,
        certificate_at: 20,
        deadline_exclusive: 22,
    };
    let set = Tb1ReleaseSet::new(&cut, &qualified, &signed, 3, LIMIT).unwrap();
    let cert = set.assemble(100).unwrap();
    assert_eq!(set.verify(&cert).unwrap(), Q.map(|d| (d, field(10 + d as u8))));
    let seed = set.verify_seed(&cert).unwrap();
    eprintln!("qualification {}", faster_hex::hex_string(&qualified.root()));
    // The ML-DSA-87 roster changes the qualification root relative to the archived ML-DSA-65 fixture.
    // Pin both inputs and output. SHAKE256 uses the original round, freeze [31; 64] and slots 0..2 with constants 10..12.
    assert_eq!(
        faster_hex::hex_string(&qualified.root()),
        "fc32fb0ab640963204a4b0ed3cc2d0851d8950819a1ec0c1abb2f93fb9dec9e97253ffa8e1606b9aa589a09aa02c8a5e83f68b8c581a8ef8864cb6b663ae09a9"
    );
    assert_eq!(faster_hex::hex_string(seed.as_bytes()), "f845ce5056e7483330468a70f229eeb95ab21f70fd1d5b31547c498fc76a9a47");
    eprintln!("recovered 3/3 original holder signatures, seed {}", faster_hex::hex_string(seed.as_bytes()));
}

#[test]
fn incomplete_substitution_contention_and_cold_import_cannot_reset_custody() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let key = &PUBLIC[0];
    let qualified = qualified();
    let shares = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &shares };
    assert!(Tb1ExposureJournal::resume(dir, ROUND, key, 0).is_err());
    Tb1ExposureJournal::provision(dir, ROUND, key, 0).unwrap();
    assert!(Tb1ExposureJournal::resume(dir, ROUND, key, 1).is_err());
    let mut journal = Tb1ExposureJournal::resume(dir, ROUND, key, 0).unwrap();
    assert!(matches!(Tb1ExposureJournal::resume(dir, ROUND, key, 0), Err(e) if e.kind() == ErrorKind::WouldBlock));
    assert!(
        journal
            .reserve_signing_message(&A, freeze(original()), &qualified, &Tb1HolderRelease { shares: &shares[..2], ..row }, LIMIT)
            .is_err()
    );
    assert!(journal.reserve_signing_message(&A, freeze(original()), &qualified, &row, 4).is_err());
    let expected = journal.reserve_signing_message(&A, freeze(original()), &qualified, &row, LIMIT).unwrap();
    drop(journal);
    let file = location(dir, &binding(ROUND, key).unwrap());
    let bytes = fs::read(&file).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir, ROUND, key, 0).unwrap();
    assert_eq!(expected, journal.reserve_signing_message(&A, freeze(original()), &qualified, &row, LIMIT).unwrap());
    let extended = Tb1HolderFreeze { deadline_exclusive_daa: 26, ..freeze(original()) };
    assert!(
        journal.reserve_signing_message(&A, extended, &qualified, &row, LIMIT).unwrap_err().to_string().contains("different exposure")
    );
    let mut changed = shares.clone();
    changed[0].1 = field(73);
    assert!(
        journal
            .reserve_signing_message(&A, freeze(original()), &qualified, &Tb1HolderRelease { shares: &changed, ..row }, LIMIT)
            .is_err()
    );
    drop(journal);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let mut corrupted = bytes.clone();
    corrupted[HEADER] ^= 1;
    for bad in [&bytes[..HEADER - 1], &bytes[..HEADER + 1], &bytes[..bytes.len() - 1], &corrupted[..]] {
        fs::write(&file, bad).unwrap();
        assert!(Tb1ExposureJournal::resume(dir, ROUND, key, 0).is_err());
        assert_eq!(fs::read(&file).unwrap(), bad);
    }
}

#[test]
fn replaced_or_unlinked_journal_withholds_release() {
    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let path = location(dir.path(), &binding(ROUND, key).unwrap());
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    let shares = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &shares };
    let sign =
        |journal: &mut Tb1ExposureJournal| journal.sign_release(&A, freeze(original()), &QUALIFIED, &row, LIMIT, &KEYS[0], [5; 32]);
    sign(&mut journal).unwrap();
    let saved = dir.path().join("saved");
    fs::rename(&path, &saved).unwrap();
    assert!(matches!(sign(&mut journal), Err(e) if e.kind() == ErrorKind::NotFound));
    fs::copy(&saved, &path).unwrap();
    assert!(matches!(sign(&mut journal), Err(e) if e.kind() == ErrorKind::InvalidData));
    fs::rename(&saved, &path).unwrap();
    sign(&mut journal).unwrap();
}

#[test]
fn holder_signature_is_withheld_if_finality_changes_after_reservation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct ChangesAfterReservation(AtomicUsize);
    impl ConsensusApi for ChangesAfterReservation {
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }

        fn get_native_settlement_snapshot(&self) -> ConsensusResult<Option<NativeSettlementSnapshotV1>> {
            // The reservation checks two coherent settlement snapshots before and after its fsync.
            let view = if self.0.fetch_add(1, Ordering::Relaxed) < 4 { &A } else { &B };
            view.get_native_settlement_snapshot()
        }
        fn get_sink(&self) -> Hash64 {
            if self.0.load(Ordering::Relaxed) <= 4 { A.get_sink() } else { B.get_sink() }
        }
        fn get_header(&self, hash: Hash64) -> ConsensusResult<std::sync::Arc<kaspa_consensus_core::header::Header>> {
            A.get_header(hash)
        }
        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            A.is_chain_ancestor_of(low, high)
        }
    }
    let dir = tempdir().unwrap();
    let q = qualified();
    let values = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &values };
    let fresh = || Tb1ExposureJournal::resume(dir.path(), ROUND, &PUBLIC[0], 0);
    Tb1ExposureJournal::provision(dir.path(), ROUND, &PUBLIC[0], 0).unwrap();
    let mut journal = fresh().unwrap();
    assert!(journal.sign_release(&A, freeze(original()), &q, &row, LIMIT, &KEYS[1], [1; 32]).is_err());
    assert!(journal.read_record().unwrap().is_none());
    let native = ChangesAfterReservation(AtomicUsize::new(0));
    let refusal = journal.sign_release(&native, freeze(original()), &q, &row, LIMIT, &KEYS[0], [1; 32]);
    assert!(matches!(refusal, Err(reason) if reason.to_string().contains("halted")));
    drop(journal);
    assert!(matches!(fresh(), Err(e) if e.to_string().contains("halted")));
}

#[test]
fn observed_finality_loss_halts_across_branch_return_and_restart() {
    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let q = qualified();
    let shares = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &shares };
    let pending = Branch { tip: 3, finalized: Some(1) };
    let unavailable = Branch { tip: 3, finalized: None };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    assert!(journal.reserve_signing_message(&pending, freeze(original()), &q, &row, LIMIT).is_err());
    assert!(journal.reserve_signing_message(&B, freeze(original()), &q, &row, LIMIT).is_err());
    for (window, action, kind) in [
        (Tb1HolderFreeze { release_from_daa: 20, ..freeze(original()) }, Tb1CustodyAction::WaitForWindow, ErrorKind::WouldBlock),
        (Tb1HolderFreeze { deadline_exclusive_daa: 19, ..freeze(original()) }, Tb1CustodyAction::EndRound, ErrorKind::TimedOut),
    ] {
        let error = journal.reserve_signing_message(&A, window, &q, &row, LIMIT).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert_eq!(custody_cause(&error).action(), action);
    }
    assert!(journal.read_record().unwrap().is_none());
    journal.reserve_signing_message(&A, freeze(original()), &q, &row, LIMIT).unwrap();
    assert!(journal.observe_branch(&unavailable).is_err());
    journal.observe_branch(&A).unwrap();
    assert!(
        journal
            .reserve_signing_message(&A, Tb1HolderFreeze { accepting_block: block(1), ..freeze(original()) }, &q, &row, LIMIT)
            .is_err()
    );
    // B has no selected-close reader. Detect the previously exposed anchor
    // before trying to resolve a new request against that branch.
    let err = journal
        .sign_selected_release_packet(
            &B,
            block(1),
            kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose::Exec,
            &shares,
            &KEYS[0],
            [19; 32],
        )
        .unwrap_err();
    assert!(matches!(custody_cause(&err), Tb1CustodyError::Halted));
    assert!(journal.reserve_signing_message(&A, freeze(original()), &q, &row, LIMIT).unwrap_err().to_string().contains("halted"));
    drop(journal);
    assert!(matches!(Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0), Err(e) if e.to_string().contains("halted")));
}

#[test]
fn generation_change_during_read_neither_reserves_nor_halts() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Return one old snapshot, then its replacement at the final consistency check.
    struct MovingView<'a> {
        first: &'a Branch,
        next: &'a Branch,
        calls: AtomicUsize,
    }
    impl ConsensusApi for MovingView<'_> {
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }

        fn get_native_settlement_snapshot(&self) -> ConsensusResult<Option<NativeSettlementSnapshotV1>> {
            let view = if self.calls.fetch_add(1, Ordering::Relaxed) == 0 { self.first } else { self.next };
            view.get_native_settlement_snapshot()
        }
        fn get_sink(&self) -> Hash64 {
            self.first.get_sink()
        }
        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            self.first.is_chain_ancestor_of(low, high)
        }
        fn get_header(&self, hash: Hash64) -> ConsensusResult<std::sync::Arc<kaspa_consensus_core::header::Header>> {
            self.first.get_header(hash)
        }
    }

    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let q = qualified();
    let values = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &values };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    let moved = MovingView { first: &A, next: &B, calls: AtomicUsize::new(0) };
    assert_eq!(
        journal.reserve_signing_message(&moved, freeze(original()), &q, &row, LIMIT).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert!(journal.read_record().unwrap().is_none());
    journal.reserve_signing_message(&A, freeze(original()), &q, &row, LIMIT).unwrap();
    let saved = journal.read_record().unwrap().unwrap();
    let moved = MovingView { first: &B, next: &A, calls: AtomicUsize::new(0) };
    assert_eq!(journal.observe_branch(&moved).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(journal.read_record().unwrap(), Some(saved));
    journal.observe_branch(&A).unwrap();
}

#[test]
fn pruning_import_withholds_release_and_preserves_reserved_round() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ImportView {
        branch: Branch,
        stable: bool,
        change_after_snapshots: usize,
        snapshots: AtomicUsize,
    }
    impl ConsensusApi for ImportView {
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            let epoch = u64::from(self.snapshots.load(Ordering::Relaxed) >= self.change_after_snapshots);
            Ok((PruningImportSessionStateV1 { epoch, ..Default::default() }, self.stable))
        }
        fn get_native_settlement_snapshot(&self) -> ConsensusResult<Option<NativeSettlementSnapshotV1>> {
            self.snapshots.fetch_add(1, Ordering::Relaxed);
            self.branch.get_native_settlement_snapshot()
        }
        fn get_sink(&self) -> Hash64 {
            self.branch.get_sink()
        }
        fn get_header(&self, hash: Hash64) -> ConsensusResult<std::sync::Arc<kaspa_consensus_core::header::Header>> {
            self.branch.get_header(hash)
        }
        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            self.branch.is_chain_ancestor_of(low, high)
        }
    }

    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let q = qualified();
    let values = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &values };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let resume = || Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    let sign = |journal: &mut Tb1ExposureJournal, native: &dyn ConsensusApi| {
        journal.sign_release(native, freeze(original()), &q, &row, LIMIT, &KEYS[0], [19; 32])
    };
    let mut journal = resume();
    let importing = ImportView { branch: B, stable: false, change_after_snapshots: usize::MAX, snapshots: 0.into() };
    assert!(matches!(sign(&mut journal, &importing), Err(e) if e.kind() == ErrorKind::WouldBlock));
    assert!(journal.read_record().unwrap().is_none());

    // Two snapshot reads before reservation and two after fsync. The next
    // native observation occurs after signing, with an unchanged finalized head.
    let replaced = ImportView { branch: A, stable: true, change_after_snapshots: 5, snapshots: 0.into() };
    assert!(matches!(sign(&mut journal, &replaced), Err(e) if e.kind() == ErrorKind::WouldBlock));
    assert!(journal.read_record().unwrap().is_some());
    assert_eq!(journal.observe_branch(&importing).unwrap_err().kind(), ErrorKind::WouldBlock);
    let transitioning = ImportView { branch: B, stable: true, change_after_snapshots: 1, snapshots: 0.into() };
    assert_eq!(journal.observe_branch(&transitioning).unwrap_err().kind(), ErrorKind::WouldBlock);
    drop(journal);
    assert!(sign(&mut resume(), &replaced).is_ok());
}

fn custody_cause(error: &io::Error) -> &Tb1CustodyError {
    error.get_ref().unwrap().downcast_ref::<Tb1CustodyError>().unwrap()
}

#[test]
fn custody_errors_keep_their_action_and_transport_kind() {
    use ErrorKind::*;
    use Tb1CustodyAction::*;
    use Tb1CustodyError as E;
    for (error, action, kind) in [
        (E::BeforeWindow, WaitForWindow, WouldBlock),
        (E::ImportInProgress, ReadNewView, WouldBlock),
        (
            E::ImportRead(PruningImportError::PruningPointImportContextUnavailable(block(3), "unavailable".into())),
            RestoreNativeData,
            Other,
        ),
        (E::NotFinalized, WaitForFinality, WouldBlock),
        (E::JournalInUse, WaitForLease, WouldBlock),
        (E::ViewChanged { tip: block(3) }, ReadNewView, WouldBlock),
        (E::NativeUnavailable("missing"), RestoreNativeData, WouldBlock),
        (E::NativeRead(ConsensusError::HeaderNotFound(block(3))), RestoreNativeData, Other),
        (E::DeadlineElapsed, EndRound, TimedOut),
        (E::Halted, KeepHalted, InvalidData),
        (E::HaltPersistenceFailed(Arc::new(Error::from(PermissionDenied))), KeepHalted, InvalidData),
        (E::Corrupt("header"), InspectStorage, InvalidData),
        (E::ChecksumMismatch, InspectStorage, InvalidData),
        (E::DifferentBranch, RejectInput, InvalidData),
        (E::EnrollmentMismatch, RejectInput, InvalidData),
        (E::InvalidRound, RejectInput, InvalidData),
        (E::Conflict, RejectInput, InvalidData),
        (E::InvalidRelease(Tb1PolynomialError::ReleaseTiming), RejectInput, InvalidData),
        (E::ReleaseEnrollmentMismatch, RejectInput, InvalidData),
    ] {
        assert_eq!(error.action(), action);
        let converted = io::Error::from(error);
        assert_eq!(converted.kind(), kind);
        assert_eq!(converted.get_ref().unwrap().downcast_ref::<E>().unwrap().action(), action);
    }
    let raw = E::Io(Error::from_raw_os_error(libc::ENOSPC));
    assert_eq!(raw.action(), InspectStorage);
    assert_eq!(io::Error::from(raw).raw_os_error(), Some(libc::ENOSPC));
}

#[test]
fn interrupted_abort_write_stays_halted_and_refuses_cold_resume() {
    let dir = tempdir().unwrap();
    Tb1ExposureJournal::provision(dir.path(), ROUND, &PUBLIC[0], 0).unwrap();
    child(dir.path(), 0, "partial-abort");
    child(dir.path(), 0, "expect-torn-marker");
}

#[test]
fn failed_abort_append_halts_on_branch_return_even_with_no_marker() {
    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &shares(0) };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    journal.reserve_signing_message(&A, freeze(original()), &QUALIFIED, &row, LIMIT).unwrap();
    let path = location(dir.path(), &journal.id);
    // Keep the original leased descriptor alive while forcing write_all to fail.
    let lease = std::mem::replace(&mut journal.file, File::open(path).unwrap());
    let pending = Branch { tip: 3, finalized: Some(1) };
    for error in [
        journal.observe_branch(&pending).unwrap_err(),
        journal.observe_branch(&A).unwrap_err(),
        journal.sign_release(&A, freeze(original()), &QUALIFIED, &row, LIMIT, &KEYS[0], [9; 32]).err().expect("signing halted"),
    ] {
        let error = custody_cause(&error);
        assert_eq!(error.action(), Tb1CustodyAction::KeepHalted);
        assert!(matches!(error, Tb1CustodyError::HaltPersistenceFailed(source) if source.raw_os_error() == Some(libc::EBADF)));
    }
    assert_eq!(lease.metadata().unwrap().len(), (HEADER + RECORD) as u64);
    drop(journal);
    drop(lease);
    // Explicit guarantee boundary: a new process sees only the old reservation.
    child(dir.path(), 0, "sign-original");
}

#[test]
fn sync_failure_keeps_halt_for_new_and_preexisting_markers() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &shares(0) };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
    journal.reserve_signing_message(&A, freeze(original()), &QUALIFIED, &row, LIMIT).unwrap();
    let (socket, _peer) = UnixStream::pair().unwrap();
    journal.directory = File::from(OwnedFd::from(socket));
    let expected = journal.directory.sync_all().unwrap_err().raw_os_error().unwrap();
    let check = |error: Tb1CustodyError| {
        assert_eq!(error.action(), Tb1CustodyAction::KeepHalted);
        assert!(matches!(error, Tb1CustodyError::HaltPersistenceFailed(source) if source.raw_os_error() == Some(expected)));
    };
    check(journal.observe_branch(&B).unwrap_err().downcast::<Tb1CustodyError>().unwrap());
    check(
        journal
            .sign_release(&A, freeze(original()), &QUALIFIED, &row, LIMIT, &KEYS[0], [9; 32])
            .err()
            .expect("signing halted")
            .downcast::<Tb1CustodyError>()
            .unwrap(),
    );
    assert_eq!(journal.file.metadata().unwrap().len(), (HEADER + RECORD + 64) as u64);
    // Reconstruct the state just before resume calls read_record, retaining the failing descriptor.
    let mut reopening = Tb1ExposureJournal { halt: None, ..journal };
    check(reopening.read_record().unwrap_err());
    check(reopening.observe_branch(&A).unwrap_err().downcast::<Tb1CustodyError>().unwrap());
    let path = location(dir.path(), &reopening.id);
    drop(reopening);
    child(dir.path(), 0, "expect-halted");
    // Model a crash that leaves only a prefix of the marker.
    OpenOptions::new().write(true).open(path).unwrap().set_len((HEADER + RECORD + 1) as u64).unwrap();
    assert!(
        matches!(Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0), Err(ref error) if matches!(custody_cause(error), Tb1CustodyError::Corrupt(_)))
    );
}

#[test]
fn publisher_authenticates_transport_bytes_before_building_the_native_batch() {
    use kaspa_consensus_core::palw_tb1::release_batch_carrier::{decode_release_batch, encode_release_batch};
    let home = tempdir().unwrap();
    let freeze = freeze(original());
    let packets: Vec<_> = (0..3)
        .map(|slot| {
            let key = &KEYS[slot];
            Tb1ExposureJournal::provision(home.path(), ROUND, &key.verification_key, slot as u32).unwrap();
            let mut journal = Tb1ExposureJournal::resume(home.path(), ROUND, &key.verification_key, slot as u32).unwrap();
            journal.sign_release_packet(&A, freeze, &QUALIFIED, &shares(slot), LIMIT, key, [17; 32]).unwrap()
        })
        .collect();
    let records: Vec<_> =
        packets.iter().map(|packet| freeze.authenticate_release_packet(packet, &QUALIFIED, LIMIT).unwrap()).collect();
    let rows: Vec<_> = records.iter().map(|record| record.view()).collect();
    let limits = publication::PublicationLimits { records: 3, message_bytes: LIMIT, matrix_cells: 100 };
    let prepared = freeze.prepare_holder_batch(&packets, &QUALIFIED, limits).unwrap();
    assert_eq!(prepared.commitment, publication::batch_commitment(&rows, limits).unwrap());
    let batch = prepared.payload;
    assert_eq!(batch, encode_release_batch(&rows, 3, LIMIT).unwrap());
    assert!(freeze.prepare_holder_batch(&packets, &QUALIFIED, publication::PublicationLimits { records: 2, ..limits }).is_err());
    let decoded = decode_release_batch(&batch, 3, LIMIT).unwrap();
    for (slot, record) in decoded.iter().enumerate() {
        let signed = record.view();
        assert_eq!(signed.row.holder_slot, slot);
        assert_eq!(signed.row.shares, shares(slot));
        assert_eq!(encode_release_batch(&[signed], 1, LIMIT).unwrap(), packets[slot]);
    }
    assert!(freeze.authenticate_release_packet(&batch, &QUALIFIED, LIMIT).is_err());
    let other = Tb1HolderFreeze { freeze_id: [0; 64], ..freeze };
    assert!(other.authenticate_release_packet(&packets[0], &QUALIFIED, LIMIT).is_err());
    let mut changed = packets[0].clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(freeze.authenticate_release_packet(&changed, &QUALIFIED, LIMIT).is_err());
    assert!(freeze.prepare_holder_batch(&[packets[0].clone(), changed], &QUALIFIED, limits).is_err());
    assert!(freeze.authenticate_release_packet(&packets[0], &QUALIFIED, 4).is_err());
}

#[test]
fn original_tb1_release_survives_restart_and_lost_signature_stops_local_signing() {
    let dir = tempdir().unwrap();
    let key = &PUBLIC[0];
    let q = qualified();
    let values = shares(0);
    let row = Tb1HolderRelease { context: original(), holder_slot: 0, shares: &values };
    Tb1ExposureJournal::provision(dir.path(), ROUND, key, 0).unwrap();
    let sign = |n| {
        let mut holder = Tb1ExposureJournal::resume(dir.path(), ROUND, key, 0).unwrap();
        holder.sign_release(&A, freeze(original()), &q, &row, LIMIT, &KEYS[0], [n; 32])
    };
    let first = sign(1).unwrap();
    assert_eq!(first.as_slice(), sign(2).unwrap().as_slice());
    let id = binding(ROUND, key).unwrap();
    let file = dir.path().join(format!("tb1-release-{}.signature", faster_hex::hex_string(&id)));
    fs::remove_file(&file).unwrap();
    assert!(sign(3).is_err());
    assert!(!file.exists());
    assert!(location(dir.path(), &id).exists());
}
