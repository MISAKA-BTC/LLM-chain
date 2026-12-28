use super::*;
use kaspa_consensus_core::{
    config::params::palw_t12_shipped_params,
    palw_fast_final600::offer::{OriginalFeeV1, StaticJobV1},
    palw_minimal_review_v1::MinimalReviewJobTermsV1,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(h(n), 1)
}
fn clock() -> Snapshot {
    Snapshot { parent: h(6), root: h(7), epoch: 10, generation: 20, blue: 30, daa: 40, schedule: h(9) }
}

// Syntactic frozen rows only. Native admission uses the core fixtures.
fn bundle(root: &Path, n: u64) -> io::Result<Bundle> {
    let mut zero = io::Cursor::new(vec![0u8; 65536]);
    let mut original_fee = OriginalFeeV1::deserialize_reader(&mut zero)?;
    original_fee.input = point(100 + n);
    let mut review = MinimalReviewJobTermsV1::deserialize_reader(&mut zero)?;
    review.fee_input = point(200 + n);
    let offer = JobOfferV1 {
        version: 2,
        network: h(13),
        profile: h(14),
        lease: h(15),
        cycle_sequence: n,
        source_anchor: h(16),
        original_fee,
        job: StaticJobV1::deserialize_reader(&mut zero)?,
        review: Some(review),
    };
    let cost = Reservation {
        action: h(300 + n),
        binding: digest(&[]),
        sources: vec![point(400 + n)],
        source_class: SourceClass::SpendableNative,
        fee_sompi: 10,
        input_sompi: 100,
        signed_bytes: 1000,
        selected_tip: h(6),
        import_epoch: 10,
        admitted_daa: 39,
    };
    Ok(Bundle {
        format: *b"JOBHOLD1",
        genesis: palw_t12_shipped_params().genesis.hash,
        worker: h(19),
        custody: custody(root)?,
        trial: Trial { template: h(17), ordinal: n, offer },
        initial: Some(clock()),
        carrier: Some((h(18), cost, [1, 2, 3])),
        income: None,
    })
}

#[test]
fn same_parent_reimport_and_clock_change_invalidate_final_check() -> io::Result<()> {
    let s = clock();
    s.require_same_view(&s)?;
    for changed in [
        Snapshot { parent: h(90), ..clock() },
        Snapshot { root: h(90), ..clock() },
        Snapshot { epoch: 12, ..clock() },
        Snapshot { generation: 21, ..clock() },
        Snapshot { blue: 31, ..clock() },
        Snapshot { daa: 41, ..clock() },
        Snapshot { schedule: h(90), ..clock() },
    ] {
        assert_eq!(s.require_same_view(&changed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    Ok(())
}

#[test]
fn drop_before_commit_restores_all_inputs_and_only_committed_jobs_resume() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let a = bundle(root, 1)?;
    let mut b = bundle(root, 2)?;
    b.trial.offer.original_fee.input = a.trial.offer.original_fee.input;
    let c = bundle(root, 3)?;
    let genesis = a.genesis;
    let reserve = |book: &mut Ledger, item: &Bundle| book.reserve(item.trial.offer.id(), &borsh::to_vec(item)?, &item.inputs()?);
    reserve(&mut ledger(root, genesis)?, &b)?;
    assert!(prepared(root, genesis, a.worker, a.trial.template)?.is_empty());
    let mut book = ledger(root, genesis)?;
    reserve(&mut book, &a)?;
    book.commit(a.trial.offer.id())?;
    assert!(reserve(&mut book, &b).is_err());
    reserve(&mut book, &c)?;
    book.commit(c.trial.offer.id())?;
    drop(book);
    let trials = prepared(root, genesis, a.worker, a.trial.template)?;
    assert_eq!(trials.len(), 2);
    assert!(trials.iter().all(|(t, d)| *d == 40 && [1, 3].contains(&t.ordinal)));
    assert!(prepared(root, genesis, h(99), a.trial.template).is_err());
    let recovered = trials.into_iter().map(|(t, _)| (t.ordinal, t)).collect();
    restore(root, genesis, a.worker, &recovered)?;
    restore(root, genesis, a.worker, &recovered)?;
    assert_eq!(costs(root, genesis, h(18))?.len(), 2);
    let id = a.trial.offer.id();
    let input = a.trial.offer.original_fee.input;
    bind(root, genesis, id, input, h(41))?;
    bind(root, genesis, id, input, h(41))?;
    assert!(bind(root, genesis, id, input, h(42)).is_err());
    let params = palw_t12_shipped_params();
    let (policy, mut cost, mass) = a.carrier.unwrap();
    cost.binding = h(80);
    check_carrier(root, &params, id, policy, &cost, mass)?;
    assert!(check_carrier(root, &params, id, policy, &cost, [1, 2, 4]).is_err());
    cost.fee_sompi += 1;
    assert!(check_carrier(root, &params, id, policy, &cost, mass).is_err());
    Ok(())
}

#[test]
fn legacy_original_is_protected_without_inventing_a_new_signing_turn() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let a = bundle(root, 1)?;
    let trials = BTreeMap::from([(1, a.trial.clone())]);
    restore(root, a.genesis, a.worker, &trials)?;
    restore(root, a.genesis, a.worker, &trials)?;
    assert!(prepared(root, a.genesis, a.worker, a.trial.template)?.is_empty());
    let mut book = ledger(root, a.genesis)?;
    let (owner, others) = inspect(&book, a.genesis, a.worker, &a.trial)?;
    assert!(owner.unwrap().initial.is_none() && others.is_empty());
    let mut changed = a.trial.clone();
    changed.offer.source_anchor = h(99);
    assert!(inspect(&book, a.genesis, a.worker, &changed).is_err());
    assert!(book.reserve(changed.offer.id(), b"changed", &a.inputs()?).is_err());
    drop(book);
    std::fs::write(root.join(receipt(&a.trial)), b"changed")?;
    assert!(restore(root, a.genesis, a.worker, &trials).is_err());
    Ok(())
}
