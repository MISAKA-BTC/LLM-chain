//! Real fee preparation, writer, expiration and snapshot audit with a
//! synthetic enclosing Job. No offer signature or model authority is issued.
use super::*;
use crate::{
    palw_fast_final600::{cycle::CycleLeaseV1, offer},
    palw_minimal_review_v1::MinimalReviewJobTermsV1,
    palw_state_v2::{
        PalwStateParamsV2, PalwTransitionExtrasV1,
        fast_cycle::{FastCycleLeaseReceipt, tests::lease_fixture},
        fast_jobs::{JobPhaseV1, OFFER},
        gc2_protocol_profile::{PROFILE_KEY, ProtocolProfileRow},
    },
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
}
fn coin(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(h(1000 + n), 1)
}

fn fixture() -> (PalwStateParamsV2, PalwChainStateV2, FastCycleLeaseReceipt, PalwTransitionExtrasV1) {
    let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
    let (p, mut s, id, e) = lease_fixture(keys, CycleLeaseV1::INDEPENDENT);
    let duty = s.fast_cycle_lease(id).unwrap().unwrap();
    let profile = crate::palw_gc2::profile::fixture_minimal_profile(h(41));
    let raw = borsh::to_vec(&ProtocolProfileRow { version: 1, manifest: *profile.manifest() }).unwrap();
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, PROFILE_KEY.to_vec()), raw);
    (p, s, duty, e)
}

fn job(duty: &FastCycleLeaseReceipt, seq: u64, original: u64, review: u64) -> AcceptedJobOfferV1 {
    let mut bytes = std::io::Cursor::new(vec![0u8; 65536]);
    let mut job = offer::StaticJobV1::deserialize_reader(&mut bytes).unwrap();
    job.nonce[0] = seq as u8;
    let mut t = MinimalReviewJobTermsV1::deserialize_reader(&mut bytes).unwrap();
    let mut fee = offer::OriginalFeeV1::deserialize_reader(&mut bytes).unwrap();
    fee.input = coin(original);
    fee.maximum_fee = 25;
    fee.payer_key = [7; 2592];
    let policy = duty.profile.review.unwrap();
    let start = duty.profile.cycle_start(seq).unwrap();
    t.version = 2;
    t.policy = policy.id();
    t.snapshot_parent = h(122);
    t.candidate_snapshot = h(123);
    t.miner_bond = PalwBondKeyV2(coin(999));
    t.original_deadline_ms = start + 500_000;
    t.original_deadline_daa = 185;
    t.fee_finalization_daa = 190;
    t.role_fee_cap_sompi = policy.role_fee_cap_sompi;
    t.role_liability_sompi = policy.role_liability_sompi;
    t.fee_input = coin(review);
    t.fee_maximum_sompi = 1000;
    t.role_fee_sompi = [1; 2];
    t.replacement_fee_sompi = policy.replacement_fee_cap_sompi.map(|v| v.min(1));
    t.fee_transaction_maximum_sompi = 1;
    t.fee_envelope.max_payload_bytes = crate::palw_minimal_review_v1::fees::PAYLOAD_BYTES as u64;
    t.fee_envelope.max_inputs = 1;
    t.fee_envelope.max_outputs = 2;
    t.fee_envelope.max_sig_ops = 1;
    t.fee_envelope.max_signature_script_bytes = 8192;
    t.fee_envelope.max_output_script_bytes = 128;
    t.check_policy(&policy).unwrap();
    let payer = kaspa_hashes::blake2b_512_address_payload(&fee.payer_key);
    let offer = JobOfferV1 {
        version: 2,
        network: duty.profile.network,
        profile: duty.profile.id(),
        lease: duty.id(),
        cycle_sequence: seq,
        source_anchor: t.snapshot_parent,
        original_fee: fee,
        job,
        review: Some(t),
    };
    AcceptedJobOfferV1 {
        reward_reservation: offer.reward_reservation(),
        reserved_reward_sompi: offer.job.quote.limits.max_reward,
        fee_source_amount: 1001,
        fee_payer: payer,
        accepted: point(if seq == 102 { 124 } else { 130 }),
        accepted_clock_ms: duty.lease.intake_cut(&duty.profile, seq).unwrap() - 1,
        offer,
        phase: JobPhaseV1::Queued,
        original_fee_paid: None,
        original_fee_released: false,
    }
}

fn prepare(state: &PalwChainStateV2, row: &AcceptedJobOfferV1, amount: u64) -> io::Result<VerifiedFeeReserveV1> {
    let entry = UtxoEntry::new(amount, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&row.fee_payer.as_bytes()), 50, false);
    let input = row.offer.review.unwrap().fee_input;
    prepare_reserve(
        &crate::config::params::TESTNET_PARAMS,
        state,
        &row.offer,
        row.accepted,
        |_| false,
        |p| (*p == input).then(|| entry.clone()),
        |_| false,
    )?
    .ok_or_else(|| invalid("missing fee proof"))
}

fn insert(b: &mut TransitionBuilder<'_>, row: &AcceptedJobOfferV1) {
    let proof = prepare(&b.state, row, 1001).unwrap();
    check_free(&b.state, &row.offer).unwrap();
    let expected = proof.initial_retained_bytes(&b.state).unwrap();
    let lease = row.offer.lease;
    write(b, lease, key(OFFER, row.id()), Some(row)).unwrap();
    write(b, lease, fee_key(row.offer.original_fee.input), Some(&row.id())).unwrap();
    let before = retained_bytes(&b.state, lease).unwrap();
    bind_reserve(b, &row.accepted, &proof).unwrap();
    assert_eq!(retained_bytes(&b.state, lease).unwrap() - before, expected);
    check_original(&b.state, row).unwrap();
    validate_state(&b.state).unwrap();
}

#[test]
fn independent_round_fee_race_and_underfunded_sibling_leave_no_partial_account() {
    let (p, state, duty, e) = fixture();
    let mut b = TransitionBuilder::new(&state, &p, false, false, false, false, &e);
    let first = job(&duty, 102, 1, 2);
    let second = job(&duty, 103, 3, 4);
    let before = b.state.kernel_route.clone();
    assert!(prepare(&b.state, &second, 1000).is_err());
    assert_eq!(b.state.kernel_route, before);
    insert(&mut b, &first);
    let committed = b.state.kernel_route.clone();
    let n = b.entries.len();
    for (a, r) in [(1, 3), (2, 3), (3, 1), (3, 2), (3, 3)] {
        assert!(check_free(&b.state, &job(&duty, 103, a, r).offer).is_err());
    }
    assert!(check_free(&b.state, &first.offer).is_err());
    assert!(prepare(&b.state, &second, 1000).is_err());
    assert_eq!(b.state.kernel_route, committed);
    assert_eq!(b.entries.len(), n);
    insert(&mut b, &second);
    assert_eq!(b.state.minimal_review_fee_locked_outpoints().unwrap().len(), 2);
    drop(b);
    assert_eq!(state.minimal_review_fee_locked_outpoints().unwrap().len(), 0);
}

#[test]
fn independent_round_released_fee_reopens_in_both_id_orders_and_after_cold_read() {
    let (p, state, duty, e) = fixture();
    let mut b = TransitionBuilder::new(&state, &p, false, false, false, false, &e);
    let mut first = job(&duty, 102, 1, 2);
    insert(&mut b, &first);
    assert!(state.selected_minimal_fee_hold(&first.offer).unwrap().is_none());
    let held = b.state.selected_minimal_fee_hold(&first.offer).unwrap().unwrap();
    assert_eq!(held.original_held, Some((coin(1), 1001)));
    assert_eq!(held.review_held, Some((coin(2), 1001)));
    assert_eq!(held.unpaid_envelope, Some(first.offer.review.unwrap().payment_envelope(&duty.profile.review.unwrap()).unwrap()));
    let mut missing = b.state.clone();
    missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, super::super::lock_key(coin(2))));
    assert!(missing.selected_minimal_fee_hold(&first.offer).is_err());
    let start = duty.profile.cycle_start(102).unwrap();
    let end = first.offer.review.unwrap().original_deadline_ms;
    sweep(&mut b, &point(126), end - 1 - duty.profile.origin_ms).unwrap();
    assert!(check_free(&b.state, &job(&duty, 103, 3, 2).offer).is_err());
    sweep(&mut b, &point(127), end - duty.profile.origin_ms).unwrap();
    first.original_fee_released = true;
    write::<Hash64>(&mut b, duty.id(), fee_key(coin(1)), None).unwrap();
    write(&mut b, duty.id(), key(OFFER, first.id()), Some(&first)).unwrap();
    validate_state(&b.state).unwrap();
    let released = b.state.clone();
    for descending in [false, true] {
        // Only test fixtures vary the nonce to cover both map orders.
        let next = (0..=255)
            .find_map(|nonce| {
                let mut row = job(&duty, 103, 1, 2);
                row.offer.job.nonce[1] = nonce;
                row.reward_reservation = row.offer.reward_reservation();
                ((row.id() < first.id()) == descending).then_some(row)
            })
            .unwrap();
        let mut child = TransitionBuilder::new(&released, &p, false, false, false, false, &e);
        insert(&mut child, &next);
        let mut restored = child.state.clone();
        let raw = borsh::to_vec(restored.kernel_route.as_ref().unwrap()).unwrap();
        restored.kernel_route = Some(borsh::from_slice(&raw).unwrap());
        validate_state(&restored).unwrap();
        check_original(&restored, &first).unwrap();
        check_original(&restored, &next).unwrap();
        let prior = restored.selected_minimal_fee_hold(&first.offer).unwrap().unwrap();
        assert!(prior.review_held.is_none() && prior.original_held.is_none() && prior.unpaid_envelope.is_none());
        assert_eq!(restored.selected_minimal_fee_hold(&next.offer).unwrap().unwrap().review_held, held.review_held);
        let mut spent = first.clone();
        spent.original_fee_released = false;
        spent.original_fee_paid = Some(h(700));
        assert!(check_original(&restored, &spent).is_err());
        assert!(check_spent(&restored, &first, coin(2)).is_err());
        for change in 0..5 {
            let mut bad = restored.clone();
            let mut row = next.clone();
            match change {
                0 => row.accepted_clock_ms = start + ORIGINAL_WINDOW_MS[1],
                1 => row.accepted = point(127),
                2 => row.fee_source_amount += 1,
                3 => row.accepted.daa_score = 126,
                _ => row.accepted_clock_ms = end - 1,
            }
            bad.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(OFFER, row.id())), borsh::to_vec(&row).unwrap());
            if change == 0 || change == 2 {
                assert!(check_original(&bad, &first).is_err());
            } else {
                assert!(validate_state(&bad).is_err());
            }
        }
        let mut torn = restored.clone();
        torn.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, lock_key(coin(2))));
        assert!(validate_state(&torn).is_err());
        assert!(check_free(&restored, &next.offer).is_err());
        check_free(&released, &next.offer).unwrap();
    }
}

#[test]
fn independent_round_released_fee_cross_use_needs_exact_balance_and_prior_release() {
    let (p, state, duty, e) = fixture();
    let mut b = TransitionBuilder::new(&state, &p, false, false, false, false, &e);
    let mut first = job(&duty, 102, 1, 2);
    insert(&mut b, &first);
    let next = job(&duty, 103, 2, 1);
    assert!(check_free(&b.state, &next.offer).is_err());
    let end = first.offer.review.unwrap().original_deadline_ms;
    sweep(&mut b, &point(127), end - duty.profile.origin_ms).unwrap();
    assert!(check_free(&b.state, &next.offer).is_err());
    first.original_fee_released = true;
    write::<Hash64>(&mut b, duty.id(), fee_key(coin(1)), None).unwrap();
    write(&mut b, duty.id(), key(OFFER, first.id()), Some(&first)).unwrap();
    let released = b.state.clone();
    insert(&mut b, &next);
    check_original(&b.state, &first).unwrap();
    let mut bad = first.clone();
    bad.fee_source_amount += 1;
    assert!(check_original(&b.state, &bad).is_err());
    let mut wrong = next.clone();
    wrong.fee_source_amount += 1;
    write(&mut b, duty.id(), key(OFFER, next.id()), Some(&wrong)).unwrap();
    assert!(validate_state(&b.state).is_err());
    drop(b);
    check_free(&released, &next.offer).unwrap();
}

#[test]
fn cold_job_fee_custody_requires_both_coins_only_on_the_selected_holding_branch() {
    let (p, state, duty, e) = fixture();
    let params = crate::config::params::TESTNET_PARAMS;
    let mut b = TransitionBuilder::new(&state, &p, false, false, false, false, &e);
    let job = job(&duty, 102, 1, 2);
    insert(&mut b, &job);
    let mut restored = b.state.clone();
    restored.last_point = Some(job.accepted);
    let raw = borsh::to_vec(restored.kernel_route.as_ref().unwrap()).unwrap();
    restored.kernel_route = Some(borsh::from_slice(&raw).unwrap());
    let entry = UtxoEntry::new(1001, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&job.fee_payer.as_bytes()), 50, false);
    let check = |s: &PalwChainStateV2, missing: Option<TransactionOutpoint>| {
        let mut reads = Vec::new();
        s.check_restored_minimal_job_fees_v1(&params, |point| {
            reads.push(*point);
            Ok((Some(*point) != missing).then(|| entry.clone()))
        })?;
        Ok::<_, io::Error>(reads)
    };
    assert_eq!(check(&restored, None).unwrap(), vec![coin(1), coin(2)]);
    for input in [coin(1), coin(2)] {
        assert!(check(&restored, Some(input)).is_err());
    }
    assert!(check(&state, None).unwrap().is_empty());
    let error = restored.check_restored_minimal_job_fees_v1(&params, |_| Err(io::ErrorKind::Interrupted.into())).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
}

#[test]
fn distinct_paid_originals_cannot_spend_the_same_coin_after_both_locks_are_gone() {
    let (_, _, duty, _) = fixture();
    let mut earlier = job(&duty, 102, 1, 2);
    let mut later = job(&duty, 103, 1, 3);
    earlier.original_fee_paid = Some(h(700));
    later.original_fee_paid = Some(h(701));
    for (first, second) in [(&earlier, &later), (&later, &earlier)] {
        let mut spent = history::JobFeeInputs::default();
        spent.original(first).unwrap();
        assert!(spent.original(second).is_err());
        assert!(spent.spend(coin(1)).is_err());
    }
    earlier.original_fee_paid = None;
    earlier.original_fee_released = true;
    let mut spent = history::JobFeeInputs::default();
    spent.original(&earlier).unwrap();
    spent.original(&later).unwrap();
    assert!(spent.check_legacy(coin(1)).is_err());
    spent.check_legacy(coin(2)).unwrap();
}
