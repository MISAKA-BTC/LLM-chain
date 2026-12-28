use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::tx::TransactionOutpoint;

#[test]
fn producer_finder40_live_verdict_named_award_or_expiry_replays_once() {
    let h = Hash64::from_u64_word;
    let accused = PalwBondKeyV2(TransactionOutpoint::new(h(1), 0));
    let challenger = PalwBondKeyV2(TransactionOutpoint::new(h(2), 0));
    let claim = h(3);
    let id = palw_court_conviction_offence_id_v1(&accused.0, &claim);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_rcore_plus_mirrors(Some(0), 100, Vec::new())
        .with_reporter_share_v2_from_daa(Some(0));
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, ..Default::default() };
    let rule = Some(Finder40Fence { network_domain: h(4), responsibility_profile: h(5), activation_daa: 10 });
    for (accepted, alias, collected, expected) in [(9, false, 101, 49), (10, false, 101, 40), (10, true, 101, 40), (11, false, 2, 0)] {
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(4), h(6)), None, Default::default()));
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        for (bond, n) in [(accused, 1u8), (challenger, 2u8)] {
            b.write_bond(
                bond,
                Some(PalwBondStateV2 {
                    pubkey: vec![n],
                    operator_id: h(n.into()),
                    collateral: 100_000,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: if alias { h(1) } else { h(n.into()) },
                    capable_classes: Default::default(),
                }),
            )
            .unwrap();
        }
        bind_split(&mut b, PRODUCER40, claim, accepted, h(5), rule).unwrap();
        b.write_consumed_offence(
            id,
            Some(PalwConsumedOffenceV1 {
                kind: PalwOffenceKindV1::CourtConviction,
                accused: accused.0,
                amount: 200,
                collected,
                accepted_daa: 22,
                execution_root: Hash64::default(),
                claim_id: claim,
            }),
        )
        .unwrap();
        assert!(producer::collect_post_final(&mut b, claim, accused, h(88), challenger, 200, 22).is_err());
        let verdict = PalwConvictionBasisV1::CourtVerdict { challenger };
        assert_eq!(b.open_reporter_reward(22, id, 0, verdict).unwrap(), (expected > 0).then_some(expected));
        accounting::audit(&b.state, rule).unwrap();
        let new = accepted >= 10;
        let initial = b.state.bmr1_supply_totals().unwrap();
        if new {
            assert_eq!(
                (initial.recovered, initial.finder_reserved, initial.court_burn),
                (u128::from(collected), u128::from(expected), u128::from(collected - expected))
            );
            let mut missing = b.state.clone();
            let r = missing.kernel_route.as_mut().unwrap();
            r.aux.remove(&(TABLE, key(id)));
            r.aux.remove(&(TABLE, row(TOTALS, &[])));
            assert!(accounting::audit(&missing, rule).is_err());
        } else {
            assert_eq!(initial.recovered, 0);
        }
        assert!(b.open_reporter_reward(22, id, 0, verdict).is_err());
        if expected == 0 {
            continue;
        }
        let pending = *b.state.reward_pending(&id).unwrap();
        assert_eq!(pending.best.is_some(), !alias);
        check_two_lot_import(&b.state, id, rule);
        if new {
            // Rewriting both rows together must still agree with the
            // registered payee and the verdict's independence rule.
            let mut bad = b.state.clone();
            let mut payment = read::<Payment>(&bad, key(id)).unwrap().unwrap();
            payment.payload = Some(if alias { h(1) } else { h(99) });
            bad.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(id)), borsh::to_vec(&payment).unwrap());
            bad.reward_pending.get_mut(&id).unwrap().best = payment.winner();
            assert!(accounting::audit(&bad, rule).is_err());
        }
        let mut point = PalwBlockContextV2 { block: h(7), daa_score: pending.reveal_until, blue_score: 24, subsidy: 0 };
        sweep_reward_reveals(&mut b, &point).unwrap();
        let root = b.state.state_root();
        let from = b.entries.len();
        point.daa_score += 1;
        sweep_reward_reveals(&mut b, &point).unwrap();
        accounting::audit(&b.state, rule).unwrap();
        let totals = b.state.bmr1_supply_totals().unwrap();
        if new {
            let paid = if alias { 0 } else { expected };
            assert_eq!(settled_amount(&b.state, id).unwrap(), Some(paid));
            assert_eq!(
                (totals.finder_reserved, totals.finder_awarded, totals.court_burn),
                (0, u128::from(paid), u128::from(collected - paid))
            );
            assert!(finish(&mut b, id, expected, pending.best.map(|w| w.payload)).is_err());
            let mut duplicate = b.state.clone();
            let queue = crate::palw_vesting_v1::palw_reporter_payout_key_v1(&id);
            duplicate.pending_payouts.insert(queue, PalwPayoutV2 { payload: h(2), amount: expected });
            assert!(accounting::audit(&duplicate, rule).is_err());
            if let Some(winner) = pending.best {
                check_native_award(&b.state, id, winner, expected, point.daa_score, rule);
                let mut late = b.state.clone();
                late.bonds.get_mut(&challenger).unwrap().registered_daa = 23;
                assert!(accounting::audit(&late, rule).is_err());
                let mut historical = b.state.clone();
                historical.bonds.remove(&accused);
                historical.bonds.remove(&challenger);
                accounting::audit(&historical, rule).unwrap();
            }
        }
        let settled = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[from..]).unwrap()).unwrap();
        for entry in journal.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(root, b.state.state_root());
        accounting::audit(&b.state, rule).unwrap();
        for entry in &journal {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(settled, b.state.state_root());
        accounting::audit(&b.state, rule).unwrap();
    }
}

// Extend the live conviction fixture with the two source rows a post-Final
// collection retains. Totals and the authorized amount stay unchanged.
fn check_two_lot_import(original: &PalwChainStateV2, id: Hash64, rule: Option<Finder40Fence>) {
    use crate::palw_bmr1::{CourtCollection, Offence};
    let mut state = original.clone();
    let h = Hash64::from_u64_word;
    let record = state.consumed_offence(&id).unwrap();
    let funding = PalwBondKeyV2(record.accused);
    let owner = state.bond(&funding).unwrap().operator_id;
    let reserve = state.reward_pending(&id).unwrap().amount;
    let c = CourtCollection {
        claim: record.claim_id,
        funding,
        lot_index: 1,
        lot_sequence: 0,
        offence: Offence {
            model: h(93),
            defendant: owner,
            purpose: Purpose::Mining,
            ceiling: record.amount,
            collected: record.collected,
            plan: h(94),
        },
        finder_allocation: reserve,
        initial_burn: record.collected - reserve,
    };
    let collection = (TABLE, producer::collection_key(id));
    let pair = (TABLE, [producer::LOT_PAIR_PREFIX, id.as_byte_slice()].concat());
    let rows = &mut state.kernel_route.as_mut().unwrap().aux;
    rows.insert(collection.clone(), borsh::to_vec(&c).unwrap());
    rows.insert(pair.clone(), borsh::to_vec(&((1u64, 0u64, 60u64), (2u64, 0u64, 41u64))).unwrap());
    rows.insert((TABLE, source_key(funding)), borsh::to_vec(&Source { funding, owner, reserved: 0, sequence: 2 }).unwrap());
    for index in [1, 2] {
        let lot = Lot {
            funding,
            owner,
            index,
            model: c.offence.model,
            purpose: Purpose::Mining,
            remaining: 0,
            liability_until: None,
            held: false,
            sequence: 1,
        };
        rows.insert((TABLE, lot_key(funding, index)), borsh::to_vec(&lot).unwrap());
    }
    accounting::audit(&state, rule).unwrap();
    let mut bad = state.clone();
    bad.consumed_offences.remove(&id);
    assert!(accounting::audit(&bad, rule).is_err());
    let mut bad = state.clone();
    bad.kernel_route.as_mut().unwrap().aux.remove(&collection);
    assert!(accounting::audit(&bad, rule).is_err());
    let mut bad = state.clone();
    bad.reward_pending.get_mut(&id).unwrap().amount += 1;
    assert!(accounting::audit(&bad, rule).is_err());
    let mut bad = state.clone();
    bad.reward_pending.get_mut(&id).unwrap().reveal_until = 21;
    assert!(accounting::audit(&bad, rule).is_err());
    if state.reward_pending(&id).unwrap().best.is_some() {
        let mut bad = state.clone();
        bad.reward_pending.get_mut(&id).unwrap().best.as_mut().unwrap().payload = h(99);
        assert!(accounting::audit(&bad, rule).is_err());
    }
    for second in [(1u64, 0u64, 41u64), (2, 1, 41), (2, 0, 42)] {
        let mut bad = state.clone();
        bad.kernel_route.as_mut().unwrap().aux.insert(pair.clone(), borsh::to_vec(&((1u64, 0u64, 60u64), second)).unwrap());
        assert!(accounting::audit(&bad, rule).is_err());
    }
}

fn check_native_award(
    original: &PalwChainStateV2,
    id: Hash64,
    winner: PalwRewardWinnerV1,
    amount: u64,
    now: u64,
    rule: Option<Finder40Fence>,
) {
    use crate::palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwReporterIncomeBindingV1};
    use crate::palw_state_v2::palw_bond_budget_fold_v1::native_reporter_binding_id_v1;
    let award = native_reporter_binding_id_v1(id);
    let mut state = original.clone();
    let cash = state.reporter_rewards.remove(&id).unwrap();
    let mut budget = PalwBondBudgetStateV1::new(0, &PalwBondBudgetPolicyV1::unapproved_probe_v1());
    let mut journal = Vec::new();
    budget
        .bind_reporter_income_v1(
            award,
            PalwReporterIncomeBindingV1 {
                recipient: Some(winner.reporter),
                payload: winner.payload,
                maximum: amount,
                accepted_daa: state.consumed_offence(&id).unwrap().accepted_daa,
                awarded_daa: None,
                queue: None,
                paid_daa: None,
                historical_boundary: None,
            },
            &mut journal,
        )
        .unwrap();
    budget.stage_reporter_income_v1(award, winner.reporter, now, amount, &mut journal).unwrap();
    budget.mark_reporter_awarded_v1(award, now, &mut journal).unwrap();
    state.bond_budget = Some(budget);
    accounting::audit(&state, rule).unwrap();
    state.reporter_rewards.insert(id, cash);
    assert!(accounting::audit(&state, rule).is_err());
    state.reporter_rewards.remove(&id);
    state.bond_budget.as_mut().unwrap().reporter_income.get_mut(&award).unwrap().maximum += 1;
    assert!(accounting::audit(&state, rule).is_err());
}
