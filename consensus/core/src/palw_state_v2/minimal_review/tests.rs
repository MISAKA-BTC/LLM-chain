//! Negative restore tests do not mint a native issuer or install a fake committee.
use super::*;
fn h(n:u64)->Hash64{Hash64::from_u64_word(n)}
fn empty_route()->PalwKernelRouteStateV1 {
    PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(41),h(42)),None,Default::default())
}
#[test]
fn an_advertised_dual_receipt_without_native_sources_never_restores_as_approval(){
    let mut state=PalwChainStateV2::genesis();let mut route=empty_route();
    let accepted=PalwBlockContextV2{block:h(2),blue_score:2,daa_score:2,subsidy:0};
    let row=ApprovalRecord {lease:h(3),clock_ms:100,receipt:MinimalProvisionalApprovalV1 {
        version:VERSION,network:h(4),registration_id:h(5),model:h(6),
        work:crate::palw_canonical_ccu_v1::WorkAccountingBindingV1{model_version:h(7),meter:h(8),work_profile:h(9),facts:h(10),ccu:1,job_max:2},
        profile:h(11),original_admission:h(12),claim:h(13),original_block:h(14),work_key:h(15),execution_contract:h(16),
        four_roots:[h(17);4],result_commitment:h(13),operators:[h(18),h(19),h(20)],allocations:[h(21),h(22)],
        approval_ids:[h(23),h(24)],accepted}};
    let preview = |state: &PalwChainStateV2| {
        crate::palw_fast_worker_v1::minimal_review::FinalWorkV1::read_with_history(
            &crate::config::params::TESTNET_PARAMS, state, row.receipt.claim, 10,
            |_, _| panic!("no history reads before authenticated approval"),
        )
    };
    assert!(preview(&state).unwrap().is_none());
    let token=VerifiedMinimalApprovalV1{receipt:row.receipt};
    assert!(token.check_selected_state(&state).is_err(), "a retained token cannot authorize an absent selected receipt");
    let bytes=borsh::to_vec(&row).unwrap();let k=key(APPROVED,row.receipt.claim);
    let mut reader=NativeWireReaderV1::new(bytes.as_slice(),bytes.len() as u64);
    scan_row(&k,&mut reader).unwrap();assert_eq!(reader.remaining(),0);
    route.aux.insert((TABLE,k),bytes);state.kernel_route=Some(route);state.last_point=Some(accepted);
    assert!(state.verified_minimal_approval(row.receipt.claim).is_err());
    assert!(state.final_review(row.receipt.claim).is_err());
    assert!(preview(&state).is_err());
    assert!(token.check_selected_state(&state).is_err(), "matching advertised bytes are not native evidence");
    assert!(validate_restored_state(&state).is_err());
}
#[test]
fn unknown_and_legacy_receipt_rows_cannot_be_imported_as_native_state(){
    for k in [[LEGACY_PREFIX,h(1).as_byte_slice()].concat(),[PREFIX,b"fabricated/",h(1).as_byte_slice()].concat()] {
        let mut state=PalwChainStateV2::genesis();let mut route=empty_route();
        route.aux.insert((TABLE,k),vec![0]);state.kernel_route=Some(route);
        assert!(validate_restored_state(&state).is_err());
    }
}


/// Routing and persistence regression for multiple winners. These retained-row
/// fixtures do not issue native approval: full source/lot validation is separate.
#[test]
fn concurrent_winners_share_a_lease_without_sharing_role_ownership() {
    let (base, template, _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    let facts = CanonicalExecutionFactsV1 { version: crate::palw_canonical_ccu_v1::VERSION,
        input_tokens: 2, generated_tokens: 2, stop: crate::palw_canonical_ccu_v1::CanonicalStopV1::Limit,
        last_token: 1, reused_prefix: None, routes: Vec::new() };
    assert_eq!(facts.id(), base.source.work.facts);
    let mut state = PalwChainStateV2::genesis();
    let mut route = empty_route();
    let lease = h(600);
    let mut expected = Vec::new();
    for i in 0..2u64 {
        let mut set = base.clone();
        set.source.claim = h(610 + i);
        set.source.original_admission = h(620 + i);
        set.source.registration_id = h(630 + i);
        set.source.work_key = h(640 + i);
        set.source.result_commitment = set.source.claim;
        // The same period, model, candidates and freeze point can produce
        // several accepted jobs. Work identity remains per natural Original.
        set.validate().unwrap();
        let claim = set.source.claim;
        let work = ReviewRecord { lease, offer: h(650 + i), snapshot: h(660 + i),
            frozen_clock_ms: 100, set: set.clone(), facts: facts.clone(), miner_signed: Vec::new() };
        route.aux.insert((TABLE, key(WORK, claim)), borsh::to_vec(&work).unwrap());
        route.aux.insert((TABLE, key(ACTIVE, claim)), borsh::to_vec(&lease).unwrap());
        let extent = [WORK, ACTIVE].iter().map(|prefix| {
            let k = key(prefix, claim);
            (9 + k.len() + route.aux[&(TABLE, k)].len()) as u64
        }).sum::<u64>();
        assert_eq!(admission::work_growth(&work).unwrap(), extent);
        let mut larger = work.clone();
        larger.miner_signed.resize(100, 0);
        assert_eq!(admission::work_growth(&larger).unwrap(), extent + 100);
        for (j, prototype) in template.iter().enumerate() {
            let mut allocation = prototype.clone();
            allocation.claim = claim;
            allocation.original_admission = set.source.original_admission;
            allocation.candidate_set = set.id();
            allocation.randomness.candidate_set = set.id();
            allocation.liability_lot = i * 2 + j as u64;
            let id = allocation.id();
            let row = AllocationRecord { lease, allocated_ms: 200, previous: None, allocation: allocation.clone() };
            route.aux.insert((TABLE, key(ALLOCATION, id)), borsh::to_vec(&row).unwrap());
            route.aux.insert((TABLE, role_key(CURRENT, claim, allocation.role)), borsh::to_vec(&id).unwrap());
            let replay = ReplayRecord { lease, claim, role: allocation.role, allocation: id,
                signed: vec![i as u8 + 1, j as u8], accepted: PalwBlockContextV2 {
                    block: h(732), blue_score: allocation.accepted.blue_score + 1, ..allocation.accepted
                }, accepted_ms: 300 };
            route.aux.insert((TABLE, role_key(REPLAY, claim, allocation.role)), borsh::to_vec(&replay).unwrap());
            expected.push((claim, allocation.role, id, replay.signed));
        }
    }
    state.kernel_route = Some(route);
    let all = state.minimal_pending_reviews_after(None, 10).unwrap();
    assert_eq!(all.len(), 2, "the worker must discover both jobs from the same service lease");
    let first = state.minimal_pending_reviews_after(None, 1).unwrap();
    let second = state.minimal_pending_reviews_after(Some(first[0].source.claim), 1).unwrap();
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].source.claim, second[0].source.claim);
    let ids: std::collections::BTreeSet<_> = expected.iter().map(|(_, _, id, _)| *id).collect();
    assert_eq!(ids.len(), 4, "neither role nor another winning job can reuse an allocation identity");
    for (claim, role, id, signed) in &expected {
        assert_eq!(state.minimal_review_allocation(*claim, *role).unwrap().unwrap().id(), *id);
        assert_eq!(state.minimal_review_signed_approval(*claim, *role).unwrap(), Some(signed.clone()));
        assert!(state.verified_minimal_approval(*claim).unwrap().is_none());
    }
    let mut claims = [expected[0].0, expected[2].0];
    claims.sort();
    let mut cross = state.clone();
    cross.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(ACTIVE, claims[1])), borsh::to_vec(&h(999)).unwrap());
    assert_eq!(cross.minimal_pending_reviews_after(None, 1).unwrap()[0].source.claim, claims[0]);
    assert!(cross.has_pending_review_after(claims[0]));
    assert!(cross.minimal_pending_reviews_after(Some(claims[0]), 1).is_err());
    assert!(!cross.has_pending_review_after(claims[1]));
    // Existing approvals remain readable even at saturation. Only the
    // selected active index can free a slot. Reorg restores the previous cap.
    assert!(!admission::active_room(&state, 2).unwrap());
    let k = (TABLE, key(ACTIVE, expected[0].0));
    let active = state.kernel_route.as_mut().unwrap().aux.remove(&k).unwrap();
    assert_eq!(admission::active_room(&state, 2).unwrap(), base.policy.max_active_reviews > 1);
    assert!(!admission::active_room(&state, 1).unwrap());
    state.kernel_route.as_mut().unwrap().aux.insert(k, active);
    assert!(!admission::active_room(&state, 2).unwrap());
    // A corrupted current pointer must not silently alias the other winner.
    let (claim, role, _, _) = expected[0];
    let other_id = expected[2].2;
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, role_key(CURRENT, claim, role)), borsh::to_vec(&other_id).unwrap());
    assert!(state.minimal_review_allocation(claim, role).is_err());
    assert_eq!(state.minimal_review_allocation(expected[2].0, expected[2].1).unwrap().unwrap().id(), other_id);
}

#[test]
fn replay_clock_follows_the_selected_seat_through_replacement_and_undo() {
    let (mut set, template, _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    for candidate in &mut set.candidates { candidate.role_mask = 3; }
    set.source.review_candidates = set.commitment();
    let mut first = template[0].clone();
    first.candidate_set = set.id();
    first.randomness.candidate_set = set.id();
    first.ordered_candidates = candidate_order(&set, &first.randomness, None).unwrap();
    first.responsibility_source = set.candidates.iter().find(|c| Some(c.panel_id) == first.selected()).unwrap().responsibility_source;
    let replacement_ms = 200 + set.policy.response_timeout_ms + 30;
    let mut next = first.clone();
    next.position += 1;
    next.accepted.block = h(710);
    next.accepted.blue_score += 1;
    next.responsibility_source = set.candidates.iter().find(|c| Some(c.panel_id) == next.selected()).unwrap().responsibility_source;
    let mut state = PalwChainStateV2::genesis();
    let mut route = empty_route();
    let current = (TABLE, role_key(CURRENT, first.claim, first.role));
    let read = |state: &PalwChainStateV2| state.minimal_review_allocation_with_clock(first.claim, first.role);
    assert!(read(&state).unwrap().is_none());
    for (allocation, allocated_ms, previous) in [(first.clone(), 200, None), (next.clone(), replacement_ms, Some(first.id()))] {
        let id = allocation.id();
        let row = AllocationRecord { lease: h(700), allocated_ms, previous, allocation };
        route.aux.insert((TABLE, key(ALLOCATION, id)), borsh::to_vec(&row).unwrap());
    }
    state.kernel_route = Some(route);
    for (allocation, start) in [(&first, 200), (&next, replacement_ms), (&first, 200)] {
        state.kernel_route.as_mut().unwrap().aux.insert(current.clone(), borsh::to_vec(&allocation.id()).unwrap());
        assert_eq!(read(&state).unwrap(), Some((allocation.clone(), start)));
        assert!(crate::palw_fast_worker_v1::minimal_review::replay_window_open(
            allocation, start, set.policy.response_timeout_ms, allocation.accepted.daa_score, start + set.policy.response_timeout_ms - 1,
        ).unwrap());
        assert!(!crate::palw_fast_worker_v1::minimal_review::replay_window_open(
            allocation, start, set.policy.response_timeout_ms, allocation.accepted.daa_score, start + set.policy.response_timeout_ms,
        ).unwrap());
    }
    state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(ALLOCATION, first.id())));
    assert!(read(&state).is_err());
}

/// A retained Work and ACTIVE pair for exercising the fee-to-Work handoff
/// counter. As in the concurrent-winners test, this grants no approval.
pub(in crate::palw_state_v2) fn install_slot_fixture(state: &mut PalwChainStateV2, offer: Hash64, lease: Hash64) -> Hash64 {
    let (set, _, _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    let facts = CanonicalExecutionFactsV1 { version: crate::palw_canonical_ccu_v1::VERSION,
        input_tokens: 2, generated_tokens: 2, stop: crate::palw_canonical_ccu_v1::CanonicalStopV1::Limit,
        last_token: 1, reused_prefix: None, routes: Vec::new() };
    let claim = set.source.claim;
    let work = ReviewRecord { lease, offer, snapshot: h(660), frozen_clock_ms: 100, set, facts, miner_signed: Vec::new() };
    let aux = &mut state.kernel_route.as_mut().unwrap().aux;
    assert!(aux.insert((TABLE, key(WORK, claim)), borsh::to_vec(&work).unwrap()).is_none());
    assert!(aux.insert((TABLE, key(ACTIVE, claim)), borsh::to_vec(&lease).unwrap()).is_none());
    claim
}

// These fixtures exercise schedule and ordering checks only. Candidate
// authentication, signatures and BMR lots remain separate requirements.
#[test]
fn independent_assignment_waits_for_g14_on_the_parent_even_on_a_clock_plateau() {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(empty_route());
    let claim = install_slot_fixture(&mut state, h(810), h(811));
    let work = state.minimal_work_record(claim).unwrap().unwrap();
    let cut = work.frozen_clock_ms + work.set.policy.randomness.certificate_end_ms;
    let point = PalwBlockContextV2 { block: h(820), blue_score: 25, daa_score: 15, subsidy: 0 };
    let next = PalwBlockContextV2 { block: h(821), blue_score: 30, ..point };
    let schedule = |state: &PalwChainStateV2, at, ms| {
        admission::scheduled_position(state, &work, ReviewRoleV1::GateC, None, at, ms)
    };
    assert_eq!(schedule(&state, next, cut).unwrap(), None);
    let g = ReplayRecord {
        claim, lease: work.lease, role: ReviewRoleV1::G14, allocation: h(812),
        signed: vec![], accepted: point, accepted_ms: cut,
    };
    let k = (TABLE, role_key(REPLAY, claim, ReviewRoleV1::G14));
    state.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&g).unwrap());
    assert_eq!(schedule(&state, next, cut).unwrap(), Some(0));
    for wrong in [
        point,
        PalwBlockContextV2 { block: h(822), ..point },
        PalwBlockContextV2 { block: point.block, ..next },
        PalwBlockContextV2 { daa_score: 14, ..next },
        PalwBlockContextV2 { blue_score: 24, ..next },
    ] {
        assert!(schedule(&state, wrong, cut).is_err());
    }
    assert!(schedule(&state, next, cut - 1).is_err());
}

#[test]
fn elapsed_response_time_alone_cannot_replace_a_seat_on_the_same_block() {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(empty_route());
    let claim = install_slot_fixture(&mut state, h(840), h(841));
    let work = state.minimal_work_record(claim).unwrap().unwrap();
    let (_, [allocation, _], _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    let allocated_ms = work.frozen_clock_ms + work.set.policy.randomness.certificate_end_ms;
    let prior = AllocationRecord { lease: work.lease, allocated_ms, previous: None, allocation };
    let point = prior.allocation.accepted;
    let next = PalwBlockContextV2 { block: h(842), blue_score: point.blue_score + 2, ..point };
    let limit = allocated_ms + work.set.policy.response_timeout_ms;
    let schedule = |at, ms| admission::scheduled_position(&state, &work, ReviewRoleV1::G14, Some(&prior), at, ms);
    assert_eq!(schedule(next, limit - 1).unwrap(), None);
    assert_eq!(schedule(next, limit).unwrap(), Some(1));
    assert!(schedule(point, limit).is_err());
    assert!(schedule(PalwBlockContextV2 { block: point.block, ..next }, limit).is_err());
}

#[test]
fn terminal_history_includes_unsigned_lots_and_requires_prior_replays() {
    let mut state = PalwChainStateV2::genesis();
    let mut route = empty_route();
    let (_, [allocation, _], _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    let (claim, role, id, point) = (allocation.claim, allocation.role, allocation.id(), allocation.accepted);
    let seat = AllocationRecord { lease: h(851), allocated_ms: 400, previous: None, allocation };
    route.aux.insert((TABLE, key(ALLOCATION, id)), borsh::to_vec(&seat).unwrap());
    route.aux.insert((TABLE, role_key(CURRENT, claim, role)), borsh::to_vec(&id).unwrap());
    state.kernel_route = Some(route);
    let check = |s: &PalwChainStateV2, at, ms| validation::check_terminal_history(s, claim, at, ms);
    // A fault can be bound after the automatic assignment on the same block.
    check(&state, point, 400).unwrap();
    assert!(check(&state, point, 401).is_err());
    assert!(check(&state, PalwBlockContextV2 { block: h(852), ..point }, 400).is_err());
    let accepted = PalwBlockContextV2 { block: h(853), blue_score: point.blue_score + 1, ..point };
    assert!(check(&state, accepted, 399).is_err());
    let replay = ReplayRecord { claim, lease: seat.lease, role, allocation: id, signed: vec![], accepted, accepted_ms: 401 };
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, role_key(REPLAY, claim, role)), borsh::to_vec(&replay).unwrap());
    assert!(check(&state, accepted, 401).is_err());
    let end = PalwBlockContextV2 { block: h(854), blue_score: accepted.blue_score + 1, ..accepted };
    assert!(check(&state, end, 400).is_err());
    check(&state, end, 401).unwrap();
}

fn original_facts() -> CanonicalExecutionFactsV1 {
    CanonicalExecutionFactsV1 {
        version: crate::palw_canonical_ccu_v1::VERSION,
        input_tokens: 2,
        generated_tokens: 2,
        stop: crate::palw_canonical_ccu_v1::CanonicalStopV1::Limit,
        last_token: 1,
        reused_prefix: None,
        routes: Vec::new(),
    }
}

#[test]
fn miner_claim_lookup_never_relaxes_original_facts_bound_or_accepts_trailing_data() {
    let (set, _, _) = test_candidate_fixture([[1; 2592], [2; 2592]]);
    let s = set.source;
    let statement = miner::MinimalMinerWorkV1 {
        version: VERSION, network: s.network, profile: s.profile, registration_id: s.registration_id,
        claim: s.claim, work_key: s.work_key, execution_contract: s.execution_contract, model: s.model,
        four_roots: s.four_roots, result_commitment: s.result_commitment, miner_operator: s.miner_operator, work: s.work,
    };
    // The locator is deliberately unauthenticated. It can only look up the
    // original profile and cannot supply a signature or a larger facts limit.
    let mut signed = miner::miner_work_message(&statement);
    signed.resize(signed.len() + APPROVAL_SIGNATURE_BYTES, 0);
    let body = MinimalMinerAdmissionV1 { facts: original_facts(), signed_statement: signed };
    let mut bytes = body.encode().unwrap();
    let cap = u32::try_from(borsh::object_length(&body.facts).unwrap()).unwrap();
    assert_eq!(MinimalMinerAdmissionV1::claim_hint(&bytes).unwrap(), s.claim);
    assert_eq!(MinimalMinerAdmissionV1::decode(&bytes, cap).unwrap(), body);
    assert!(MinimalMinerAdmissionV1::decode(&bytes, cap - 1).is_err());
    assert!(MinimalMinerAdmissionV1::claim_hint(&bytes[..bytes.len() - 1]).is_err());
    bytes.push(0);
    assert!(MinimalMinerAdmissionV1::claim_hint(&bytes).is_err());
    bytes.pop();
    let size = miner::MINER_ADMISSION_TAG.len() + cap as usize;
    bytes[size..size + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(MinimalMinerAdmissionV1::claim_hint(&bytes).is_err());
}

/// Recreate the compact selected-route evidence with the same meter fixture
/// and signed replay messages as the normal provisional approval calculation.
/// This fixture does not issue a native token or a consensus credit.
fn signed_review_route() -> (PalwKernelRouteStateV1, ApprovalRecord) {
    use libcrux_ml_dsa::ml_dsa_87;
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([201 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (set, mut seats, checked) = test_candidate_fixture(keys);
    let point = |at| PalwBlockContextV2 { block: h(at), blue_score: at, daa_score: at, subsidy: 0 };
    seats[1].accepted = point(15);
    let mut route = empty_route();
    let lease = h(800);
    let s = &set.source;
    let claim = s.claim;
    let signed: [Vec<u8>; 2] = std::array::from_fn(|i| {
        let a = &seats[i];
        let c = &set.candidates[i];
        let statement = MinimalReplayApprovalV1 {
            version: VERSION, network: s.network, registration_id: s.registration_id, model: s.model, work: s.work,
            profile: s.profile, original_admission: s.original_admission, claim, original_block: s.original_block,
            work_key: s.work_key, execution_contract: s.execution_contract, four_roots: s.four_roots,
            result_commitment: s.result_commitment, role: a.role, allocation: a.id(), panel_id: c.panel_id,
            operator_id: c.operator_id, selected_position: a.position, verdict: ReplayVerdictV1::Matches,
        };
        let mut wire = approval_message(&statement);
        let sig = ml_dsa_87::sign(&actors[i].signing_key, &wire, a.role.domain(), [0; 32]).unwrap();
        wire.extend_from_slice(sig.as_slice());
        let seat = AllocationRecord { lease, allocated_ms: 200 + i as u64 * 200, previous: None, allocation: a.clone() };
        let replay = ReplayRecord {
            lease, claim, role: a.role, allocation: a.id(), signed: wire.clone(),
            accepted: point(14 + i as u64 * 2), accepted_ms: seat.allocated_ms + 100,
        };
        route.aux.insert((TABLE, key(ALLOCATION, a.id())), borsh::to_vec(&seat).unwrap());
        route.aux.insert((TABLE, role_key(CURRENT, claim, a.role)), borsh::to_vec(&a.id()).unwrap());
        route.aux.insert((TABLE, role_key(REPLAY, claim, a.role)), borsh::to_vec(&replay).unwrap());
        wire
    });
    let receipt = calculate_provisional_approval(&set, &seats, [&signed[0], &signed[1]], point(17), 2_000, &checked).unwrap();
    let row = ApprovalRecord { lease, receipt, clock_ms: 2_000 };
    let work = ReviewRecord {
        lease, offer: h(801), snapshot: h(802), frozen_clock_ms: 100, set, facts: original_facts(), miner_signed: Vec::new(),
    };
    route.aux.insert((TABLE, key(WORK, claim)), borsh::to_vec(&work).unwrap());
    route.aux.insert((TABLE, key(APPROVED, claim)), borsh::to_vec(&row).unwrap());
    assert_eq!(approval_from_route(&route, claim).unwrap(), Some(receipt));
    (route, row)
}

#[test]
fn final_operation_charges_both_saved_signatures_per_actual_read_and_resets_on_retry() {
    use crate::pq_accounts::auth_limits::{Block, rechecks::operation, with_selected_rechecks};
    let (route, row) = signed_review_route();
    let prefix = Block::default();
    let read = || approval_from_route(&route, row.receipt.claim);
    let run = |active, overflow| {
        with_selected_rechecks(active, || {
            let _final = operation();
            for _ in 0..9 {
                let _window = operation();
                assert_eq!(read().unwrap(), Some(row.receipt));
            }
            if overflow {
                // A hold cannot mask a rejected tenth dual approval.
                assert_eq!(read().is_err(), active.is_some());
            }
        })
    };
    for _ in 0..2 {
        assert!(run(Some(&prefix), true).is_err());
        run(Some(&prefix), false).unwrap();
    }
    run(None, true).unwrap();
}

#[test]
fn confirmation_reopens_each_view_once_and_retires_the_inner_pair_before_retry() {
    use crate::pq_accounts::auth_limits::{Block, rechecks, with_selected_rechecks};
    let (parent, saved) = signed_review_route();
    let current = parent.clone();
    let claim = saved.receipt.claim;
    let read = |route: &PalwKernelRouteStateV1| {
        assert_eq!(approval_from_route(route, claim).unwrap(), Some(saved.receipt));
    };
    for _ in 0..2 {
        with_selected_rechecks(Some(&Block::default()), || {
            let _operation = rechecks::operation();
            rechecks::signatures(14).unwrap();
            with_route_reads(&parent, || {
                read(&parent);
                with_route_reads(&current, || {
                    assert!(read_scope::receipt(&current, claim).is_none());
                    read(&current);
                    with_route_reads(&current, || read(&current));
                    read(&parent);
                });
                assert!(read_scope::receipt(&current, claim).is_none());
                read(&parent);
            });
            assert!(read_scope::receipt(&parent, claim).is_none());
        }).unwrap();
    }
}

#[test]
fn final_reads_share_a_checked_pair_only_on_one_immutable_route() {
    use crate::pq_accounts::auth_limits::{Block, rechecks, with_selected_rechecks};
    let (route, saved) = signed_review_route();
    let claim = saved.receipt.claim;
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    let selected = state.kernel_route.as_ref().unwrap();
    let restored = (*selected).clone();
    let read = |r: &PalwKernelRouteStateV1| approval_from_route(r, claim);
    let prefix = Block::default();
    for _ in 0..2 {
        with_selected_rechecks(Some(&prefix), || {
            state.with_final_reads(|| {
                rechecks::signatures(16).unwrap();
                assert_eq!(read(selected).unwrap(), Some(saved.receipt));
                state.with_final_reads(|| assert_eq!(read(selected).unwrap(), Some(saved.receipt)));
                // Two structurally authenticated signatures alone cannot
                // issue a credit or a full Final.
                assert!(read_scope::verified(selected, claim).is_none());
                assert!(read_scope::receipt(selected, h(891)).is_none());
            });
            assert!(read_scope::receipt(selected, claim).is_none());
        }).unwrap();
        assert!(with_selected_rechecks(Some(&prefix), || {
            state.with_final_reads(|| {
                rechecks::signatures(16).unwrap();
                read(selected).unwrap();
                assert!(read(&restored).is_err());
            });
        }).is_err());
    }
    with_selected_rechecks(None, || state.with_final_reads(|| {
        read(selected).unwrap();
        assert!(read_scope::receipt(selected, claim).is_none());
    })).unwrap();
}

#[test]
fn a_checked_window_never_upgrades_without_retained_work_or_survives_replacement() {
    use crate::pq_accounts::auth_limits::{Block, with_selected_rechecks};
    let (route, saved) = signed_review_route();
    let claim = saved.receipt.claim;
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    with_selected_rechecks(Some(&Block::default()), || {
        state.with_final_reads(|| {
            let route = state.kernel_route.as_ref().unwrap();
            assert_eq!(approval_from_route(route, claim).unwrap(), Some(saved.receipt));
            assert!(state.verified_minimal_approval(claim).is_err());
            assert!(read_scope::verified(route, claim).is_none());
        });
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, role_key(CURRENT, claim, ReviewRoleV1::G14)));
        state.with_final_reads(|| {
            assert!(approval_from_route(state.kernel_route.as_ref().unwrap(), claim).is_err());
        });
    }).unwrap();
}

#[test]
fn compact_approval_requires_exact_signed_operators_ccu_and_current_assignments() {
    let (mut route, saved) = signed_review_route();
    let claim = saved.receipt.claim;
    let k = (TABLE, key(APPROVED, claim));
    let mut alias = saved.clone();
    alias.receipt.operators[2] = saved.receipt.operators[0];
    let mut false_ccu = saved.clone();
    false_ccu.receipt.work.ccu += 1;
    let mut swapped = saved.clone();
    swapped.receipt.allocations.swap(0, 1);
    let mut wrong_result = saved.clone();
    wrong_result.receipt.result_commitment = h(908);
    for changed in [alias, false_ccu, swapped, wrong_result] {
        route.aux.insert(k.clone(), borsh::to_vec(&changed).unwrap());
        assert!(approval_from_route(&route, claim).is_err());
    }
    route.aux.insert(k, borsh::to_vec(&saved).unwrap());
    let pointer = (TABLE, role_key(CURRENT, claim, ReviewRoleV1::GateC));
    let old = route.aux.insert(pointer.clone(), borsh::to_vec(&saved.receipt.allocations[0]).unwrap()).unwrap();
    assert!(approval_from_route(&route, claim).is_err());
    route.aux.insert(pointer, old);
    assert_eq!(approval_from_route(&route, claim).unwrap(), Some(saved.receipt));
}

#[test]
fn compact_approval_requires_both_replays_in_their_actual_response_windows() {
    let (mut route, saved) = signed_review_route();
    let claim = saved.receipt.claim;
    let k = (TABLE, role_key(REPLAY, claim, ReviewRoleV1::GateC));
    let mut replay: ReplayRecord = borsh::from_slice(&route.aux[&k]).unwrap();
    let old = replay.clone();
    replay.accepted_ms = 1_399;
    route.aux.insert(k.clone(), borsh::to_vec(&replay).unwrap());
    assert_eq!(approval_from_route(&route, claim).unwrap(), Some(saved.receipt));
    replay.accepted_ms = 1_400;
    route.aux.insert(k.clone(), borsh::to_vec(&replay).unwrap());
    assert!(approval_from_route(&route, claim).is_err());
    replay = old.clone();
    replay.allocation = saved.receipt.allocations[0];
    route.aux.insert(k.clone(), borsh::to_vec(&replay).unwrap());
    assert!(approval_from_route(&route, claim).is_err());
    route.aux.insert(k, borsh::to_vec(&old).unwrap());
    let first = (TABLE, role_key(REPLAY, claim, ReviewRoleV1::G14));
    let mut g: ReplayRecord = borsh::from_slice(&route.aux[&first]).unwrap();
    g.accepted = PalwBlockContextV2 { block: h(15), blue_score: 15, daa_score: 15, subsidy: 0 };
    route.aux.insert(first, borsh::to_vec(&g).unwrap());
    assert!(approval_from_route(&route, claim).is_err());
}

#[test]
fn delayed_allocation_never_shortens_the_first_or_replacement_response() {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(empty_route());
    let claim = install_slot_fixture(&mut state, h(860), h(861));
    let mut work = state.minimal_work_record(claim).unwrap().unwrap();
    let (_, [allocation, _], _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    let allocated_ms = work.frozen_clock_ms + work.set.policy.randomness.certificate_end_ms;
    let width = work.set.policy.response_timeout_ms;
    let prior = AllocationRecord { lease: work.lease, allocated_ms, previous: None, allocation };
    let point = prior.allocation.accepted;
    let next = PalwBlockContextV2 { block: h(862), blue_score: point.blue_score + 1, daa_score: work.set.original_deadline_daa, ..point };
    for (previous, position) in [(None, 0u16), (Some(&prior), 1)] {
        let actual = allocated_ms + u64::from(position) * width + 17;
        work.set.original_deadline_ms = actual + width;
        let schedule = |p, now| admission::scheduled_position(&state, &work, ReviewRoleV1::G14, previous, p, now);
        assert_eq!(schedule(next, actual).unwrap(), Some(position));
        assert_eq!(schedule(next, actual + 1).unwrap(), None);
        assert_eq!(schedule(PalwBlockContextV2 { daa_score: next.daa_score + 1, ..next }, actual).unwrap(), None);
        assert_eq!(schedule(next, u64::MAX).unwrap(), None);
    }
}

#[test]
fn active_review_slot_closes_on_expiry_fault_or_approval_and_reopens_on_rollback() {
    let active = |ms, daa, approved, fault| validation::review_is_live(ms, 150, daa, 30, approved, fault);
    assert!(active(149, 30, false, false));
    assert!(!active(150, 30, false, false));
    assert!(!active(149, 31, false, false));
    assert!(!active(149, 30, true, false));
    assert!(!active(149, 30, false, true));
    assert!(active(149, 30, false, false));
}

#[test]
fn stale_replay_cannot_suppress_the_current_worker_after_reorg() {
    let (route, saved) = signed_review_route();
    let claim = saved.receipt.claim;
    let role = ReviewRoleV1::GateC;
    let k = (TABLE, role_key(REPLAY, claim, role));
    let old: ReplayRecord = borsh::from_slice(&route.aux[&k]).unwrap();
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    for changed in [
        ReplayRecord { lease: h(871), ..old.clone() },
        ReplayRecord { allocation: saved.receipt.allocations[0], ..old.clone() },
        ReplayRecord { accepted_ms: 399, ..old.clone() },
        ReplayRecord { accepted_ms: 1_400, ..old.clone() },
        ReplayRecord { accepted_ms: 100_000, ..old.clone() },
    ] {
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&changed).unwrap());
        assert!(state.minimal_review_signed_approval(claim, role).is_err());
    }
    state.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&old).unwrap());
    assert_eq!(state.minimal_review_signed_approval(claim, role).unwrap(), Some(old.signed));
}

#[test]
fn pending_material_or_refutation_holds_only_its_original_review_until_undo() {
    use super::super::qf1_terminal_court as court;
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(empty_route());
    let claim = install_slot_fixture(&mut state, h(880), h(881));
    let status = (court::TABLE, court::key(b'O', claim.as_byte_slice()));
    // CourtStatus has the wire shape (pending: u32, refuted: bool).
    for raw in [borsh::to_vec(&(1u32, false)).unwrap(), borsh::to_vec(&(0u32, true)).unwrap(), vec![255]] {
        state.kernel_route.as_mut().unwrap().aux.insert(status.clone(), raw);
        assert!(state.minimal_replay_on_hold(claim).unwrap());
        assert!(!state.minimal_replay_on_hold(h(882)).unwrap());
        assert_eq!(state.minimal_pending_reviews_after(None, 2).unwrap().len(), 1);
        state.kernel_route.as_mut().unwrap().aux.remove(&status);
        assert!(!state.minimal_replay_on_hold(claim).unwrap());
    }
}

#[test]
fn replayed_assignment_signature_and_approval_require_the_same_open_parent() {
    use super::super::qf1_terminal_court as court;
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(empty_route());
    let claim = install_slot_fixture(&mut state, h(890), h(891));
    let status = (court::TABLE, court::key(b'O', claim.as_byte_slice()));
    let active = (TABLE, key(ACTIVE, claim));
    for k in [role_key(CURRENT, claim, ReviewRoleV1::G14), role_key(REPLAY, claim, ReviewRoleV1::GateC), key(APPROVED, claim)] {
        // The parent guard only reads keys. Wire and signature verification
        // are independent, mandatory checks of the actual delta contents.
        let delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 { block: h(892), blue_score: 12, daa_score: 12, subsidy: 0 },
            entries: vec![PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(vec![]) }],
        };
        validation::check_parent(&state, &delta).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(status.clone(), borsh::to_vec(&(1u32, false)).unwrap());
        assert!(validation::check_parent(&state, &delta).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&status);
        let slot = state.kernel_route.as_mut().unwrap().aux.remove(&active).unwrap();
        assert!(validation::check_parent(&state, &delta).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(active.clone(), slot);
        validation::check_parent(&state, &delta).unwrap();
    }
}
