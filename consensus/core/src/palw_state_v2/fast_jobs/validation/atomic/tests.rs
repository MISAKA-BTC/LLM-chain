use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 }
}

// Projection-only rows. No signature or model authorization is issued here.
fn job(n: u64) -> AcceptedJobOfferV1 {
    let mut raw = io::Cursor::new(vec![0; 65536]);
    let job = offer::StaticJobV1::deserialize_reader(&mut raw).unwrap();
    let mut fee = offer::OriginalFeeV1::deserialize_reader(&mut raw).unwrap();
    fee.input = TransactionOutpoint::new(h(n), 3);
    let review = crate::palw_minimal_review_v1::MinimalReviewJobTermsV1::deserialize_reader(&mut raw).unwrap();
    let offer = JobOfferV1 {
        version: 2,
        network: h(1),
        profile: h(2),
        lease: h(3),
        source_anchor: h(4),
        cycle_sequence: 9,
        job,
        original_fee: fee,
        review: Some(review),
    };
    AcceptedJobOfferV1 {
        reward_reservation: offer.reward_reservation(),
        fee_payer: fee_payer(&offer.original_fee.payer_key),
        reserved_reward_sompi: offer.job.quote.limits.max_reward,
        fee_source_amount: 1,
        accepted: point(6),
        accepted_clock_ms: 5,
        offer,
        phase: JobPhaseV1::Queued,
        original_fee_paid: None,
        original_fee_released: false,
    }
}

fn empty_delta() -> PalwStateDeltaV2 {
    PalwStateDeltaV2 { point: point(7), entries: vec![] }
}

#[test]
fn fast_job_delta_pairs_live_owner_and_input_in_both_replay_directions() {
    let row = job(11);
    let id = row.id();
    let fee = fee_key(row.offer.original_fee.input);
    let active = key(ACTIVE, id);
    let state = PalwChainStateV2::genesis();
    let inspect = |input: &[u8], owner: Hash64, release: bool, revert: bool| {
        let mut changes = JobChanges::default();
        if release {
            let mut next = row.clone();
            next.phase = JobPhaseV1::Unexecuted { block: h(7), clock_ms: 100 };
            next.original_fee_released = true;
            changes.offer(id, Some(&row), &next)?;
            changes.index(&active, Some(row.offer.lease.as_byte_slice()), None)?;
            changes.index(input, Some(owner.as_byte_slice()), None)?;
        } else {
            changes.offer(id, None, &row)?;
            changes.index(&active, None, Some(row.offer.lease.as_byte_slice()))?;
            changes.index(input, None, Some(owner.as_byte_slice()))?;
        }
        changes.finish(&state, &empty_delta(), revert)
    };
    for release in [true, false] {
        for revert in [true, false] {
            assert!(inspect(&fee, id, release, revert).is_ok());
            assert!(inspect(&fee, h(99), release, revert).is_err());
            let other = fee_key(TransactionOutpoint::new(h(11), 4));
            assert!(inspect(&other, id, release, revert).is_err());
        }
    }
    let mut orphan = JobChanges::default();
    orphan.index(&fee, None, Some(id.as_byte_slice())).unwrap();
    assert!(orphan.finish(&state, &empty_delta(), false).is_err());
}

#[test]
fn fast_job_delta_rejects_omissions_and_conflicting_staged_inputs() {
    let row = job(11);
    let mut other = job(12);
    other.offer.original_fee.input = row.offer.original_fee.input;
    other.offer.source_anchor = h(13);
    let mut changes = JobChanges::default();
    changes.offer(row.id(), None, &row).unwrap();
    assert!(changes.offer(other.id(), None, &other).is_err());
    let mut changes = JobChanges::default();
    changes.offer(row.id(), None, &row).unwrap();
    changes.index(&key(ACTIVE, row.id()), None, Some(row.offer.lease.as_byte_slice())).unwrap();
    assert!(changes.finish(&PalwChainStateV2::genesis(), &empty_delta(), false).is_err());
}

#[test]
fn fast_job_delta_requires_native_handoff_receipt_and_one_owner_per_slot() {
    let bind = |changes: &mut JobChanges, row: AcceptedJobOfferV1| {
        let mut bound = row.clone();
        bound.phase = JobPhaseV1::ExecBound { close: h(7), slot: 0, reservation: h(14) };
        changes.offer(row.id(), Some(&row), &bound)
    };
    let mut changes = JobChanges::default();
    bind(&mut changes, job(11)).unwrap();
    assert!(bind(&mut changes, job(12)).is_err());
    for revert in [true, false] {
        let mut changes = JobChanges::default();
        bind(&mut changes, job(11)).unwrap();
        assert!(changes.finish(&PalwChainStateV2::genesis(), &empty_delta(), revert).is_err());
    }
}

#[test]
fn fast_job_replay_rejects_lock_without_its_admission_before_applying_the_delta() {
    let state = PalwChainStateV2::genesis();
    let mut delta = empty_delta();
    delta.entries.push(PalwDeltaEntryV2::KernelRouteRow {
        table: TABLE,
        key: fee_key(TransactionOutpoint::new(h(8), 1)),
        old: None,
        new: Some(borsh::to_vec(&h(9)).unwrap()),
    });
    assert!(check_delta(&state, &delta, false).is_err());
}
