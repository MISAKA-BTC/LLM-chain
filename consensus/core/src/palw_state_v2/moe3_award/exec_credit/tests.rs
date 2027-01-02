use super::super::maturity_receipt::{DebitReceipt, debit_key, restore_tests::fixture};
use super::*;
use crate::palw_state_v2::exec_carrier::restore::check_snapshot;
use crate::palw_unified_carrier_and_eligibility_v1::schedule::{
    NativeRateClockPolicy, SchedulePolicy, allocation, meter::CarrierMeter,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

pub(in crate::palw_state_v2::moe3_award) fn policy(activation_daa: u64) -> SchedulePolicy {
    SchedulePolicy {
        carrier_meter: CarrierMeter::fixture(),
        rate_clock: NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 0 },
        history_blocks: 2,
        history_bytes_per_block: 8192,
        activation_daa,
        generation: 1,
        purpose_domain: h(71),
        allocation_policy: allocation::rank_pair_policy_id(),
        plan_anchor: h(72),
        max_plan_entries: 8,
        schedule_partition: crate::palw_tb1::stage_capacity::Resources([1, 1, 1, 1, 1, 1_048_576]),
        credit_lifetime_daa: 10,
        permit_lifetime_slots: 2,
        publication_lead_slots: 0,
        exec_slot_mask: 0x5555_5555_5555_5555,
        max_schedule_slots: 3,
        max_reservation_changes: 1,
        carrier_network: [1; 32],
        flow_cap: crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1::from_array([100_000; 10]),
    }
}

/// This is the existing authenticated-row custody fixture. It does not stand
/// in for signatures, GC2 admission or a live SCHEDULE publication.
fn parent_fixture() -> (PalwChainStateV2, Hash64, AwardReceipt, MaturityReceipt) {
    let (mut route, claim, _, award, funding, maturity) = fixture(true);
    for k in [row(b's', award.source.as_byte_slice()), row(b'w', award.work.as_byte_slice()), row(b'a', &funding.attempt)] {
        route.aux.insert((TABLE, k), borsh::to_vec(&claim).unwrap());
    }
    route.aux.insert((TABLE, key(b'z', award.model.as_byte_slice())), borsh::to_vec(&h(73)).unwrap());
    route.aux.insert((TABLE, [b"TB1WCLS1".as_slice(), maturity.close.as_byte_slice()].concat()), borsh::to_vec(&h(74)).unwrap());
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    state.classes.insert(
        award.model,
        PalwClassStateV2 {
            artifact_root: h(73),
            slash_value_per_pwu: 1,
            pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
            status: PalwClassStatusV2::Active,
            registered_daa: 0,
            registrant_bond: None,
            fused_attention: false,
        },
    );
    state.bonds.insert(
        award.miner,
        PalwBondStateV2 {
            pubkey: vec![1; 2592],
            operator_id: h(75),
            collateral: 100,
            slashed: 0,
            status: PalwBondStatusV2::Active,
            registered_daa: 0,
            payout_payload: h(76),
            capable_classes: [award.model].into_iter().collect(),
        },
    );
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(77), daa_score: 99, blue_score: 99, subsidy: 0 }));
    (state, claim, award, maturity)
}

fn state_params() -> PalwStateParamsV2 {
    PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap().with_fp_quanta(8, 64).unwrap()
}

fn install_maturity(builder: &mut TransitionBuilder<'_>, claim: Hash64, maturity: &MaturityReceipt) {
    builder.state.set_last_point_for_tests(Some(PalwBlockContextV2 {
        block: maturity.matured_at,
        daa_score: maturity.matured_daa,
        blue_score: 100,
        subsidy: 0,
    }));
    builder.write_kernel_row_encoded_v1(TABLE, &claim_key(MATURE, claim), Some(maturity)).unwrap();
    let service = DebitReceipt::new(
        0,
        claim,
        maturity,
        maturity.matured_at,
        maturity.matured_daa,
        maturity.funding_outpoint,
        maturity.funding_value,
        5,
    )
    .unwrap();
    builder.write_kernel_row_encoded_v1(TABLE, &debit_key(claim, 0), Some(&service)).unwrap();
}

fn issue(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    claim: Hash64,
    award: &AwardReceipt,
) -> Result<(), PalwStateV2Error> {
    let route = builder.state.kernel_route.as_ref().unwrap();
    let locked: LockedAward = route.aux_row(TABLE, &row(b'L', claim.as_byte_slice())).unwrap();
    let funding: IssuedFunding = route.aux_row(TABLE, &row(b'U', claim.as_byte_slice())).unwrap();
    let opening = custody_opening(route, claim, &locked, award, &funding).unwrap();
    issue_on_first_maturity(builder, parent, claim, award, &opening)
}

#[test]
fn first_maturity_uses_issuance_activation_and_never_backfills_or_renews() {
    let params = state_params();
    // The original award is at DAA 12. Its first maturity is at DAA 100.
    // An activation at 100 therefore issues without imposing a new award-date condition.
    for (schedule, expected) in
        [(None, None), (Some(policy(101)), None), (Some(policy(100)), Some(110)), (Some(policy(50)), Some(110))]
    {
        let (parent, claim, award, maturity) = parent_fixture();
        let original = parent.kernel_route.as_ref().unwrap();
        let protected: Vec<_> = [row(b'L', claim.as_byte_slice()), row(b'U', claim.as_byte_slice())]
            .into_iter()
            .map(|k| (k.clone(), original.aux.get(&(TABLE, k)).unwrap().clone()))
            .collect();
        let extras = PalwTransitionExtrasV1 { testnet_winner_contracts: true, exec_schedule_policy: schedule, ..Default::default() };
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        install_maturity(&mut builder, claim, &maturity);
        let before_issue = builder.entries.len();
        issue(&mut builder, &parent, claim, &award).unwrap();
        assert_eq!(builder.entries.len() - before_issue, usize::from(expected.is_some()));
        for _ in 0..3 {
            assert_eq!(
                builder.state.winner_exec_credit(award.work).map(|(_, owner, expiry)| (owner, expiry)),
                expected.map(|e| (claim, e))
            );
        }
        for (k, bytes) in &protected {
            assert_eq!(builder.state.kernel_route.as_ref().unwrap().aux.get(&(TABLE, k.clone())), Some(bytes));
        }
        check_snapshot(builder.state.kernel_route.as_ref().unwrap()).unwrap();

        // Later activation or market observation is not a first-maturity event.
        let retained = builder.state.clone();
        let later =
            PalwTransitionExtrasV1 { testnet_winner_contracts: true, exec_schedule_policy: Some(policy(100)), ..Default::default() };
        let mut retry = TransitionBuilder::new(&retained, &params, false, false, false, false, &later);
        retry.state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(78), daa_score: 150, blue_score: 101, subsidy: 0 }));
        issue(&mut retry, &retained, claim, &award).unwrap();
        assert!(retry.entries.is_empty());
        assert_eq!(retry.state.winner_exec_credit(award.work).map(|(_, _, expiry)| expiry), expected);
    }
}

#[test]
fn restored_deferred_credit_requires_the_exact_maturity_and_original_owners() {
    let params = state_params();
    let extras =
        PalwTransitionExtrasV1 { testnet_winner_contracts: true, exec_schedule_policy: Some(policy(100)), ..Default::default() };
    let (parent, claim, award, maturity) = parent_fixture();
    let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    install_maturity(&mut builder, claim, &maturity);
    issue(&mut builder, &parent, claim, &award).unwrap();
    let good = builder.state.kernel_route.as_ref().unwrap().clone();
    check_snapshot(&good).unwrap();
    let mut missing = good.clone();
    missing.aux.remove(&(TABLE, claim_key(MATURE, claim)));
    assert!(check_snapshot(&missing).is_err());
    for changed in [
        MaturityReceipt { award: h(900), ..maturity.clone() },
        MaturityReceipt { matured_at: h(901), ..maturity.clone() },
        MaturityReceipt { policy: h(902), ..maturity.clone() },
    ] {
        let mut bad = good.clone();
        bad.aux.insert((TABLE, claim_key(MATURE, claim)), borsh::to_vec(&changed).unwrap());
        assert!(check_snapshot(&bad).is_err());
    }
    let mut source = good.clone();
    source.aux.insert((TABLE, row(b's', award.source.as_byte_slice())), borsh::to_vec(&h(903)).unwrap());
    assert!(check_snapshot(&source).is_err());
    let mut zero_lifetime = good.clone();
    zero_lifetime.aux.insert((TABLE, row(b'e', award.work.as_byte_slice())), borsh::to_vec(&maturity.matured_daa).unwrap());
    assert!(check_snapshot(&zero_lifetime).is_err());
}

#[test]
fn first_maturity_rejects_duplicate_issuance_and_checked_expiry_overflow() {
    let params = state_params();
    for lifetime in [10, u64::MAX] {
        let (parent, claim, award, maturity) = parent_fixture();
        let extras = PalwTransitionExtrasV1 {
            testnet_winner_contracts: true,
            exec_schedule_policy: Some(SchedulePolicy { credit_lifetime_daa: lifetime, ..policy(100) }),
            ..Default::default()
        };
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        install_maturity(&mut builder, claim, &maturity);
        let before = builder.entries.len();
        if lifetime == u64::MAX {
            assert!(issue(&mut builder, &parent, claim, &award).is_err());
            assert_eq!(builder.entries.len(), before);
            assert!(builder.state.winner_exec_credit(award.work).is_none());
        } else {
            issue(&mut builder, &parent, claim, &award).unwrap();
            let once = builder.entries.len();
            assert!(issue(&mut builder, &parent, claim, &award).is_err());
            assert_eq!(builder.entries.len(), once);
            assert_eq!(builder.state.winner_exec_credit(award.work).unwrap().2, 110);
        }
    }
}

#[test]
fn an_unauthorized_model_or_inactive_producer_cannot_gain_a_new_credit() {
    let params = state_params();
    let extras =
        PalwTransitionExtrasV1 { testnet_winner_contracts: true, exec_schedule_policy: Some(policy(100)), ..Default::default() };
    for remove_model in [false, true] {
        let (mut parent, claim, award, maturity) = parent_fixture();
        if remove_model {
            parent.classes.remove(&award.model);
        } else {
            parent.bonds.get_mut(&award.miner).unwrap().status = PalwBondStatusV2::Retiring { since_daa: 50, settled_at_since: 0 };
        }
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        install_maturity(&mut builder, claim, &maturity);
        issue(&mut builder, &parent, claim, &award).unwrap();
        assert!(builder.state.winner_exec_credit(award.work).is_none());
    }
}

#[test]
fn historical_immediate_expiry_keeps_the_original_eight_byte_codec() {
    let (mut state, claim, award, _) = parent_fixture();
    let route = state.kernel_route.as_mut().unwrap();
    route.aux.remove(&(TABLE, row(b'L', claim.as_byte_slice())));
    route.aux.remove(&(
        TABLE,
        [crate::palw_state_v2::qf1_terminal_court::DEFERRED_AWARD_CONTRACT.as_slice(), claim.as_byte_slice()].concat(),
    ));
    let expiry = 110u64;
    let bytes = borsh::to_vec(&expiry).unwrap();
    assert_eq!(bytes.len(), 8);
    route.aux.insert((TABLE, row(b'e', award.work.as_byte_slice())), bytes);
    check_snapshot(route).unwrap();
    assert_eq!(state.winner_exec_credit(award.work).map(|(_, owner, until)| (owner, until)), Some((claim, expiry)));
}
