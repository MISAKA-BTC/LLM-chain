//! Exercise the actual retained indexes, not a new issuer of signed offers.
//! The fee and Job fixtures only populate fields consumed by these checks.
use super::*;
use crate::{
    palw_fast_final600::{ORIGINAL_WINDOW_MS, cycle::CycleLeaseV1, offer},
    palw_minimal_review_v1::MinimalReviewJobTermsV1,
    palw_state_v2::{
        fast_cycle::tests::lease_fixture,
        fast_jobs::{AcceptedJobOfferV1, OFFER},
    },
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn fixture(version: u16) -> (PalwChainStateV2, FastCycleLeaseReceipt) {
    let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
    let (_, state, id, _) = lease_fixture(keys, version);
    let duty = state.fast_cycle_lease(id).unwrap().unwrap();
    (state, duty)
}

fn pending(state: &mut PalwChainStateV2, duty: &FastCycleLeaseReceipt, sequence: u64) -> AcceptedJobOfferV1 {
    let mut bytes = std::io::Cursor::new(vec![0u8; 65536]);
    let mut job = offer::StaticJobV1::deserialize_reader(&mut bytes).unwrap();
    job.nonce[0] = sequence as u8;
    job.deadline_exclusive_daa = 190;
    let mut review = MinimalReviewJobTermsV1::deserialize_reader(&mut bytes).unwrap();
    review.version = 2;
    review.original_deadline_daa = 185;
    review.original_deadline_ms = duty.profile.cycle_start(sequence).unwrap() + 500_000;
    let input = TransactionOutpoint::new(h(sequence), 1);
    review.fee_input = input;
    let offer = JobOfferV1 {
        version: 2,
        network: duty.profile.network,
        profile: duty.profile.id(),
        lease: duty.id(),
        cycle_sequence: sequence,
        source_anchor: h(123),
        original_fee: offer::OriginalFeeV1::deserialize_reader(&mut bytes).unwrap(),
        job,
        review: Some(review),
    };
    let payer = kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key);
    let accepted = PalwBlockContextV2 { block: h(sequence + 100), daa_score: 124, blue_score: 124, subsidy: 0 };
    let id = offer.id();
    let row = AcceptedJobOfferV1 {
        reward_reservation: offer.reward_reservation(),
        reserved_reward_sompi: offer.job.quote.limits.max_reward,
        fee_source_amount: offer.original_fee.maximum_fee,
        fee_payer: payer,
        offer,
        accepted,
        accepted_clock_ms: duty.accepted_clock_ms,
        phase: JobPhaseV1::Queued,
        original_fee_paid: None,
        original_fee_released: false,
    };
    let a = FeeAccount {
        offer: id,
        lease: duty.id(),
        accepted,
        payer,
        original_input: input,
        initial_amount: 10,
        head: input,
        remaining: 10,
        service_paid: 0,
        transaction_fees: 0,
        sequence: 0,
        claim: ClaimSlot::default(),
        paid: PaidIndex::default(),
        released: ReleaseSlot::default(),
    };
    let aux = &mut state.kernel_route.as_mut().unwrap().aux;
    for (k, raw) in [
        (key(OFFER, id), borsh::to_vec(&row).unwrap()),
        (key(ACTIVE, id), borsh::to_vec(&a.lease).unwrap()),
        (key(ACCOUNT, id), borsh::to_vec(&a).unwrap()),
    ] {
        assert!(aux.insert((TABLE, k), raw).is_none());
    }
    row
}

#[test]
fn independent_round_review_rejects_stale_daa_and_impossible_panel_or_gate_clock() {
    let (mut state, mut duty) = fixture(CycleLeaseV1::INDEPENDENT);
    let mut offer = pending(&mut state, &duty, 102).offer;
    let start = duty.profile.cycle_start(102).unwrap();
    assert!(duty.review_window_possible(&offer, 184).unwrap());
    assert!(!duty.review_window_possible(&offer, 185).unwrap());
    assert!(!duty.review_window_possible(&offer, 186).unwrap());
    let panel = start + ORIGINAL_WINDOW_MS[1];
    offer.review.as_mut().unwrap().original_deadline_ms = panel;
    assert!(!duty.review_window_possible(&offer, 124).unwrap());
    offer.review.as_mut().unwrap().original_deadline_ms = panel + 1;
    assert!(duty.review_window_possible(&offer, 124).unwrap());
    duty.profile.review.as_mut().unwrap().randomness.certificate_end_ms = 40_000;
    assert!(!duty.review_window_possible(&offer, 124).unwrap());
    offer.review.as_mut().unwrap().original_deadline_ms = start + ORIGINAL_WINDOW_MS[0] + 40_001;
    assert!(duty.review_window_possible(&offer, 124).unwrap());
    offer.cycle_sequence = u64::MAX;
    assert!(duty.review_window_possible(&offer, 124).is_err());
    let (_, old) = fixture(1);
    assert!(old.review_window_possible(&offer, 186).unwrap());
}

#[test]
fn independent_round_review_slot_survives_original_and_reorg_until_terminal_release() {
    let (mut state, duty) = fixture(CycleLeaseV1::INDEPENDENT);
    let mut first = pending(&mut state, &duty, 102);
    check_review_slots(&state, Some(&duty)).unwrap();
    pending(&mut state, &duty, 103);
    let before = state.clone();
    let full = |state: &PalwChainStateV2| {
        let err = check_review_slots(state, Some(&duty)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            err.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(),
            Some(&ClaimCapacityHold::Reviews { pending: 2, active: 0, limit: 2 })
        );
        check_review_slots(state, None).unwrap();
    };
    // The old active-only check cannot distinguish these pending reservations.
    assert_eq!(minimal_review::active_load(&state, 2).unwrap(), (0, 2));
    full(&state);
    let k = (TABLE, key(OFFER, first.id()));
    first.phase = JobPhaseV1::ExecBound { close: h(11), slot: 0, reservation: h(12) };
    first.original_fee_paid = Some(h(13));
    state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&first).unwrap());
    full(&state);
    first.original_fee_paid = None;
    first.original_fee_released = true;
    state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&first).unwrap());
    check_review_slots(&state, Some(&duty)).unwrap();
    first.original_fee_released = false;
    first.phase = JobPhaseV1::Unexecuted { block: h(15), clock_ms: 123 };
    state.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&first).unwrap());
    check_review_slots(&state, Some(&duty)).unwrap();
    full(&before);
    let mut torn = before.clone();
    torn.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(ACCOUNT, first.id())));
    assert!(check_review_slots(&torn, None).is_err());
    let mut orphan = before.clone();
    let mut a = read::<FeeAccount>(&orphan, key(ACCOUNT, first.id())).unwrap().unwrap();
    a.claim.value = Some(h(51));
    orphan.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(ACCOUNT, first.id())), borsh::to_vec(&a).unwrap());
    assert!(check_review_slots(&orphan, None).is_err());
}

#[test]
fn independent_round_review_respects_older_pending_jobs_without_changing_legacy_only_rules() {
    let (mut state, old) = fixture(1);
    let (_, new) = fixture(CycleLeaseV1::INDEPENDENT);
    pending(&mut state, &old, 102);
    pending(&mut state, &old, 103);
    check_review_slots(&state, Some(&old)).unwrap();
    check_review_slots(&state, None).unwrap();
    assert!(check_review_slots(&state, Some(&new)).is_err());
}

#[test]
fn independent_round_review_handoff_is_one_slot_and_a_discarded_builder_has_no_effect() {
    let (params, mut state, id, extras) = lease_fixture(std::array::from_fn(|i| [71 + i as u8; 2592]), CycleLeaseV1::INDEPENDENT);
    let duty = state.fast_cycle_lease(id).unwrap().unwrap();
    let first = pending(&mut state, &duty, 102);
    pending(&mut state, &duty, 103);
    let original = state.kernel_route.clone();
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let claim = minimal_review::tests::install_slot_fixture(&mut b.state, first.id(), id);
    // Work without its corresponding claim binding is a torn transition.
    assert!(check_review_slots(&b.state, None).is_err());
    bind_claim(&mut b, first.id(), claim).unwrap();
    assert_eq!(bound_review_claim(&b.state, first.id()).unwrap(), Some(claim));
    check_review_slots(&b.state, None).unwrap();
    let err = check_review_slots(&b.state, Some(&duty)).unwrap_err();
    assert_eq!(
        err.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(),
        Some(&ClaimCapacityHold::Reviews { pending: 1, active: 1, limit: 2 })
    );
    assert!(bind_claim(&mut b, first.id(), h(555)).is_err());
    drop(b);
    assert_eq!(state.kernel_route, original);
    assert_eq!(bound_review_claim(&state, first.id()).unwrap(), None);
    check_review_slots(&state, None).unwrap();
}

#[test]
fn independent_round_exec_replay_uses_original_lease_and_close_daa() {
    use crate::palw_state_v2::fast_jobs::execution::check_independent_review;
    let (mut state, duty) = fixture(CycleLeaseV1::INDEPENDENT);
    let mut offer = pending(&mut state, &duty, 102).offer;
    check_independent_review(&state, &offer, duty.id(), 184).unwrap();
    assert!(check_independent_review(&state, &offer, duty.id(), 185).is_err());
    assert!(check_independent_review(&state, &offer, duty.id(), 186).is_err());
    offer.lease = h(9);
    assert!(check_independent_review(&state, &offer, duty.id(), 184).is_err());
    let (mut legacy, old) = fixture(1);
    let prior = pending(&mut legacy, &old, 102).offer;
    assert!(check_independent_review(&legacy, &prior, old.id(), 184).is_err());
}

#[test]
fn selected_review_and_parallel_proposals_use_one_shared_limit_after_reorg() {
    let (mut state, duty) = fixture(CycleLeaseV1::INDEPENDENT);
    let before = state.clone();
    check_review_batch(&before, Some(&duty), 2).unwrap();
    pending(&mut state, &duty, 102);
    check_review_slots(&state, Some(&duty)).unwrap();
    let err = check_review_batch(&state, Some(&duty), 2).unwrap_err();
    assert_eq!(
        err.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(),
        Some(&ClaimCapacityHold::Reviews { pending: 1, active: 0, limit: 2 })
    );
    check_review_batch(&before, Some(&duty), 2).unwrap();
}
