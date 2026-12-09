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
            replacement_count:0,excluded_allocation:None,accepted_ms:13_000,response_end_ms:30_000,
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
        operator_boundary_policy: h(72),
        candidate_rules: hash_order_rule_id(),
        max_candidates: 4,
        max_active_reviews: 2,
        max_replacements: 1,
        candidate_enrollment_ms:1_000,
        response_timeout_ms: 1_000,
        role_liability_sompi: [100; 2],
        role_fee_cap_sompi: [10; 2],
        replacement_fee_cap_sompi: [10; 2],
        max_retained_bytes: 100_000,
    };
    let candidates = (0..2)
        .map(|i| MinimalCandidateV1 {
            panel_id: h(100 + i as u64),
            declaration_id:h(200+i as u64),bond_owner:h(210+i as u64),payout:h(220+i as u64),
            operator_id: h(110 + i as u64),
            control_group: h(120 + i as u64),
            signing_key: keys[i],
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
            review_terms:MinimalReviewTermsV1{miner_declaration:h(15),deadline_ms:100_000,deadline_daa:100},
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
        miner_bond_owner:h(16),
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
        declaration_id:c.declaration_id,bond_owner:c.bond_owner,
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
fn miner_ccu_domain_is_separate_and_exact_node_work_is_required() {
    use super::miner::*;
    let actor = ml_dsa_87::generate_key_pair([231; 32]);
    let key = actor.verification_key.as_slice().try_into().unwrap();
    let (set, _, checked) = fixture([key, [2; 2592]]);
    let s = set.source;
    let row = MinimalMinerWorkV1 {
        version: VERSION,
        network: s.network,
        profile: s.profile,
        registration_id: s.registration_id,
        claim: s.claim,
        work_key: s.work_key,
        execution_contract: s.execution_contract,
        model: s.model,
        four_roots: s.four_roots,
        result_commitment: s.result_commitment,
        miner_operator: s.miner_operator,
        review:s.review_terms,
        work: s.work,
    };
    let sign = |row: MinimalMinerWorkV1, domain: &[u8]| {
        let mut wire = miner_work_message(&row);
        let signature = ml_dsa_87::sign(&actor.signing_key, &wire, domain, [0; 32]).unwrap();
        wire.extend_from_slice(signature.as_slice());
        wire
    };
    let parsed = verify_miner_work(&sign(row, MINER_WORK_DOMAIN), &key).unwrap();
    parsed.check_node_work(&checked).unwrap();
    assert!(parsed.matches_source(&s));
    assert!(verify_miner_work(&sign(row, ReviewRoleV1::G14.domain()), &key).is_err());
    let wrong = MinimalMinerWorkV1 { work: WorkAccountingBindingV1 { ccu: s.work.ccu + 1, ..s.work }, ..row };
    let parsed = verify_miner_work(&sign(wrong, MINER_WORK_DOMAIN), &key).unwrap();
    assert!(parsed.check_node_work(&checked).is_err());
}
