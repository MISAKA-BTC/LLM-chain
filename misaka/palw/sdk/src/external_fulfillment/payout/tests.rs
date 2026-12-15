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
