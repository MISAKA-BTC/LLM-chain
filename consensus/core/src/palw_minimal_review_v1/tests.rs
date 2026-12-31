use super::*;
use libcrux_ml_dsa::ml_dsa_87;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 }
}
fn allocations(set: &MinimalCandidateSetV1) -> [MinimalAllocationV1; 2] {
    std::array::from_fn(|i| {
        let role = if i == 0 { ReviewRoleV1::G14 } else { ReviewRoleV1::GateC };
        let random = MinimalRandomnessV1 {
            version: VERSION,
            role,
            candidate_set: set.id(),
            round: h(160 + i as u64),
            certificate: h(170 + i as u64),
            commitment: h(180 + i as u64),
            seed: [i as u8 + 1; 32],
            accepted: point(12),
        };
        MinimalAllocationV1 {
            version: VERSION,
            claim: set.source.claim,
            original_admission: set.source.original_admission,
            role,
            candidate_set: set.id(),
            randomness: random,
            ordered_candidates: candidate_order(set, &random, None).unwrap(),
            position: 0,
            original_deadline_ms: set.original_deadline_ms,
            original_deadline_daa: set.original_deadline_daa,
            accepted: point(13),
            liability_lot: i as u64,
            responsibility_source: set.candidates[i].responsibility_source,
        }
    })
}
pub(super) fn fixture(keys: [[u8; 2592]; 2]) -> (MinimalCandidateSetV1, [MinimalAllocationV1; 2], VerifiedCanonicalJobWorkV1) {
    // The token runs the actual strict TIR meter. Only the native model/Original
    // authorization in this fixture is test-only, never a production issuer.
    let (source, checked) = crate::palw_canonical_ccu_v1::test_work();
    let policy = MinimalReviewPolicyV1 {
        version: VERSION,
        clock_policy: h(71),
        operator_boundary_policy: operator::boundary_policy_id(),
        candidate_rules: hash_order_rule_id(),
        max_candidates: 4,
        max_active_reviews: 2,
        max_registered_operators: 8,
        max_operator_registrations: 16,
        randomness: crate::palw_minimal_randomness_v1::ReviewRandomnessPolicyV1 {
            version: 2,
            exchange_end_ms: 10,
            complaints_end_ms: 20,
            reveals_end_ms: 30,
            consistent_end_ms: 40,
            ready_end_ms: 50,
            freeze_end_ms: 60,
            release_end_ms: 70,
            certificate_end_ms: 80,
        },
        supply: supply::MinimalSupplyPolicyV1 {
            version: 2,
            probe_rule: supply::probe_rule_id(),
            probes_per_tree: 1,
            startup_timeout_ms: 10_000,
            max_probe_bytes: 100_000,
            max_probe_fee_sompi: 1_000,
            max_simultaneous_probes: 1,
        },
        max_replacements: 1,
        response_timeout_ms: 1_000,
        role_liability_sompi: [100; 2],
        role_fee_cap_sompi: [10; 2],
        replacement_fee_cap_sompi: [10; 2],
        max_retained_bytes: 100_000,
    };
    let candidates = (0..2)
        .map(|i| MinimalCandidateV1 {
            panel_id: h(100 + i as u64),
            operator_id: h(110 + i as u64),
            control_group: h(120 + i as u64),
            signing_key: keys[i],
            payout_payload: h(150 + i as u64),
            model: source.model,
            execution_contract: source.execution_contract,
            ability_commitment: h(130 + i as u64),
            responsibility_source: PalwBondKeyV2(crate::tx::TransactionOutpoint { transaction_id: h(140 + i as u64), index: 0 }),
            role_mask: 1 << i,
            liability_sompi: [100; 2],
            fee_cap_sompi: [10; 2],
        })
        .collect::<Vec<_>>();
    let mut set = MinimalCandidateSetV1 {
        version: VERSION,
        source: SelectedMinimalWorkV1 {
            version: VERSION,
            network: source.network,
            profile: source.profile,
            original_admission: h(2),
            claim: source.claim,
            original_block: source.original_block,
            registration_id: source.registration_id,
            model: source.model,
            review_policy: policy.id(),
            review_candidates: h(6),
            work_key: source.work_key,
            execution_contract: source.execution_contract,
            four_roots: source.four_roots,
            result_commitment: h(12),
            miner_operator: h(13),
            work: checked.binding(),
            accepted: PalwBlockContextV2 { block: source.original_block, ..point(10) },
        },
        policy,
        frozen_at: point(11),
        original_deadline_ms: 100_000,
        original_deadline_daa: 100,
        miner_control_group: h(14),
        candidates,
    };
    set.source.review_candidates = set.commitment();
    set.validate().unwrap();
    let a = allocations(&set);
    (set, a, checked)
}
pub(super) fn approval(set: &MinimalCandidateSetV1, a: &MinimalAllocationV1) -> MinimalReplayApprovalV1 {
    let s = &set.source;
    let c = set.candidates.iter().find(|c| Some(c.panel_id) == a.selected()).unwrap();
    MinimalReplayApprovalV1 {
        version: VERSION,
        network: s.network,
        registration_id: s.registration_id,
        model: s.model,
        work: s.work,
        profile: s.profile,
        original_admission: s.original_admission,
        claim: s.claim,
        original_block: s.original_block,
        work_key: s.work_key,
        execution_contract: s.execution_contract,
        four_roots: s.four_roots,
        result_commitment: s.result_commitment,
        role: a.role,
        allocation: a.id(),
        panel_id: c.panel_id,
        operator_id: c.operator_id,
        selected_position: a.position,
        verdict: ReplayVerdictV1::Matches,
    }
}
#[test]
fn two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu() {
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([201 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (set, a, checked) = fixture(keys);
    let sign = |i: usize, row: MinimalReplayApprovalV1, domain: &[u8]| {
        let mut wire = approval_message(&row);
        let sig = ml_dsa_87::sign(&actors[i].signing_key, &wire, domain, [0; 32]).unwrap();
        wire.extend_from_slice(sig.as_slice());
        wire
    };
    let rows = std::array::from_fn::<_, 2, _>(|i| approval(&set, &a[i]));
    let signed: [Vec<u8>; 2] = std::array::from_fn(|i| sign(i, rows[i], rows[i].role.domain()));
    let result = calculate_provisional_approval(&set, &a, [&signed[0], &signed[1]], point(14), 20_000, &checked).unwrap();
    assert_eq!(result.work, checked.binding());
    assert_eq!(result.approval_ids, [rows[0].id(), rows[1].id()]);
    assert_eq!(result.operators, [set.source.miner_operator, set.candidates[0].operator_id, set.candidates[1].operator_id]);
    assert!(calculate_provisional_approval(&set, &a, [&signed[0], &signed[0]], point(14), 20_000, &checked).is_err());
    let wrong_domain = sign(1, rows[1], ReviewRoleV1::G14.domain());
    assert!(calculate_provisional_approval(&set, &a, [&signed[0], &wrong_domain], point(14), 20_000, &checked).is_err());
    for altered in [
        MinimalReplayApprovalV1 { work_key: h(900), ..rows[1] },
        MinimalReplayApprovalV1 { network: h(902), ..rows[1] },
        MinimalReplayApprovalV1 { registration_id: h(903), ..rows[1] },
        MinimalReplayApprovalV1 { model: h(904), ..rows[1] },
        MinimalReplayApprovalV1 { verdict: ReplayVerdictV1::Mismatch, ..rows[1] },
        MinimalReplayApprovalV1 { four_roots: [h(901); 4], ..rows[1] },
        MinimalReplayApprovalV1 { operator_id: rows[0].operator_id, ..rows[1] },
        MinimalReplayApprovalV1 { selected_position: 1, ..rows[1] },
    ] {
        let bytes = sign(1, altered, ReviewRoleV1::GateC.domain());
        assert!(calculate_provisional_approval(&set, &a, [&signed[0], &bytes], point(14), 20_000, &checked).is_err());
    }
    // Each role must report the exact value. Neither a minimum/maximum nor an
    // average nor the other role's correct value can rescue a mismatch.
    for i in 0..2 {
        for ccu in [checked.binding().ccu - 1, checked.binding().ccu + 1] {
            let row = MinimalReplayApprovalV1 { work: WorkAccountingBindingV1 { ccu, ..rows[i].work }, ..rows[i] };
            let bytes = sign(i, row, row.role.domain());
            let pair = if i == 0 { [bytes.as_slice(), signed[1].as_slice()] } else { [signed[0].as_slice(), bytes.as_slice()] };
            assert!(calculate_provisional_approval(&set, &a, pair, point(14), 20_000, &checked).is_err());
        }
    }
    assert!(calculate_provisional_approval(&set, &a, [&signed[0], &signed[1]], point(14), 100_000, &checked).is_err());
}
#[test]
fn matching_false_original_and_both_replays_do_not_override_node_meter_or_source() {
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([211 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (set, _, checked) = fixture(keys);
    let work = checked.binding();
    for changed in [
        WorkAccountingBindingV1 { ccu: work.ccu + 1, job_max: work.job_max + 1, ..work },
        WorkAccountingBindingV1 { facts: h(950), ..work },
        WorkAccountingBindingV1 { meter: h(951), ..work },
        WorkAccountingBindingV1 { model_version: h(952), ..work },
        WorkAccountingBindingV1 { work_profile: h(953), ..work },
    ] {
        let mut false_set = set.clone();
        false_set.source.work = changed;
        let a = allocations(&false_set);
        let signed: [Vec<u8>; 2] = std::array::from_fn(|i| {
            let row = approval(&false_set, &a[i]);
            let mut wire = approval_message(&row);
            let sig = ml_dsa_87::sign(&actors[i].signing_key, &wire, row.role.domain(), [0; 32]).unwrap();
            wire.extend_from_slice(sig.as_slice());
            wire
        });
        assert!(calculate_provisional_approval(&false_set, &a, [&signed[0], &signed[1]], point(14), 20_000, &checked).is_err());
    }
    // An equal arithmetic total is not authority for another accepted Claim.
    let mut other = set.clone();
    other.source.claim = h(960);
    let a = allocations(&other);
    assert_eq!(other.source.work, checked.binding());
    assert_ne!(other.source.accounting_source().id(), checked.source_scope());
    assert!(calculate_provisional_approval(&other, &a, [&[], &[]], point(14), 20_000, &checked).is_err());
}
#[test]
fn candidate_order_is_frozen_before_randomness_and_ignores_carriage_identifiers() {
    let (mut set, a, _) = fixture([[1; 2592], [2; 2592]]);
    let mut third = set.candidates[1].clone();
    third.panel_id = h(102);
    third.operator_id = h(112);
    third.control_group = h(122);
    third.signing_key = [3; 2592];
    third.payout_payload = h(152);
    third.responsibility_source = PalwBondKeyV2(crate::tx::TransactionOutpoint { transaction_id: h(142), index: 0 });
    set.candidates.push(third);
    for candidate in &mut set.candidates {
        candidate.role_mask = 3;
    }
    set.source.review_candidates = set.commitment();
    let random = MinimalRandomnessV1 { candidate_set: set.id(), ..a[0].randomness };
    let expected = candidate_order(&set, &random, None).unwrap();
    assert_eq!(expected.len(), 3);
    for n in 0..32 {
        let changed = MinimalRandomnessV1 { certificate: h(900 + n), commitment: h(1000 + n), accepted: point(30 + n), ..random };
        assert_eq!(candidate_order(&set, &changed, None).unwrap(), expected);
    }
    assert!(candidate_order(&set, &MinimalRandomnessV1 { accepted: set.frozen_at, ..random }, None).is_err());
    let mut aliased = set.clone();
    aliased.candidates[1].control_group = aliased.candidates[0].control_group;
    aliased.source.review_candidates = aliased.commitment();
    assert!(aliased.validate().is_err());
}
#[test]
fn replacement_never_changes_work_randomness_candidate_order_or_original_deadlines() {
    let (set, mut a, _) = fixture([[1; 2592], [2; 2592]]);
    let prior = &mut a[0];
    prior.ordered_candidates.push(h(400));
    let mut next = prior.clone();
    next.position = 1;
    next.accepted = point(14);
    next.liability_lot = 77;
    next.responsibility_source = PalwBondKeyV2(crate::tx::TransactionOutpoint { transaction_id: h(401), index: 0 });
    check_replacement_scope(&set.policy, prior, &next).unwrap();
    let mut extended = next.clone();
    extended.original_deadline_ms += 1;
    assert!(check_replacement_scope(&set.policy, prior, &extended).is_err());
    let mut rerolled = next.clone();
    rerolled.randomness.seed[0] ^= 1;
    assert!(check_replacement_scope(&set.policy, prior, &rerolled).is_err());
    let mut reselected = next.clone();
    reselected.original_admission = h(402);
    assert!(check_replacement_scope(&set.policy, prior, &reselected).is_err());
    let mut exhausted = next.clone();
    exhausted.position = 2;
    assert!(check_replacement_scope(&set.policy, prior, &exhausted).is_err());
}

#[test]
fn independent_gate_c_order_excludes_the_selected_g14_control_group() {
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([221 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (mut set, mut a, checked) = fixture(keys);
    for candidate in &mut set.candidates {
        candidate.role_mask = 3;
    }
    set.source.review_candidates = set.commitment();
    for allocation in &mut a {
        allocation.candidate_set = set.id();
        allocation.randomness.candidate_set = set.id();
    }
    a[0].ordered_candidates = candidate_order(&set, &a[0].randomness, None).unwrap();
    let g14 = set.candidates.iter().find(|c| Some(c.panel_id) == a[0].selected()).unwrap();
    a[0].responsibility_source = g14.responsibility_source;
    let unexcluded = candidate_order(&set, &a[1].randomness, None).unwrap();
    a[1].ordered_candidates = candidate_order(&set, &a[1].randomness, Some(g14.control_group)).unwrap();
    assert_eq!(unexcluded.len(), 2);
    assert_eq!(a[1].ordered_candidates.len(), 1);
    assert!(!a[1].ordered_candidates.contains(&g14.panel_id));
    a[1].responsibility_source = set.candidates.iter().find(|c| Some(c.panel_id) == a[1].selected()).unwrap().responsibility_source;
    let sign = |allocation: &MinimalAllocationV1| {
        let row = approval(&set, allocation);
        let index = set.candidates.iter().position(|c| c.panel_id == row.panel_id).unwrap();
        let mut wire = approval_message(&row);
        wire.extend_from_slice(ml_dsa_87::sign(&actors[index].signing_key, &wire, row.role.domain(), [0; 32]).unwrap().as_slice());
        wire
    };
    let signed = [sign(&a[0]), sign(&a[1])];
    calculate_provisional_approval(&set, &a, [&signed[0], &signed[1]], point(14), 20_000, &checked).unwrap();
    let mut incompatible = a.clone();
    incompatible[1].ordered_candidates = unexcluded;
    let gate_c = set.candidates.iter().find(|c| Some(c.panel_id) == incompatible[1].selected()).unwrap();
    incompatible[1].responsibility_source = gate_c.responsibility_source;
    let changed = sign(&incompatible[1]);
    assert!(calculate_provisional_approval(&set, &incompatible, [&signed[0], &changed], point(14), 20_000, &checked).is_err());
}

#[test]
fn candidate_aliases_cannot_share_a_signing_key_under_different_operator_labels() {
    let (mut set, _, _) = fixture([[1; 2592], [2; 2592]]);
    assert_ne!(set.candidates[0].operator_id, set.candidates[1].operator_id);
    assert_ne!(set.candidates[0].control_group, set.candidates[1].control_group);
    set.candidates[1].signing_key = set.candidates[0].signing_key;
    set.source.review_candidates = set.commitment();
    assert!(set.validate().is_err());
}

fn native_candidate_snapshot() -> MinimalCandidateSnapshotV1 {
    let (mut set, _, _) = fixture([[1; 2592], [2; 2592]]);
    for candidate in &mut set.candidates {
        candidate.role_mask = 3;
    }
    MinimalCandidateSnapshotV1 {
        version: VERSION,
        network: set.source.network,
        profile: set.source.profile,
        lease: h(400),
        job_scope: h(401),
        miner_signing_key: [7; 2592],
        miner_owner_key: [8; 2592],
        model: set.source.model,
        execution_contract: set.source.execution_contract,
        policy: set.policy,
        parent: point(5),
        miner_bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(402), 0)),
        miner_operator: set.source.miner_operator,
        miner_control_group: set.miner_control_group,
        original_deadline_ms: set.original_deadline_ms,
        original_deadline_daa: set.original_deadline_daa,
        candidates: set.candidates,
    }
}
#[test]
fn native_snapshot_rejects_direct_miner_and_delegated_owner_key_aliases() {
    let snapshot = native_candidate_snapshot();
    snapshot.validate().unwrap();
    for key in [snapshot.miner_signing_key, snapshot.miner_owner_key, snapshot.candidates[1].signing_key] {
        let mut alias = snapshot.clone();
        alias.candidates[0].signing_key = key;
        assert!(alias.validate().is_err());
    }
    let mut underfunded = snapshot.clone();
    underfunded.policy.replacement_fee_cap_sompi = [11; 2];
    assert!(underfunded.validate().is_err());
    for c in &mut underfunded.candidates {
        c.fee_cap_sompi = [11; 2];
    }
    underfunded.validate().unwrap();
}
#[test]
fn snapshot_commitment_fixes_parent_payout_owner_and_execution_contract() {
    let snapshot = native_candidate_snapshot();
    let id = snapshot.id();
    let mut changed = snapshot.clone();
    changed.parent = point(6);
    assert_ne!(id, changed.id());
    changed = snapshot.clone();
    changed.miner_owner_key = [9; 2592];
    assert_ne!(id, changed.id());
    changed = snapshot.clone();
    changed.candidates[0].payout_payload = h(777);
    assert_ne!(id, changed.id());
    changed = snapshot.clone();
    changed.execution_contract = h(778);
    assert_ne!(id, changed.id());
    assert!(changed.validate().is_err());
    changed = snapshot.clone();
    changed.original_deadline_ms += 1;
    assert_ne!(id, changed.id());
    let bytes = borsh::to_vec(&snapshot).unwrap();
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    let mut reader = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
    MinimalCandidateSnapshotV1::scan_native_wire_v1(&mut reader).unwrap();
    assert_eq!(reader.remaining(), 0);
}
