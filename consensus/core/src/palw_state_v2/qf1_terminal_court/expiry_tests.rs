//! Component regression through the ordinary expiry writer and native delta
//! replay. The seeded due rows model accepted contracts; they do not establish
//! a natural Original, a Final, or a four-node acceptance result.
use super::*;
use crate::palw_bond_budget_v1::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn fixture() -> (PalwStateParamsV2, PalwChainStateV2, [Hash64; 2], [Hash64; 2]) {
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let policy = PalwBondBudgetPolicyV1 {
        version: PALW_BOND_BUDGET_POLICY_VERSION_V2,
        // V2 requires the canonical ECON window; award expiry below stays 31/41.
        window_daa: 300,
        capital_unit_sompi: 1_000,
        rho: 1,
        claims_per_unit: 2,
        block_units_per_unit: 2 * PALW_BUDGET_BLOCK_UNIT_V1,
        reward_per_unit_sompi: 2_000,
        final_weight_per_unit: 1_000,
        max_open_claims_per_bond: 1_000,
        slice_rights_by_rho: false,
        round_rights: PalwRoundRightsPolicyV1::CountAgainstBlocks,
        liability_hold_daa: PALW_BOND_BUDGET_LIABILITY_HOLD_INTERIM_DAA_V1,
        export_cap_permille: PALW_BOND_BUDGET_EXPORT_CAP_MAX_PERMILLE_V1,
        weight_value: PalwWeightValuePolicyV1::Unknown,
        hold: None,
    };
    policy.validate().unwrap();
    let mut budget = PalwBondBudgetStateV1::new(0, &policy);
    let claims = [h(10), h(11)];
    let reservations = [h(20), h(21)];
    let owner = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(30), 0));
    let mut journal = Vec::new();
    let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(40), h(41)),
        None,
        Default::default(),
    );
    for i in 0..2 {
        let expires_at = 31 + i as u64 * 10;
        let origin = if i == 0 {
            PalwBudgetOriginV1::FastExecBound {
                close: h(50),
                slot: 0,
                expires_at,
                offer: h(51),
                offer_accepted_daa: 21,
                source_anchor: h(52),
            }
        } else {
            PalwBudgetOriginV1::Moe2ExecBound { close: h(50), slot: 1, expires_at }
        };
        let ask = PalwBudgetAskV1 { block_units: PALW_BUDGET_BLOCK_UNIT_V1, reward_sompi: 100, final_weight: 0, liability_sompi: 0 };
        let reserved = budget.reserve_claim_v1(&policy, 1_000, reservations[i], owner, None, 21, ask, origin, &mut journal).unwrap();
        assert_eq!(reserved.reward_sompi, 100);
        route
            .aux
            .insert((TABLE, public_key(DEFERRED_AWARD_WINDOW, claims[i])), borsh::to_vec(&(reservations[i], expires_at)).unwrap());
        route.aux.insert((TABLE, deferred_award_due_key(expires_at, claims[i])), borsh::to_vec(&reservations[i]).unwrap());
    }
    budget.check_consistency().unwrap();
    let mut state = PalwChainStateV2::genesis();
    state.bond_budget = Some(budget);
    state.kernel_route = Some(route);
    (params, state, claims, reservations)
}

#[test]
fn zero_issuance_expiry_returns_reservation_and_records_disposition_in_one_replayable_delta() {
    let (params, parent, claims, reservations) = fixture();
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    // C=0 creates no monetary source or Award. Its original signed due index
    // disposes of the unused reservation, without manufacturing consumption.
    expire_deferred_awards(&mut builder, 30).unwrap();
    assert_eq!(builder.state, parent);
    assert!(builder.entries.is_empty());
    expire_deferred_awards(&mut builder, 31).unwrap();
    let closed = builder.state.bond_budget.as_ref().unwrap().claim_row(&reservations[0]).unwrap();
    assert_eq!((closed.live, closed.open, closed.reserved.reward_sompi), (false, false, 0));
    assert_eq!(closed.consumed, PalwBudgetVectorV1::ZERO);
    assert_eq!(builder.state.qf1_expired_award(claims[0]), Some((reservations[0], 31, 100)));
    assert_eq!(builder.state.qf1_expired_award(claims[1]), None);
    assert_eq!(
        builder.state.bond_budget.as_ref().unwrap().claim_row(&reservations[1]),
        parent.bond_budget.as_ref().unwrap().claim_row(&reservations[1])
    );
    for claim in claims {
        assert!(builder.state.moe3_award_receipt(claim).is_none());
        assert!(builder.state.moe3_issued_funding(claim).is_none());
    }
    assert!(builder.state.kernel_route.as_ref().unwrap().aux.get(&(TABLE, deferred_award_due_key(31, claims[0]))).is_none());
    assert!(builder.entries.iter().any(|entry| matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { table, key, old: None, new: Some(_) }
        if *table == TABLE && *key == public_key(DEFERRED_AWARD_EXPIRED, claims[0]))));
    assert!(builder.entries.iter().any(|entry| matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { table, key, old: Some(_), new: None }
        if *table == TABLE && *key == deferred_award_due_key(31, claims[0]))));
    let after = builder.state.clone();
    let writes = builder.entries.len();
    expire_deferred_awards(&mut builder, 31).unwrap();
    assert_eq!(builder.entries.len(), writes);
    assert_eq!(builder.state, after);
    after.bond_budget.as_ref().unwrap().check_consistency().unwrap();
    let point = PalwBlockContextV2 { block: h(61), daa_score: 31, blue_score: 31, subsidy: 0 };
    let delta = PalwStateDeltaV2 { point, entries: builder.entries.clone() };
    let bytes = borsh::to_vec(&delta).unwrap();
    let decoded: PalwStateDeltaV2 = borsh::from_slice(&bytes).unwrap();
    let mut replay = parent.clone();
    for entry in &decoded.entries {
        apply_delta_entry(&mut replay, entry, false).unwrap();
    }
    assert_eq!(replay, after);
    for entry in decoded.entries.iter().rev() {
        apply_delta_entry(&mut replay, entry, true).unwrap();
    }
    assert_eq!(replay, parent);
    let mut resumed = TransitionBuilder::new(&after, &params, false, false, false, false, &extras);
    expire_deferred_awards(&mut resumed, 41).unwrap();
    assert_eq!(resumed.state.qf1_expired_award(claims[0]), Some((reservations[0], 31, 100)));
    assert_eq!(resumed.state.qf1_expired_award(claims[1]), Some((reservations[1], 41, 100)));
}

#[test]
fn expiry_rejects_a_different_owner_before_releasing_any_budget() {
    let (params, mut parent, claims, _) = fixture();
    parent
        .kernel_route
        .as_mut()
        .unwrap()
        .aux
        .insert((TABLE, public_key(DEFERRED_AWARD_WINDOW, claims[0])), borsh::to_vec(&(h(90), 31u64)).unwrap());
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    assert!(expire_deferred_awards(&mut builder, 31).is_err());
    assert!(builder.entries.is_empty());
    assert_eq!(builder.state, parent);
}
