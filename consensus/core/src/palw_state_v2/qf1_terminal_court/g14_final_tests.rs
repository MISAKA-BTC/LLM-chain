//! Exercise the selected Final fold from an already admitted one-seat Original.
//! The fixture supplies the accepted draw and approval, not their wire verification.
use super::*;
use crate::{
    palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetOriginV1, PalwBudgetVectorV1},
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_rfc0018_v1::PalwRfc0018MirrorV1,
    palw_security_certification_v1::{PALW_SECURITY_CERTIFICATION_TABLE_V1, certification_fow1_key_v1},
    palw_tb1::exec_registration::bonded_beneficiary,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn at(daa: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(400 + daa), daa_score: daa, blue_score: daa, subsidy: 0 }
}

const FIRST_REWARD: u64 = 444_562_014_000;

pub(super) fn first_slot(
    model: Hash64,
    miner: PalwBondKeyV2,
    policy: &PalwBondBudgetPolicyV1,
) -> crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot {
    use crate::palw_model_market_v1::moe2::{
        Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan,
        settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    };
    Moe2ExecSlot {
        registration: [5; 64],
        close: h(90),
        slot: 3,
        close_daa: 3,
        quote: Moe2PreDrawQuote {
            funding_bond: miner,
            model,
            artifact_root: h(97),
            policy: policy.digest(),
            quote_anchor: h(2),
            valid_from: 2,
            deadline: 29,
            plan: Moe2WorkerPlan::Moe3Atoms,
            limits: Moe2QuantityLimits {
                max_reward: FIRST_REWARD,
                max_purchase_sompi: FIRST_REWARD,
                min_out: 1,
                max_purchase_units: 1000,
                max_lp_sompi: FIRST_REWARD,
                max_lp_units: 1000,
            },
            price_limits: Moe2PriceLimits { max_output_slippage_bps: 0, max_purchase_impact_bps: 10_000 },
        },
    }
}

pub(super) fn fixture(model_epoch: u64) -> (PalwStateParamsV2, PalwTransitionExtrasV1, PalwChainStateV2, Fow1CertificationSubjectV1) {
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_rfc0018_v1(Some(PalwRfc0018MirrorV1 { gate_c_from_daa: Some(1), ..Default::default() }));
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h(1),
            ruleset_digest: h(2),
            ..Default::default()
        }),
        private_common_admission: true,
        current_protocol_cut: Some(1),
        testnet_winner_contracts: true,
        ..Default::default()
    };
    let miner = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(7), 0));
    let model = h(8);
    let claim = h(80);
    let dedicated = model_epoch == u64::MAX;
    let capital = if dedicated { crate::constants::MAX_SOMPI } else { 10_000 };
    let policy = if dedicated {
        crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1()
    } else {
        PalwBondBudgetPolicyV1::unapproved_probe_v1()
    };
    let slot = first_slot(model, miner, &policy);
    let reservation = if dedicated { slot.reservation_key() } else { h(91) };
    let source = Moe2AwardReference { claim, attempt: [9; 32], close: slot.close, slot: slot.slot, reservation };
    let mut state = PalwChainStateV2::genesis();
    state.bonds.insert(
        miner,
        PalwBondStateV2 {
            pubkey: vec![1],
            operator_id: h(11),
            collateral: capital,
            slashed: 0,
            status: PalwBondStatusV2::Active,
            registered_daa: 0,
            payout_payload: h(101),
            capable_classes: Default::default(),
        },
    );
    let mut budget = PalwBondBudgetStateV1::new(0, &policy);
    if dedicated {
        use crate::palw_bond_budget_v1::{PalwAllocationEpochV1, PalwAllocationWeightV1, PalwBudgetAskV1, first_exec};
        budget.header.allocation =
            Some(PalwAllocationEpochV1 { index: 0, start_daa: 0, sum_a: PalwAllocationWeightV1::from_u64(1), accrued_sompi: 0 });
        first_exec::prefunded_listing_for_test(&mut budget, model, FIRST_REWARD);
        let ask = PalwBudgetAskV1 { reward_sompi: FIRST_REWARD, liability_sompi: 1_778_248_056_000, ..Default::default() };
        let mut journal = vec![];
        assert_eq!(slot.reserve_budget(&mut budget, &policy, capital, ask, &mut journal), Ok(u64::MAX));
        assert_eq!(first_exec::view(&budget, model, false).unwrap()["status"], "used");
        assert!(budget.model_row(&model).is_none());
        let mut retry = vec![];
        assert!(slot.reserve_budget(&mut budget, &policy, capital, ask, &mut retry).is_err());
        assert!(retry.is_empty());
    } else {
        budget
            .reserve_liable(
                &policy,
                10_000,
                source.reservation,
                miner,
                Some((model, model_epoch)),
                3,
                PalwBudgetVectorV1 { claims: 1, reward_sompi: 1000, ..Default::default() },
                1200,
                PalwBudgetOriginV1::Moe2ExecBound { expires_at: 30, close: source.close, slot: source.slot },
                true,
                &mut Vec::new(),
            )
            .unwrap();
    }
    state.bond_budget = Some(budget);
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    super::super::palw_kernel_route_fold_v1::ensure_route_header(&mut b, &at(1)).unwrap();
    b.write_class(
        model,
        Some(PalwClassStateV2 {
            artifact_root: h(97),
            slash_value_per_pwu: 1,
            pwu_rule: PalwPwuRuleV2::DerivedV1 { pwu_per_inference: 1 },
            status: PalwClassStatusV2::Active,
            registered_daa: 0,
            registrant_bond: None,
            fused_attention: false,
        }),
    )
    .unwrap();
    super::super::common_admission::install_genesis_market(&mut b, model, h(97)).unwrap();
    let draw = PanelReplayDuty {
        chain: h(1).as_bytes(),
        original: claim,
        original_block: h(82),
        certificate: h(88),
        deadline: 12,
        duty: h(89).as_bytes(),
        selected: vec![h(3)],
    };
    b.write_kernel_row_encoded_v1(TABLE, &key(b'R', &claim.as_bytes()), Some(&(draw.original_block, draw.deadline))).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(b'b', &claim.as_bytes()), Some(&miner)).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(b'D', &claim.as_bytes()), Some(&draw)).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(b'A', &claim.as_bytes()), Some(&h(83))).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, claim), Some(&h(98))).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &public_key(PUBLIC_ORIGINAL, claim), Some(&draw.original_block)).unwrap();
    b.state.last_point = Some(at(11));
    let subject = Fow1CertificationSubjectV1::from_qf1(
        &draw.chain,
        draw.original_block,
        10,
        source,
        &h(92).as_bytes(),
        bonded_beneficiary(&miner, h(101)),
        model,
        h(93),
        draw.deadline,
    )
    .with_original_producer(&b.state, &[])
    .unwrap();
    let ready = b.state.clone();
    drop(b);
    (params, extras, ready, subject)
}

fn close(b: &mut TransitionBuilder<'_>, subject: Fow1CertificationSubjectV1, daa: u64) -> Result<(), PalwStateV2Error> {
    let parent = b.state.last_point().unwrap().block;
    let point = at(daa);
    fold_terminal_court(b, Some(parent), &point, Qf1TerminalUpdate::SuccessFinal(Fow1SuccessfulFinalV1 { parent, point, subject }))
}

fn has_gate_c(state: &PalwChainStateV2, subject: &Fow1CertificationSubjectV1) -> bool {
    state
        .kernel_route
        .as_ref()
        .unwrap()
        .aux
        .contains_key(&(PALW_SECURITY_CERTIFICATION_TABLE_V1, certification_fow1_key_v1(subject.id())))
}

#[test]
fn public_g14_cannot_fall_back_to_a_carried_gate_c_commit() {
    let (params, mut extras, ready, subject) = fixture(0);
    let claim = subject.source.claim;
    for row in [None, Some(vec![1]), Some(borsh::to_vec(&h(99)).unwrap())] {
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        b.write_kernel_row(TABLE, public_key(PUBLIC_ORIGINAL, claim), row).unwrap();
        let before = b.state.state_root();
        assert!(close(&mut b, subject, 12).is_err());
        assert!(!has_gate_c(&b.state, &subject));
        assert_eq!(b.state.state_root(), before);
    }
    // Historical private contracts never recorded either G14 identity row.
    // The very same first crossing must still create the independent commitment.
    extras.private_moe2_registration = true;
    extras.testnet_winner_contracts = false;
    let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
    b.write_kernel_row(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, claim), None).unwrap();
    b.write_kernel_row(TABLE, public_key(PUBLIC_ORIGINAL, claim), Some(vec![1])).unwrap();
    assert!(close(&mut b, subject, 12).is_err());
    assert!(!has_gate_c(&b.state, &subject));
    b.write_kernel_row(TABLE, public_key(PUBLIC_ORIGINAL, claim), None).unwrap();
    close(&mut b, subject, 12).unwrap();
    assert!(has_gate_c(&b.state, &subject));
    assert!(b.state.fow1_public_final_receipt(subject.id()).is_none());
}

#[test]
fn public_g14_final_without_a_committee_obeys_the_original_court_and_funding_bounds() {
    let (params, extras, ready, subject) = fixture(0);
    assert!(ready.mad2_admission_authority().is_none());
    assert!(ready.model_mining_authorized_at_cut(subject.class, 12, extras.current_protocol_cut));
    let claim = subject.source.claim;
    let status = key(b'O', &claim.as_bytes());
    for (k, v) in [
        (status.clone(), Some(borsh::to_vec(&CourtStatus { pending: 1, refuted: false }).unwrap())),
        (status, Some(borsh::to_vec(&CourtStatus { pending: 0, refuted: true }).unwrap())),
        (public_key(MATERIAL_PENDING, claim), Some(borsh::to_vec(&1u64).unwrap())),
        (key(b'A', &claim.as_bytes()), None),
        (key(b'z', &subject.class.as_bytes()), None),
    ] {
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        b.write_kernel_row(TABLE, k, v).unwrap();
        let before = b.state.state_root();
        assert!(close(&mut b, subject, 12).is_err());
        assert_eq!(b.state.state_root(), before);
        assert!(!has_gate_c(&b.state, &subject));
    }
    for daa in [11, 30] {
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        assert!(close(&mut b, subject, daa).is_err());
        assert_eq!(b.state.state_root(), ready.state_root());
    }
    for daa in [12, 29] {
        let mut parent = ready.clone();
        parent.last_point = Some(at(daa - 1));
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        close(&mut b, subject, daa).unwrap();
        let receipt = b.state.fow1_public_final_receipt(subject.id()).unwrap();
        assert_eq!((receipt.claim, receipt.actor, receipt.approval, receipt.final_daa), (claim, h(3), h(83), daa));
        assert!(!has_gate_c(&b.state, &subject));
        assert!(close(&mut b, subject, daa).is_err());
        let delta = PalwStateDeltaV2 { point: at(daa), entries: b.entries.clone() };
        let undo = revert_delta_v2(&b.state, &delta, &params).unwrap();
        assert_eq!(undo.state_root(), parent.state_root());
        let redo = apply_delta_v2(&undo, &delta, &params).unwrap();
        assert_eq!(redo.fow1_public_final_receipt(subject.id()), Some(receipt));
        assert!(!has_gate_c(&redo, &subject));
    }
}

#[test]
fn immediate_moe3_export_follows_this_final_across_depth_boundaries_and_rollback() {
    use crate::config::params::{ForkActivation, palw_t12_shipped_params};
    use crate::palw_mode_v2::PalwConsensusMode;
    let (params, extras, mut ready, subject) = fixture(u64::MAX);
    let mut network = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &mut network.palw_consensus_mode else { panic!() };
    bundle.state = params.clone();
    let floor = 12 + params.window_court();
    network.palw_audit_2026_09_23 = Some(ForkActivation::new(floor + 1));
    network.palw_settled_anchor_depth = Some(2);

    // The selected Final already sees more than two anchors. None of
    // those count towards its own maturity.
    ready.settled_attempt_finals = 7;
    ready.recent_anchor_daas = vec![8, 9, 10];
    let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
    close(&mut b, subject, 12).unwrap();
    let mut state = b.state.clone();
    let check = |clock: &PalwChainStateV2, daa| subject.moe3_export_ready(clock, &network, daa);
    assert!(check(&ready, floor).is_err());
    assert_eq!(check(&state, floor - 1), Ok(false));
    assert_eq!(check(&state, floor), Ok(true));
    assert_eq!(check(&state, floor + 1), Ok(false));
    state.settled_attempt_finals += 1;
    state.recent_anchor_daas.push(floor + 1);
    assert_eq!(check(&state, floor + 1), Ok(false));
    let prior = state.clone();
    state.settled_attempt_finals += 1;
    state.recent_anchor_daas.push(floor + 2);
    assert_eq!(check(&state, floor + 2), Ok(true));
    assert_eq!(check(&prior, floor + 2), Ok(false));
    assert_eq!(check(&state, floor + 2 + 2 * params.window_court()), Ok(false));
    state.settled_attempt_finals = 6;
    assert_eq!(check(&state, floor + 2), Err("FOW1 Final exceeds the current settled-anchor count"));
}

#[test]
fn first_exec_debit_survives_g14_replay_and_cannot_refund_ordinary_allocation() {
    use super::super::private_moe2_settlement::same_exec_reservation;
    use crate::palw_bond_budget_v1::{PalwAllocationWeightV1, PalwModelBudgetRowV1};

    // Start at a prefunded listing. No ordinary allocation is needed
    // for either the one-seat Final or the subsequent funding request.
    let (params, extras, ready, subject) = fixture(u64::MAX);
    let job = subject.source;
    let key = job.reservation;
    let held = *ready.bond_budget().unwrap().claim_row(&key).unwrap();
    assert_eq!(held.model, Some((subject.class, u64::MAX)));
    let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
    close(&mut b, subject, 12).unwrap();
    let delta = PalwStateDeltaV2 { point: at(12), entries: b.entries.clone() };
    let undo = revert_delta_v2(&b.state, &delta, &params).unwrap();
    assert_eq!(undo.state_root(), ready.state_root());
    let mut redo = apply_delta_v2(&undo, &delta, &params).unwrap();
    assert!(!has_gate_c(&redo, &subject));
    assert_eq!(redo.moe3_template_original(job, 29, extras.current_protocol_cut), Ok(h(82)));
    assert!(redo.moe3_template_original(job, 30, extras.current_protocol_cut).is_err());
    let budget = redo.bond_budget.as_mut().unwrap();
    assert_eq!(budget.claim_row(&key), Some(&held));
    let mut changed = held;
    changed.model = Some((subject.class, 0));
    assert!(!same_exec_reservation(&held, &changed));

    let mut unpaid = budget.clone();
    let mut journal = Vec::new();
    budget.consume_exec_slot_reward(&key, 800, &mut journal).unwrap();
    assert_eq!(budget.claim_row(&key).unwrap().model, held.model);
    assert!(budget.consume_exec_slot_reward(&key, 1, &mut journal).is_err());
    assert!(budget.expire_unawarded_exec_reward(&key, &mut journal).is_err());
    assert!(job.check_parent_reservation(&redo, 29).is_err());

    // On the unawarded branch only the bond's reward hold is released.
    let ordinary = PalwModelBudgetRowV1 { epoch: 1, capital: 10_000, weight: PalwAllocationWeightV1::from_u64(1), reserved_sompi: 7 };
    unpaid.models.insert(subject.class, ordinary);
    journal.clear();
    assert_eq!(unpaid.expire_unawarded_exec_reward(&key, &mut journal), Ok(FIRST_REWARD));
    assert_eq!(unpaid.expire_unawarded_exec_reward(&key, &mut journal), Ok(0));
    assert_eq!(unpaid.models[&subject.class], ordinary);
    assert_eq!(unpaid.bonds[&held.bond].window.reward_sompi, 0);
}
