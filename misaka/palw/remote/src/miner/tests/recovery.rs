use super::*;
use crate::track::TrackState;
use std::{fs, path::Path};

fn open(root: &Path, c: &MinerConfig) -> MinerState {
    SubmissionStore::open(root).unwrap().recover(c, |_, _| true).unwrap()
}

fn send(root: &Path, c: &MinerConfig, a: &Fake, b: &Fake, state: &mut MinerState) -> Result<StepOutcome, MinerHalt> {
    step_with_custody_and_retention(
        &[a, b],
        c,
        state,
        &mut Exec { calls: Cell::new(0) },
        &keypair(),
        &|_, _, _| true,
        &|_, _| false,
        None,
        &|mounted| {
            let material = root.join("material");
            fs::create_dir_all(&material).unwrap();
            fs::write(material.join(mounted.attempt_id.to_string()), &mounted.material).unwrap();
            Ok(())
        },
    )
}

fn full_template() -> Block {
    use kaspa_consensus_core::{
        constants::EVM_HEADER_VERSION, evm::EvmExecutionPayload, subnets::SUBNETWORK_ID_COINBASE, tx::Transaction,
    };
    let mut h = header(100, 1);
    let mut payload = vec![0; 18];
    payload.push(34);
    payload.extend_from_slice(&[0x5a; 34]);
    let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, payload);
    h.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(std::iter::once(&tx));
    let evm = EvmExecutionPayload { extra_data: vec![7, 5, 3], ..Default::default() };
    h.version = EVM_HEADER_VERSION;
    h.evm_payload_hash = evm.payload_hash();
    h.finalize();
    Block::new(h, vec![tx]).with_evm_payload(std::sync::Arc::new(evm))
}

fn peers(first: &str) -> (MinerConfig, Fake, Fake) {
    let pk = pk(&keypair());
    let mut c = cfg(pk.clone());
    let template = full_template();
    c.trust.pay_to = crate::template::template_pays_v1(&template);
    assert!(c.trust.pay_to.is_some());
    let mut a = Fake::new(first, &pk);
    let mut b = Fake::new("b", &pk);
    a.supplied_block = Some(template.clone());
    b.supplied_block = Some(template);
    (c, a, b)
}

fn setup() -> (tempfile::TempDir, MinerConfig, Fake, Fake) {
    let (c, a, b) = peers("a");
    (tempfile::tempdir().unwrap(), c, a, b)
}

#[test]
fn a_matching_pay_script_does_not_authorize_a_different_transaction_or_evm_body() {
    for evm in [false, true] {
        let (_, c, mut a, b) = setup();
        let mut bad = full_template();
        if evm {
            std::sync::Arc::make_mut(&mut bad.evm_payload).extra_data.push(0);
        } else {
            let h = std::sync::Arc::make_mut(&mut bad.header);
            h.hash_merkle_root = Hash64::default();
            h.finalize();
        }
        assert_eq!(crate::template::template_pays_v1(&bad), c.trust.pay_to);
        a.supplied_block = Some(bad);
        let mut exec = Exec { calls: Cell::new(0) };
        assert!(matches!(run(&[&a, &b], &c, &mut MinerState::default(), &mut exec, &keypair()), Err(MinerHalt::RewardBody(_))));
        assert_eq!(exec.calls.get(), 0);
        assert!(a.submitted.borrow().is_empty() && b.submitted.borrow().is_empty());
    }
}

#[test]
fn interrupted_or_acknowledged_submissions_restart_as_unconfirmed_and_retry_exact_bytes() {
    for replies in 0..=2 {
        let (dir, mut c, a, b) = setup();
        let root = dir.path();
        let mut state = open(root, &c);
        if replies < 2 {
            *b.reply.borrow_mut() = Some(Reply::Unreachable("timeout".into()));
        }
        if replies == 0 {
            *a.reply.borrow_mut() = Some(Reply::Unreachable("timeout".into()));
        }
        assert_eq!(send(root, &c, &a, &b, &mut state).is_ok(), replies == 2);
        let (&challenge, (id, block, _)) = state.positions.first_key_value().unwrap();
        let (id, hash) = (*id, block.header.hash);
        let wire = |block: &Block| serde_json::to_vec(&kaspa_rpc_core::RpcRawBlock::from(block)).unwrap();
        let original = wire(block);
        drop(state);
        let mut recovered = SubmissionStore::open(root).unwrap().recover(&c, |ch, at| (ch, at) == (challenge, id)).unwrap();
        assert_eq!(recovered.pending_blocks().collect::<Vec<_>>(), [(hash, id, 100)]);
        assert_eq!(recovered.published().count(), 0);
        *a.reply.borrow_mut() = None;
        *b.reply.borrow_mut() = None;
        c.trust.accept_unverified = None;
        assert!(recovered.retry_tracked(&[&a, &b], &c, hash).unwrap().is_err());
        c.trust.accept_unverified = Some(ModeLabelV1::UnverifiedRemote);
        b.ready_reads.set(0);
        assert!(recovered.retry_tracked(&[&a, &b], &c, hash).unwrap().is_err());
        assert_eq!(a.submitted.borrow().as_slice(), &[hash]);
        b.ready_reads.set(20);
        recovered.retry_tracked(&[&a, &b], &c, hash).unwrap().unwrap();
        assert_eq!(a.submitted.borrow().as_slice(), &[hash, hash]);
        assert_eq!(wire(recovered.published().next().unwrap().1), original);
        let StepOutcome::Published(next) = send(root, &c, &a, &b, &mut recovered).unwrap() else { panic!() };
        assert_eq!(next.nonce_bucket, 1);
        assert_ne!(next.attempt_id, id);
    }
}

#[test]
fn writer_lock_and_failed_persistence_prevent_dispatch() {
    let (dir, c, a, b) = setup();
    let root = dir.path();
    let mut state = open(root, &c);
    assert!(SubmissionStore::open(root).is_err());
    let tmp = root.join("submissions-v1/.install.tmp");
    fs::create_dir(&tmp).unwrap();
    assert!(matches!(send(root, &c, &a, &b, &mut state), Err(MinerHalt::RetainMaterial { .. })));
    assert!(a.submitted.borrow().is_empty() && b.submitted.borrow().is_empty());
    drop(state);
    fs::remove_dir(&tmp).unwrap();
    fs::write(tmp, b"partial").unwrap();
    assert!(open(root, &c).positions.is_empty());
}

#[test]
fn explicit_refusal_retires_intent_without_removing_evidence() {
    let (dir, c, a, b) = setup();
    let root = dir.path();
    for peer in [&a, &b] {
        *peer.reply.borrow_mut() = Some(Reply::Refused("invalid".into()));
    }
    assert!(matches!(send(root, &c, &a, &b, &mut open(root, &c)), Err(MinerHalt::Publish(RelayFailure::NoneAccepted(_)))));
    assert!(open(root, &c).positions.is_empty());
    assert_eq!(fs::read_dir(root.join("material")).unwrap().count(), 1);
}

#[test]
fn restart_rejects_foreign_or_damaged_intents_and_missing_captures() {
    let (dir, mut c, a, b) = setup();
    let root = dir.path();
    let StepOutcome::Published(p) = send(root, &c, &a, &b, &mut open(root, &c)).unwrap() else { panic!() };
    let rejected = |c: &MinerConfig| SubmissionStore::open(root).unwrap().recover(c, |_, _| true).is_err();
    assert!(SubmissionStore::open(root).unwrap().recover(&c, |_, _| false).is_err());
    c.quorum.checkpoint.daa_score += 1;
    assert!(rejected(&c));
    c.quorum.checkpoint.daa_score -= 1;
    c.attempt.network_domain = h(33);
    assert!(rejected(&c));
    c.attempt.network_domain = h(20);
    c.attempt.bond.index += 1;
    assert!(rejected(&c));
    c.attempt.bond.index -= 1;
    let pay = c.trust.pay_to.replace(kaspa_consensus_core::tx::ScriptPublicKey::new(0, vec![8; 34].into()));
    assert!(rejected(&c));
    c.trust.pay_to = pay;
    let capture = root.join("material").join(p.attempt_id.to_string());
    fs::write(&capture, b"wrong").unwrap();
    assert!(rejected(&c));
    fs::remove_file(&capture).unwrap();
    assert!(rejected(&c));
    fs::write(&capture, &p.material).unwrap();
    assert!(!rejected(&c));
    let path = root.join("submissions-v1").join(p.block_hash.to_string());
    let wrong = path.with_file_name(h(42).to_string());
    fs::rename(&path, &wrong).unwrap();
    assert!(rejected(&c));
    fs::rename(&wrong, &path).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    bytes[80] ^= 1;
    fs::write(path, bytes).unwrap();
    assert!(rejected(&c));
}

#[test]
fn loss_or_partial_claim_observations_never_retire_a_submission() {
    let (dir, c, a, b) = setup();
    let root = dir.path();
    let StepOutcome::Published(p) = send(root, &c, &a, &b, &mut open(root, &c)).unwrap() else { panic!() };
    let mut state = open(root, &c);
    let mut tracker = BlockTracker::new(p.block_hash, 100, 2, 60, 60);
    let round = |known| vec![BlockObservation { sink: h(11), virtual_daa: 170, known, is_chain_block: known, daa_score: 100 }; 2];
    let claims = vec![TrackState::Final { final_daa: 105 }; 2];
    assert_eq!(tracker.observe(&round(false)), &BlockState::Lost);
    assert!(!state.finish_tracking(&tracker, p.attempt_id, &claims, 2).unwrap());
    tracker.observe(&round(true));
    assert!(!state.finish_tracking(&tracker, h(10), &claims, 2).unwrap());
    assert!(!state.finish_tracking(&tracker, p.attempt_id, &claims[..1], 2).unwrap());
    assert!(!state.finish_tracking(&tracker, p.attempt_id, &[claims[0].clone(), TrackState::Built], 2).unwrap());
    assert!(state.finish_tracking(&tracker, p.attempt_id, &claims, 2).unwrap());
    drop(state);
    assert!(open(root, &c).positions.is_empty());
    assert!(root.join("material").join(p.attempt_id.to_string()).is_file());
}

#[test]
fn process_exit_inside_first_relay_recovers_against_the_flushed_journal() {
    use kaspa_consensus_core::dns_finality::{PalwAttemptSignRecordV1, SignedEpochCheckOutcome};
    use kaspa_pq_validator_core::PalwAttemptJournalStore;
    const ENV: &str = "PALW_TEST_RELAY_EXIT_DIR";
    let journal = |root: &Path| PalwAttemptJournalStore::load_or_empty(root.join("attempt-journal.json"), h(1)).unwrap();
    if let Some(dir) = std::env::var_os(ENV) {
        let root = Path::new(&dir);
        let (c, a, b) = peers("exit-before-ack");
        let mut state = open(root, &c);
        let _ = step_with_custody_and_retention(
            &[&a, &b],
            &c,
            &mut state,
            &mut Exec { calls: Cell::new(0) },
            &keypair(),
            &|_, _, _| true,
            &|_, _| false,
            None,
            &|mounted| {
                let mut log = journal(root);
                log.record_and_flush(PalwAttemptSignRecordV1 {
                    challenge: mounted.attempt.challenge,
                    attempt_id: mounted.attempt_id,
                    signature_fingerprint: h(55),
                })?;
                fs::create_dir(root.join("material")).unwrap();
                fs::write(root.join("material").join(mounted.attempt_id.to_string()), &mounted.material).unwrap();
                Ok(())
            },
        );
        panic!("the relay was never reached");
    }
    let (dir, c, a, b) = setup();
    let root = dir.path();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "miner::tests::recovery::process_exit_inside_first_relay_recovers_against_the_flushed_journal"])
        .env(ENV, root)
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(73), "{child:?}");
    let store = SubmissionStore::open(root).unwrap();
    let log = journal(root);
    assert_eq!(log.record_count(), 1);
    let mut state = store
        .recover(&c, |challenge, attempt_id| {
            matches!(
                log.check(&PalwAttemptSignRecordV1 { challenge, attempt_id, signature_fingerprint: Hash64::default() }),
                SignedEpochCheckOutcome::AllowRebroadcast
            )
        })
        .unwrap();
    let (hash, _, _) = state.pending_blocks().next().unwrap();
    assert!(state.published().next().is_none());
    state.retry_tracked(&[&a, &b], &c, hash).unwrap().unwrap();
    let block = state.published().next().unwrap().1;
    assert_eq!(fs::read(root.join("received")).unwrap(), serde_json::to_vec(&kaspa_rpc_core::RpcRawBlock::from(block)).unwrap());
    assert_eq!(journal(root).record_count(), 1);
}
