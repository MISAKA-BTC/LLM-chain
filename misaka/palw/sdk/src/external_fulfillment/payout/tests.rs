use super::*;
use kaspa_consensus_core::network::{NetworkId, NetworkType};

fn fixture() -> (PayoutPolicy, Plan, Prefix) {
    let h = Hash64::from_u64_word;
    let p = PayoutPolicy {
        network: h(1),
        genesis: h(2),
        tx_profile: h(3),
        activation_daa: 10,
        service: h(4),
        asset: h(5),
        destination: h(6),
        escrow: h(7),
        owner: h(8),
        max_amount: 100_000_000,
        max_lock_fee: 10_000_000,
        max_payout_fee: 10_000_000,
        max_pending: 3,
        max_rows: 5,
        max_bytes: 1 << 20,
    };
    let funding = [9, 10, 11].map(|n| Funding { point: Point::new(h(n), 3), accepting_block: h(20 + n) });
    let request = Request {
        network: p.network,
        genesis: p.genesis,
        owner: p.owner,
        asset: p.asset,
        amount: p.max_amount.into(),
        destination: p.destination,
        nonce: 1,
        source: Request::source_id(&funding[0].point),
        policy: p.id(),
    };
    (p, Plan { request, funding }, Prefix { block: h(12), root: h(13) })
}

#[test]
fn payout_inventory_holds_the_sender_lock_and_never_rewrites_a_bad_seal() {
    let (policy, plan, _) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    drop(Journal::open(&dir, policy, plan, 100).unwrap());
    let scan = Journal::reservation_inventory(&dir).unwrap();
    assert_eq!(scan.rows, vec![(plan, [Stage::Absent; 2])]);
    assert!(Journal::open(&dir, policy, plan, 101).is_err());
    drop(scan);
    let records = std::fs::read(dir.join("records")).unwrap();
    let bad_receipt = dir.join(format!("payment-v1-{}", plan.request.id().unwrap()));
    std::fs::write(&bad_receipt, [0;64]).unwrap();
    assert!(Journal::reservation_inventory(&dir).is_err());
    assert!(!dir.join("safety-stop").exists());
    std::fs::remove_file(bad_receipt).unwrap();
    std::fs::write(dir.join("seal"), [0; 64]).unwrap();
    assert!(Journal::reservation_inventory(&dir).is_err());
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), records);
    assert!(!dir.join("safety-stop").exists());
}

#[test]
fn active_payout_rejects_an_older_valid_seal_a_stop_and_a_replaced_directory() {
    let (policy, plan, _) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    let files = ["records", "seal"];
    let old = files.map(|name| std::fs::read(dir.join(name)).unwrap());
    let journal = Journal::open(&dir, policy, plan, 100).unwrap();
    let current = files.map(|name| std::fs::read(dir.join(name)).unwrap());
    let install = |bytes: &[Vec<u8>; 2]| {
        for (name, data) in files.into_iter().zip(bytes) {
            std::fs::write(dir.join(name), data).unwrap();
        }
    };
    journal.check_current().unwrap();
    install(&old);
    assert!(sealed_book(&dir).unwrap().records.is_empty());
    assert!(journal.check_current().is_err());
    assert_eq!(old, files.map(|name| std::fs::read(dir.join(name)).unwrap()));
    install(&current);
    std::os::unix::fs::symlink("missing", dir.join("safety-stop")).unwrap();
    assert!(journal.check_current().is_err());
    std::fs::rename(&dir, root.path().join("original")).unwrap();
    Journal::initialize(&dir, policy).unwrap();
    install(&current);
    assert!(journal.check_current().is_err());
}

#[test]
fn status_reopens_the_original_receipt_without_creating_or_rebinding_any_plan() {
    let (policy, plan, prefix) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    let id = plan.request.id().unwrap();
    assert!(Journal::existing(&dir, policy, id).is_err());
    drop(Journal::open(&dir, policy, plan, 100).unwrap());
    let before = std::fs::read(dir.join("records")).unwrap();
    let journal = Journal::existing(&dir, policy, id).unwrap();
    assert!(!journal.created_here());
    let pending = std::array::from_fn(|_| Response::Pending);
    let status = journal.inspection(&pending).unwrap();
    assert_eq!(status["fourReaderAgreement"], false);
    assert!(status["protectedPaymentReceipt"].is_null() && status["externalProviderReceipt"].is_null());
    assert_eq!(journal.stages().unwrap(),[Stage::Absent;2]);
    assert_eq!(status["externalUseAuthorized"], false);
    assert_eq!(status["destination"], serde_json::json!(policy.destination));
    assert_eq!(status["source"]["index"], plan.funding[0].point.index);
    assert_eq!(status["amountSompi"], plan.request.amount.to_string());
    let mut rows = std::array::from_fn(|_| {
        Response::Observed(Snapshot {
            prefix,
            row: None,
            lock_protected: false,
            payment_protected: false,
            funding: [None, None, None],
            escrow: None,
            recipient: None,
            available: false,
        })
    });
    assert_eq!(journal.inspection(&rows).unwrap()["status"], "lockNotObserved");
    if let Response::Observed(s) = &mut rows[1] {
        s.prefix.root = Hash64::from_u64_word(72);
    }
    assert_eq!(journal.inspection(&rows).unwrap()["status"], "pending");
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), before);
    drop(journal);
    assert!(Journal::existing(&dir, policy, Hash64::from_u64_word(53)).is_err());
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), before);
}

#[test]
fn unexplained_escrow_stops_reuse_on_every_reader_including_restart() {
    let (p, plan, prefix) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, p).unwrap();
    let journal = Journal::open(&dir, p, plan, 100).unwrap();
    let mut rows = std::array::from_fn(|_| Response::Pending);
    rows[2] = Response::Observed(Snapshot {
        prefix,
        row: None,
        lock_protected: false,
        payment_protected: false,
        funding: [None, None, None],
        escrow: Some(UtxoEntry::new(p.max_amount, p.escrow_script(), 12, false)),
        recipient: None,
        available: false,
    });
    assert!(journal.inspection(&rows).is_err());
    drop(journal);
    assert!(Journal::existing(&dir, p, plan.request.id().unwrap()).is_err());
}

#[test]
fn journal_preserves_first_clock_and_excludes_reused_source_nonce_or_fee() {
    let (p, plan, _) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    assert!(Journal::open(&dir, p, plan, 50).is_err());
    Journal::initialize(&dir, p).unwrap();
    let session = Journal::open(&dir, p, plan, 100).unwrap();
    assert!(Journal::open(&dir, p, plan, 101).is_err());
    assert!(session.created_here());
    drop(session);
    assert!(!Journal::open(&dir, p, plan, 100).unwrap().created_here());
    let v = Journal::open(&dir, p, plan, 200).unwrap().report().unwrap();
    assert_eq!(v["firstRequestMs"], 100);
    let mut other = plan;
    other.request.nonce += 1;
    assert!(Journal::open(&dir, p, other, 201).is_err());
    other.funding[0].point.index += 1;
    other.request.source = Request::source_id(&other.funding[0].point);
    assert!(Journal::open(&dir, p, other, 202).is_err());
    for f in &mut other.funding[1..] {
        f.point.index += 1
    }
    other.request.nonce = plan.request.nonce;
    assert!(Journal::open(&dir, p, other, 203).is_err());
    other.request.nonce += 1;
    assert!(Journal::open(&dir, p, other, 204).is_ok());
}

#[test]
fn missing_records_or_paid_history_permanently_stop_without_reinitialization() {
    let (p, plan, prefix) = fixture();
    for missing in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("vault");
        Journal::initialize(&dir, p).unwrap();
        let mut j = Journal::open(&dir, p, plan, 100).unwrap();
        if missing {
            drop(j);
            let bytes = std::fs::read(dir.join("records")).unwrap();
            std::fs::remove_file(dir.join("records")).unwrap();
            assert!(Journal::open(&dir, p, plan, 101).is_err());
            std::fs::write(dir.join("records"), bytes).unwrap();
        } else {
            j.book.records[0].settled = Some((105, prefix));
            j.commit().unwrap();
            drop(j);
            let j = Journal::open(&dir, p, plan, 106).unwrap();
            assert_eq!(j.query(prefix.block).previous, Some(prefix));
            assert!(
                j.reconcile(&Snapshot {
                    prefix,
                    row: None,
                    lock_protected: false,
                    payment_protected: false,
                    funding: [None, None, None],
                    escrow: None,
                    recipient: None,
                    available: true
                })
                .is_err()
            );
        }
        assert!(Journal::open(&dir, p, plan, 110).is_err());
        assert!(Journal::initialize(&dir, p).is_err());
    }
}

#[test]
fn both_unsigned_envelopes_conserve_principal_and_refuse_caps_or_non_escrow_fee() {
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let (p, plan, prefix) = fixture();
    let owner = UtxoEntry::new(p.max_amount, p2pkh_mldsa87_spk(&p.owner.as_bytes()), 1, false);
    let entries = [owner.clone(), owner.clone()];
    let lock = Envelope::prepare(&params, &p, &plan, prefix, None, entries).unwrap();
    let [src, fee, _] = plan.funding.map(|f| f.point);
    let row = LockRow {
        request: plan.request,
        source_tx: src.transaction_id,
        source_index: src.index,
        fee_tx: fee.transaction_id,
        fee_index: fee.index,
        fee: lock.fee,
        paid: None,
        intent_tx: lock.tx.id(),
        block: prefix.block,
        daa: p.activation_daa,
    };
    let escrow = UtxoEntry::new(p.max_amount, p.escrow_script(), row.daa, false);
    let prepare = |fee: UtxoEntry| Envelope::prepare(&params, &p, &plan, prefix, Some(row), [escrow.clone(), fee]);
    assert!(prepare(owner).is_err());
    let mut tiny = escrow.clone();
    tiny.amount = 1;
    assert!(prepare(tiny).is_err());
    let pay = prepare(escrow.clone()).unwrap();
    assert_eq!(pay.tx.payload.len(), 328);
    assert_eq!(pay.tx.outputs[0].script_public_key, p2pkh_mldsa87_spk(&p.destination.as_bytes()));
    for e in [lock, pay] {
        assert!(e.tx.inputs.iter().all(|i| i.signature_script.is_empty()));
        assert_eq!(e.tx.outputs[0].value, p.max_amount);
        assert_eq!(e.tx.outputs[1].value + e.fee, e.entries[1].amount);
    }
}

#[test]
fn restart_before_payout_rpc_preserves_unconfirmed_dispatch_and_never_resubmits() {
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let (mut p, mut plan, prefix) = fixture();
    let key = ValidatorKey::from_seed([19; 32]);
    p.escrow = kaspa_hashes::blake2b_512_address_payload(key.public_key());
    plan.request.policy = p.id();
    let [source, fee, _] = plan.funding.map(|f| f.point);
    let row = LockRow {
        request: plan.request,
        source_tx: source.transaction_id,
        source_index: source.index,
        fee_tx: fee.transaction_id,
        fee_index: fee.index,
        fee: 1,
        paid: None,
        intent_tx: Hash64::from_u64_word(43),
        block: prefix.block,
        daa: p.activation_daa,
    };
    let escrow = UtxoEntry::new(p.max_amount, p.escrow_script(), row.daa, false);
    let intent = Envelope::prepare(&params, &p, &plan, prefix, Some(row), [escrow.clone(), escrow]).unwrap();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, p).unwrap();
    let mut journal = Journal::open(&dir, p, plan, 100).unwrap();
    assert_eq!(journal.report().unwrap()["payoutDispatchUnconfirmed"], false);
    let Action::Submit(tx) = journal.dispatch(intent.clone(), Some(row), &key, 110).unwrap() else {
        panic!("first dispatch must be handed off exactly once")
    };
    // Deliberately drop the action before invoking RPC.
    drop(journal);
    let journal_bytes = std::fs::read(dir.join("records")).unwrap();
    let mut restarted = Journal::open(&dir, p, plan, 120).unwrap();
    for now in [121, 122] {
        assert!(matches!(restarted.dispatch(intent.clone(), Some(row), &key, now).unwrap(), Action::Held));
        let report = restarted.report().unwrap();
        assert_eq!(report["payoutDispatchUnconfirmed"], true);
        assert_eq!(report["payoutDispatchMs"], 110);
        assert_eq!(report["payoutTx"], serde_json::to_value(tx.id()).unwrap());
        assert!(report["recipientAllMs"].is_null());
        assert_eq!(std::fs::read(dir.join("records")).unwrap(), journal_bytes);
    }
}

#[test]
fn four_readers_must_match_and_even_one_safety_fault_survives_restart() {
    let (p, plan, prefix) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, p).unwrap();
    let j = Journal::open(&dir, p, plan, 100).unwrap();
    let mut snapshot = Snapshot {
        prefix,
        row: None,
        lock_protected: false,
        payment_protected: false,
        funding: [None, None, None],
        escrow: None,
        recipient: None,
        available: false,
    };
    let mut observations = std::array::from_fn(|_| Response::Observed(snapshot.clone()));
    assert_eq!(j.agreement(&observations).unwrap(), Some(&snapshot));
    observations[3] = Response::Pending;
    assert!(j.agreement(&observations).unwrap().is_none());
    snapshot.prefix.root = Hash64::from_u64_word(99);
    observations[3] = Response::Observed(snapshot);
    assert!(j.agreement(&observations).unwrap().is_none());
    observations[2] = Response::Pending;
    observations[3] = Response::SafetyStop;
    assert!(j.agreement(&observations).is_err());
    drop(j);
    assert!(Journal::open(&dir, p, plan, 101).is_err());
}

#[test]
fn correct_keys_and_genesis_cannot_replace_adopted_payout_terms() {
    use kaspa_consensus_core::config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS};
    let owner = ValidatorKey::from_seed([42; 32]);
    let escrow = ValidatorKey::from_seed([43; 32]);
    for params in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
        let (mut p, mut plan, _) = fixture();
        p.genesis = params.genesis.hash;
        p.network =
            kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(p.genesis));
        p.owner = kaspa_hashes::blake2b_512_address_payload(owner.public_key());
        p.escrow = kaspa_hashes::blake2b_512_address_payload(escrow.public_key());
        plan.request.genesis = p.genesis;
        plan.request.network = p.network;
        plan.request.owner = p.owner;
        plan.request.policy = p.id();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("journal");
        Journal::initialize(&dir, p).unwrap();
        let mut j = Journal::open(&dir, p, plan, 1).unwrap();
        let before = j.report().unwrap();
        let readings = std::array::from_fn(|_| Response::Pending);
        assert_eq!(j.advance(&params, &readings, [&owner, &escrow], 2).err().unwrap().kind(), InvalidInput);
        assert_eq!(j.report().unwrap(), before);
    }
}

#[test]
fn moved_funding_can_only_rebind_acceptance_before_the_first_intent() {
    let (p, plan, prefix) = fixture();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, p).unwrap();
    drop(Journal::open(&dir, p, plan, 100).unwrap());
    let mut moved = plan;
    moved.funding[0].accepting_block = Hash64::from_u64_word(1000);
    let mut swapped = moved;
    swapped.funding[1].point.index += 1;
    assert!(Journal::open(&dir, p, swapped, 101).is_err());
    let mut j = Journal::open(&dir, p, moved, 102).unwrap();
    assert!(!j.created_here());
    assert_eq!(j.query(prefix.block).funding, moved.funding);
    assert_eq!(j.report().unwrap()["firstRequestMs"], 100);
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(p.max_amount, p2pkh_mldsa87_spk(&p.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &p, &moved, prefix, None, [coin.clone(), coin]).unwrap();
    j.book.records[0].lock = Some(Attempt { intent, signed: None, sent_ms: None });
    j.commit().unwrap();
    drop(j);
    assert!(Journal::open(&dir, p, plan, 103).is_err());
    assert_eq!(Journal::open(&dir, p, moved, 104).unwrap().query(prefix.block).previous, Some(prefix));
}

#[test]
fn interrupted_payout_signing_stays_inspectable_and_never_begins_twice() {
    let (policy, plan, prefix) = fixture();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(policy.max_amount, p2pkh_mldsa87_spk(&policy.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &policy, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    let mut journal = Journal::open(&dir, policy, plan, 100).unwrap();
    let key = ValidatorKey::from_seed([17; 32]);
    assert!(journal.dispatch_guarded(intent.clone(), None, &key, 110, |pay, id| {
        assert!(!pay);
        assert_eq!(id, intent.tx.id());
        Err(io::ErrorKind::Interrupted.into())
    }, |_, _| panic!("no escrow")).is_err());
    drop(journal);
    let mut scan = Journal::reservation_inventory(&dir).unwrap();
    assert_eq!(scan.policy, policy);
    assert_eq!(scan.rows, vec![(plan, [Stage::Intent, Stage::Absent])]);
    scan.rows.clear();
    assert_eq!(scan.attempts().collect::<Vec<_>>(), vec![(plan, AttemptEvidence {
        stages: [Stage::Intent, Stage::Absent], intent_ids: [Some(intent.tx.id()), None],
    })]);
    drop(scan);
    let mut journal = Journal::existing(&dir, policy, plan.request.id().unwrap()).unwrap();
    assert!(matches!(journal.dispatch_guarded(intent, None, &key, 120, |_, _| panic!("repeat signature"),
        |_, _| panic!("no handoff")).unwrap(), Action::Held));
    journal.book.records[0].lock.as_mut().unwrap().intent.fee += 1;
    journal.commit().unwrap();
    drop(journal);
    assert!(Journal::reservation_inventory(&dir).is_err());
    assert!(!dir.join("safety-stop").exists());
}

#[test]
fn payout_stop_during_escrow_confirmation_preserves_only_the_signed_original() {
    let (mut policy, mut plan, prefix) = fixture();
    let owner = ValidatorKey::from_seed([17; 32]);
    policy.owner = kaspa_hashes::blake2b_512_address_payload(owner.public_key());
    plan.request.owner = policy.owner;
    plan.request.policy = policy.id();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(policy.max_amount, p2pkh_mldsa87_spk(&policy.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &policy, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let mut journal = Journal::open(&dir, policy, plan, 100).unwrap();
    let mut original = None;
    let result = journal.dispatch_with_escrow(intent, None, &owner, 110, |id, hash| {
        original = Some((id, hash));
        std::fs::write(dir.join("safety-stop"), b"held")
    });
    assert!(result.is_err());
    let (id, hash) = original.unwrap();
    assert_eq!(journal.stages().unwrap(), [Stage::Signed { id, hash, handed_off: false }, Stage::Absent]);
    drop(journal);
    assert!(sealed_book(&dir).unwrap().records[0].lock.as_ref().unwrap().sent_ms.is_none());
    assert!(Journal::existing(&dir, policy, plan.request.id().unwrap()).is_err());
}

#[test]
fn payout_escrow_failure_retains_signed_lock_for_first_handoff_only() {
    let (mut policy, mut plan, prefix) = fixture();
    let owner = ValidatorKey::from_seed([17; 32]);
    policy.owner = kaspa_hashes::blake2b_512_address_payload(owner.public_key());
    plan.request.owner = policy.owner;
    plan.request.policy = policy.id();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, policy).unwrap();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(policy.max_amount, p2pkh_mldsa87_spk(&policy.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &policy, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let mut journal = Journal::open(&dir, policy, plan, 100).unwrap();
    let mut original = None;
    assert!(journal.dispatch_with_escrow(intent.clone(), None, &owner, 110, |id, hash| {
        original = Some((id,hash));
        Err(io::ErrorKind::WouldBlock.into())
    }).is_err());
    drop(journal);
    let mut journal = Journal::existing(&dir, policy, plan.request.id().unwrap()).unwrap();
    let (id,hash) = original.unwrap();
    assert_eq!(journal.stages().unwrap(), [Stage::Signed { id, hash, handed_off:false }, Stage::Absent]);
    let action = journal.dispatch_with_escrow(intent.clone(), None, &owner, 120, |tx, signed| {
        assert_eq!((tx,signed), (id,hash));
        Ok(())
    }).unwrap();
    let Action::Submit(tx) = action else { panic!("missing first handoff") };
    assert_eq!(kaspa_consensus_core::hashing::tx::hash(&tx), hash);
    drop(journal);
    let mut journal = Journal::existing(&dir, policy, plan.request.id().unwrap()).unwrap();
    assert!(matches!(journal.dispatch_with_escrow(intent, None, &owner, 130, |_,_| panic!("repeat handoff")).unwrap(), Action::Held));
}

#[test]
fn spent_recipient_requires_protected_acceptance_and_exact_durable_dispatches() {
    use kaspa_consensus_core::market_external_v2::Payment;
    let h = Hash64::from_u64_word;
    let (mut p, mut plan, prefix) = fixture();
    let owner_key = ValidatorKey::from_seed([17; 32]);
    let escrow_key = ValidatorKey::from_seed([19; 32]);
    p.owner = kaspa_hashes::blake2b_512_address_payload(owner_key.public_key());
    p.escrow = kaspa_hashes::blake2b_512_address_payload(escrow_key.public_key());
    p.max_pending = 1;
    plan.request.owner = p.owner;
    plan.request.policy = p.id();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    Journal::initialize(&dir, p).unwrap();
    let mut j = Journal::open(&dir, p, plan, 100).unwrap();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(p.max_amount, p2pkh_mldsa87_spk(&p.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &p, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let [src, fee, pay_fee] = plan.funding.map(|v| v.point);
    let Action::Submit(lock) = j.dispatch(intent.clone(), None, &owner_key, 110).unwrap() else { panic!() };
    let locked = LockRow {
        request: plan.request,
        source_tx: src.transaction_id,
        source_index: src.index,
        fee_tx: fee.transaction_id,
        fee_index: fee.index,
        fee: intent.fee,
        paid: None,
        intent_tx: lock.id(),
        block: h(40),
        daa: p.activation_daa,
    };
    let protection = Prefix { block: h(41), root: h(42) };
    let escrow = UtxoEntry::new(p.max_amount, p.escrow_script(), locked.daa, false);
    let pay = Envelope::prepare(&params, &p, &plan, protection, Some(locked), [escrow.clone(), escrow]).unwrap();
    j.book.records[0].protected = Some((120, locked, protection));
    let Action::Submit(tx) = j.dispatch(pay.clone(), Some(locked), &escrow_key, 130).unwrap() else { panic!() };
    let paid = LockRow {
        paid: Some(Payment {
            tx: tx.id(),
            block: h(43),
            daa: locked.daa + 10,
            fee_tx: pay_fee.transaction_id,
            fee_index: pay_fee.index,
            prefix: protection,
            fee: pay.fee,
        }),
        ..locked
    };
    drop(j);
    let mut j = Journal::open(&dir, p, plan, 140).unwrap();
    let mut snapshot = Snapshot {
        prefix: protection,
        row: Some(paid),
        lock_protected: true,
        payment_protected: false,
        funding: [None, None, None],
        escrow: None,
        recipient: None,
        available: false,
    };
    let before = std::fs::read(dir.join("records")).unwrap();
    let original = paid.paid.unwrap();
    assert!(j.verify_payment(paid).is_ok());
    for changed in [
        Payment { daa: locked.daa, ..original },
        Payment { block: protection.block, ..original },
        Payment { fee: original.fee + 1, ..original },
        Payment { fee_index: original.fee_index + 1, ..original },
    ] {
        assert!(j.verify_payment(LockRow { paid: Some(changed), ..paid }).is_err());
    }
    let views = std::array::from_fn(|_| Response::Observed(snapshot.clone()));
    let review = j.inspection(&views).unwrap();
    assert_eq!(review["status"], "awaitingPayoutProtection");
    assert!(review["protectedPaymentReceipt"].is_null());
    assert!(j.remember_payment(&views,140).unwrap()["protectedPaymentReceipt"].is_null());
    assert!(!j.receipt_path().unwrap().exists());
    assert_eq!(review["payment"]["recipientLive"], false);
    assert_eq!(review["payment"]["signedPrefix"]["block"], serde_json::json!(protection.block));
    let observed = j.agreement(&views).unwrap().unwrap();
    assert!(matches!(j.record_payment(observed, paid, 141).unwrap(), Action::Held));
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), before);
    snapshot.payment_protected = true;
    snapshot.prefix = Prefix { block: h(44), root: h(45) };
    let mut views = std::array::from_fn(|_| Response::Observed(snapshot.clone()));
    views[3] = Response::Pending;
    assert!(j.agreement(&views).unwrap().is_none());
    views[3] = Response::Observed(snapshot.clone());
    let observed = j.agreement(&views).unwrap().unwrap();
    let status = j.inspection(&views).unwrap();
    assert_eq!(status["status"], "payoutProtected");
    let receipt=&status["protectedPaymentReceipt"];
    assert_eq!(receipt["version"],1);
    assert_eq!(receipt["requestId"],serde_json::json!(plan.request.id().unwrap()));
    assert_eq!(receipt["acceptingBlock"],serde_json::json!(original.block));
    assert_eq!(receipt["amountSompi"],plan.request.amount.to_string());
    assert_eq!(receipt["payoutTx"],serde_json::json!(tx.id()));
    assert!(status["externalProviderReceipt"].is_null());
    assert_eq!(status["payment"]["recipientLive"], false);
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), before);
    // A crash after flushing the protected row cannot weaken the next
    // query's ancestry check even if the book still points to the lock.
    j.retain_payment(observed,paid).unwrap();
    assert_eq!(j.receipt_check(h(46)).unwrap().unwrap().previous,Some(snapshot.prefix));
    assert_eq!(j.remember_payment(&views,150).unwrap()["protectedPaymentReceipt"],*receipt);
    drop(j);

    let mut j = Journal::open(&dir, p, plan, 160).unwrap();
    let report = j.report().unwrap();
    assert_eq!(report["payoutProtectedAllMs"], 150);
    assert_eq!(report["rememberedPaymentReceipt"],*receipt);
    assert!(j.receipt_check(h(46)).unwrap().is_none());
    assert!(matches!(j.stages().unwrap(),[Stage::Signed{handed_off:true,..},Stage::Signed{handed_off:true,..}]));
    assert!(j.inspection(&std::array::from_fn(|_|Response::Pending)).unwrap()["protectedPaymentReceipt"].is_null());
    assert_eq!(report["protectedWithoutLiveRecipientObservation"], true);
    assert_eq!(report["payoutDispatchUnconfirmed"], false);
    assert_eq!(report["externalUseAuthorized"], false);
    assert!(report["recipientAllMs"].is_null() && report["elapsedMs"].is_null());
    assert_eq!(j.query(h(46)).previous, Some(snapshot.prefix));
    assert!(matches!(j.record_payment(observed, paid, 161).unwrap(), Action::Settled));
    assert_eq!(j.report().unwrap(), report);
    drop(j);

    let mut next = plan;
    next.request.nonce += 1;
    next.funding.iter_mut().for_each(|v| v.point.index += 1);
    next.request.source = Request::source_id(&next.funding[0].point);
    let mut j = Journal::open(&dir, p, next, 170).unwrap();
    assert_eq!(j.query(h(46)).previous, Some(snapshot.prefix));
    assert!(j.settlement_check(h(46)).is_none());
    j.book.records[1].protected = Some((171, locked, protection));
    assert_eq!(j.query(h(46)).previous, Some(protection));
    assert_eq!(j.settlement_check(h(46)).unwrap().previous, Some(snapshot.prefix));
    drop(j);

    let mut j = Journal::open(&dir, p, plan, 180).unwrap();
    // The same payment ID at another accepting position after protection
    // contradicts the remembered row, even with no live recipient.
    let mut changed=snapshot.clone();
    changed.row=Some(LockRow{paid:Some(Payment{block:h(99),..original}),..paid});
    assert!(j.inspection(&std::array::from_fn(|_|Response::Observed(changed.clone()))).is_err());
    assert!(dir.join("safety-stop").exists());
    j.book.records[0].pay.as_mut().unwrap().signed.as_mut().unwrap().1.pop();
    assert!(j.record_payment(observed, paid, 181).is_err());
    drop(j);
    assert!(Journal::open(&dir, p, next, 182).is_err());
}

#[test]
fn payout_open_preserves_the_book_when_escrow_would_fund_a_second_request() {
    let (policy, plan, prefix) = fixture();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(policy.max_amount, p2pkh_mldsa87_spk(&policy.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &policy, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let output = Point::new(intent.tx.id(), 0);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("journal");
    Journal::initialize(&dir, policy).unwrap();
    let mut journal = Journal::open(&dir, policy, plan, 1).unwrap();
    journal.book.records[0].lock = Some(Attempt { intent, signed:None, sent_ms:None });
    journal.commit().unwrap();
    drop(journal);
    let bytes = std::fs::read(dir.join("records")).unwrap();
    let mut other = plan;
    other.request.nonce += 1;
    other.funding.iter_mut().for_each(|coin| coin.point.index += 1);
    for index in 0..3 {
        let mut conflict = other;
        conflict.funding[index].point = output;
        conflict.request.source = Request::source_id(&conflict.funding[0].point);
        assert!(Journal::open(&dir, policy, conflict, 2).is_err());
        assert_eq!(std::fs::read(dir.join("records")).unwrap(), bytes);
    }
    other.request.source = Request::source_id(&other.funding[0].point);
    let result = Journal::open_guarded(&dir, policy, other, 3, |ids| {
        assert_eq!(ids, &[plan.request.id()?]);
        assert!(Journal::reservation_inventory(&dir).is_err());
        Err(InvalidData.into())
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), bytes);
    assert_eq!(Journal::reservation_inventory(&dir).unwrap().rows, vec![(plan, [Stage::Intent, Stage::Absent])]);
    assert!(Journal::open(&dir, policy, other, 4).is_ok());
}

#[test]
fn payout_does_not_store_an_intent_whose_output_another_plan_already_names() {
    let (policy, plan, prefix) = fixture();
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let coin = UtxoEntry::new(policy.max_amount, p2pkh_mldsa87_spk(&policy.owner.as_bytes()), 1, false);
    let intent = Envelope::prepare(&params, &policy, &plan, prefix, None, [coin.clone(), coin]).unwrap();
    let mut other = plan;
    other.request.nonce += 1;
    other.funding.iter_mut().for_each(|coin| coin.point.index += 1);
    other.request.source = Request::source_id(&other.funding[0].point);
    other.funding[1].point = Point::new(intent.tx.id(), 0);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("journal");
    Journal::initialize(&dir, policy).unwrap();
    drop(Journal::open(&dir, policy, other, 1).unwrap());
    let mut journal = Journal::open(&dir, policy, plan, 2).unwrap();
    let bytes = std::fs::read(dir.join("records")).unwrap();
    let key = ValidatorKey::from_seed([17; 32]);
    assert!(journal.dispatch_guarded(intent.clone(), None, &key, 3, |_, _| panic!("signature"),
        |_, _| panic!("dispatch")).is_err());
    assert_eq!(journal.stages().unwrap(), [Stage::Absent; 2]);
    assert_eq!(std::fs::read(dir.join("records")).unwrap(), bytes);
    // An older release could have persisted this combination before
    // checking the reservations. All readers must now refuse it.
    journal.book.records[1].lock = Some(Attempt { intent, signed:None, sent_ms:None });
    journal.commit().unwrap();
    drop(journal);
    assert!(Journal::reservation_inventory(&dir).is_err());
    assert!(!dir.join("safety-stop").exists());
    assert!(Journal::existing(&dir, policy, other.request.id().unwrap()).is_err());
    assert!(Journal::open(&dir, policy, plan, 4).is_err());
}
