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
            assert_eq!(
                (totals.finder_reserved, totals.finder_awarded, totals.court_burn),
                (0, u128::from(paid), u128::from(collected - paid))
            );
            assert!(finish(&mut b, id, expected, pending.best.map(|w| w.payload)).is_err());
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
