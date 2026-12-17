//! Component-level test of the native financial owners on one synthetic public crossing.
//! The parent contains an already accepted Original with a funded EXEC reservation and
//! an outstanding source-fee promise. The new Job exercises its budget reservation,
//! not the separate signature/lease admission or a selected UTXO payment.

use super::*;
use crate::{
    constants::SOMPI_PER_KASPA,
    palw_bond_budget_v1::*,
    palw_model_market_v1::moe2::{
        Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan,
        settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    },
    palw_state_v2::{
        PalwBondKeyV2, PalwBondStateV2, PalwBondStatusV2,
        gc2_original_receipt::tests::install_funded_fault_source,
        palw_bond_budget_fold_v1::{PalwBudgetGrowthV1, native_queued_income_id_v1, source_income_id_v1},
        palw_operator_id_v2,
        qf1_terminal_court::expire_deferred_awards,
    },
    tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
    utxo::utxo_collection::UtxoCollection,
};

#[test]
fn public_crossing_keeps_original_due_and_settles_its_budget_once_beside_a_new_job_reservation() {
    let (params, mut parent, base, mut descriptor) = public_crossing_fixture();
    let h = Hash64::from_u64_word;
    let unit = SOMPI_PER_KASPA;
    let open = base.manifest().activation_daa;
    let due = open + 101;
    let old_bond = PalwBondKeyV2(TransactionOutpoint::new(h(8001), 0));
    let new_bond = PalwBondKeyV2(TransactionOutpoint::new(h(8002), 1));
    let mut coins = UtxoCollection::default();
    for (bond, amount, owner) in [(old_bond, 1000 * unit, 1), (new_bond, 2000 * unit, 2)] {
        let public_key = vec![owner; 2592];
        let payout = kaspa_hashes::blake2b_512_address_payload(&public_key);
        parent.bonds.insert(
            bond,
            PalwBondStateV2 {
                operator_id: palw_operator_id_v2(&public_key),
                pubkey: public_key,
                collateral: amount,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: open - 1,
                payout_payload: payout,
                capable_classes: Default::default(),
            },
        );
        let mut script = vec![0x76, 0xc4, 64];
        script.extend_from_slice(payout.as_byte_slice());
        script.extend_from_slice(&[0x88, 0xa6]);
        coins.insert(bond.0, UtxoEntry::new(amount, ScriptPublicKey::from_vec(0, script), open - 1, false));
    }
    let mut policy = PalwBondBudgetPolicyV1::hold_baseline_unapproved_v1();
    policy.capital_unit_sompi = 1000 * unit;
    policy.claims_per_unit = 3;
    policy.block_units_per_unit = 3 * PALW_BUDGET_BLOCK_UNIT_V1;
    policy.reward_per_unit_sompi = 30 * unit;
    policy.final_weight_per_unit = 3000;
    policy.max_open_claims_per_bond = 100;
    policy.round_rights = PalwRoundRightsPolicyV1::ExecutionCap { rights_per_unit: 1000 };
    policy.validate().unwrap();
    let allocation = PalwModelAllocationPolicyV1 {
        version: PALW_MODEL_ALLOCATION_POLICY_VERSION_V2,
        epoch_daa: 10,
        seasoning_epochs: 1,
        curve: PalwAllocationCurveV1 { alpha_halves: 4 },
        max_models_per_bond: 4,
        average: None,
    };
    let mut budget = PalwBondBudgetStateV1::new(0, &policy);
    let mut initial = Vec::new();
    let model = h(8003);
    for bond in [old_bond, new_bond] {
        budget.assign(&allocation, bond, &[(model, 300 * unit)], 1, coins[&bond.0].amount, 0, |_| true, &mut initial).unwrap();
    }
    budget.roll_epoch(&allocation, 2, 20, |bond| (coins[&bond.0].amount, true), &mut initial);
    budget.accrue(50 * unit, &mut initial);
    let ask = PalwBudgetAskV1 { block_units: PALW_BUDGET_BLOCK_UNIT_V1, reward_sompi: unit, final_weight: 1, liability_sompi: 0 };
    let slot = Moe2ExecSlot {
        registration: h(8010).as_bytes(),
        slot: 0,
        close: h(8011),
        close_daa: open,
        quote: Moe2PreDrawQuote {
            funding_bond: old_bond,
            model,
            artifact_root: h(10),
            policy: policy.digest(),
            quote_anchor: h(8012),
            valid_from: open,
            deadline: due - 1,
            limits: Moe2QuantityLimits {
                max_reward: unit,
                max_purchase_sompi: 0,
                min_out: 0,
                max_purchase_units: 0,
                max_lp_sompi: 0,
                max_lp_units: 0,
            },
            plan: Moe2WorkerPlan::MinerAndPanel20,
            price_limits: Moe2PriceLimits { max_output_slippage_bps: 0, max_purchase_impact_bps: 0 },
        },
    };
    let old_offer = h(8013);
    let old_offer_reservation = h(8014);
    budget
        .reserve_claim_v1(
            &policy,
            coins[&old_bond.0].amount,
            old_offer_reservation,
            old_bond,
            Some(model),
            open,
            ask,
            PalwBudgetOriginV1::FastJobOffer { expires_at: due, offer: old_offer, source_anchor: slot.quote.quote_anchor },
            &mut initial,
        )
        .unwrap();
    budget.adopt_fast_job_offer_v1(old_offer_reservation, old_offer, slot.quote.quote_anchor, &slot, ask, &mut initial).unwrap();
    let reservation = slot.reservation_key();
    let route = parent.kernel_route.as_mut().unwrap();
    let claim = install_funded_fault_source(
        route,
        base.manifest(),
        slot.close,
        slot.slot,
        reservation,
        h(8015),
        Hash64::from_bytes(slot.registration),
        open,
    );
    // Seed the retained historical QF1 due owner, exactly as stored before the
    // crossing. Its expiry and released amount will be derived by the ordinary sweep.
    route.aux.insert((TABLE, [b"G14AWNW5".as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&(reservation, due)).unwrap());
    route.aux.insert(
        (TABLE, [b"G14AWEX5".as_slice(), &due.to_be_bytes(), claim.as_byte_slice()].concat()),
        borsh::to_vec(&reservation).unwrap(),
    );
    let original = parent.gc2_original_source(claim).unwrap().unwrap();
    assert_eq!((original.reservation, original.deadline + 1), (reservation, due));
    let source_fee = source_income_id_v1(original.work.exec_round, original.funding_ref, &old_bond);
    budget
        .reserve_source_income_v1(
            &policy,
            coins[&old_bond.0].amount,
            source_fee,
            old_bond,
            open,
            original.deadline,
            unit,
            &mut initial,
        )
        .unwrap();
    budget.check_consistency().unwrap();
    parent.bond_budget = Some(budget);
    crate::palw_state_v2::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut parent, &params).unwrap();
    descriptor.common.adoption_anchor.palw_state = parent.state_root();
    let profile = base.with_public_minimal_activation(descriptor).unwrap();
    let at = PalwBlockContextV2 {
        block: h(8016),
        daa_score: descriptor.activation_daa,
        blue_score: descriptor.adoption_anchor.blue_score + 1,
        subsidy: 0,
    };
    assert!(original.open_daa < at.daa_score && at.daa_score < original.deadline);
    let extras = PalwTransitionExtrasV1::default();
    let mut crossing = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    fold_capacity(&mut crossing, &parent, &at, Some(profile)).unwrap();
    assert_eq!(crossing.entries.len(), 1);
    assert_eq!(crossing.state.bond_budget, parent.bond_budget);
    crossing.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point().copied(), new: Some(at) });
    let activation_delta = PalwStateDeltaV2 { point: at, entries: crossing.entries };
    let adopted = apply_delta_v2(&parent, &activation_delta, &params).unwrap();
    assert_eq!(adopted.gc2_original_source(claim).unwrap(), Some(original.clone()));
    assert_eq!(adopted.qf1_deferred_award_window(claim), Some((reservation, due)));
    assert_eq!(adopted.gc2_minimal_contract().unwrap(), Some(MinimalContract::Public(descriptor)));
    assert_eq!(adopted.bond_budget, parent.bond_budget);
    assert_eq!(revert_delta_v2(&adopted, &activation_delta, &params).unwrap().state_root(), parent.state_root());

    // Same budget API and collateral principal used by fast_jobs::bind.
    // Only this new Job reservation may encumber the second bond.
    let mut work = TransitionBuilder::new(&adopted, &params, false, false, false, false, &extras);
    let fresh = h(8017);
    let new_offer = h(8018);
    let new_origin = PalwBudgetOriginV1::FastJobOffer { expires_at: due + 100, offer: new_offer, source_anchor: at.block };
    work.bond_budget_op(PalwBudgetGrowthV1::point(), |ledger, _, j| {
        ledger.reserve_claim_v1(&policy, coins[&new_bond.0].amount, fresh, new_bond, Some(model), at.daa_score + 1, ask, new_origin, j)
    })
    .unwrap()
    .unwrap()
    .unwrap();
    let before = adopted.bond_budget.as_ref().unwrap();
    let after = work.state.bond_budget.as_ref().unwrap();
    assert_eq!(after.claim_row(&reservation), before.claim_row(&reservation));
    assert_eq!(after.claim_row(&source_fee), before.claim_row(&source_fee));
    assert_eq!(after.bond_row(&old_bond), before.bond_row(&old_bond));
    let new_reserved = *after.claim_row(&fresh).unwrap();
    assert_eq!((new_reserved.bond, new_reserved.origin, new_reserved.reserved.reward_sompi), (new_bond, new_origin, unit));

    let payout = work.state.bond(&old_bond).unwrap().payout_payload;
    let queue = native_queued_income_id_v1(crate::palw_kernel_route_v1::palw_kernel_payout_key_v1(&payout), &old_bond);
    let pay = |b: &mut TransitionBuilder<'_>, now| {
        b.bond_budget_op(PalwBudgetGrowthV1::point(), |ledger, _, j| {
            ledger.queue_source_income_v1(&policy, &source_fee, original.deadline, now, unit, queue, j)
        })
        .unwrap()
        .unwrap()
    };
    // The inclusive deadline is carried from the admitted Original at the parent.
    let boundary = (work.state.state_root(), work.entries.len());
    expire_deferred_awards(&mut work, original.deadline).unwrap();
    assert!(pay(&mut work, original.deadline).is_err());
    assert_eq!((work.state.state_root(), work.entries.len()), boundary);
    expire_deferred_awards(&mut work, due).unwrap();
    assert_eq!(work.state.qf1_expired_award(claim), Some((reservation, due, unit)));
    pay(&mut work, due).unwrap();
    let ledger = work.state.bond_budget.as_ref().unwrap();
    assert!(ledger.claim_row(&source_fee).is_none());
    let credited = ledger.claim_row(&queue).unwrap();
    assert_eq!((credited.bond, credited.consumed.reward_sompi), (old_bond, unit));
    assert_eq!(ledger.claim_row(&fresh), Some(&new_reserved));
    ledger.check_consistency().unwrap();
    let settled = (work.state.state_root(), work.entries.len());
    expire_deferred_awards(&mut work, due + 1).unwrap();
    assert!(pay(&mut work, due + 1).is_err());
    assert_eq!((work.state.state_root(), work.entries.len()), settled);
    assert_eq!(work.state.gc2_original_source(claim).unwrap(), Some(original));
}
