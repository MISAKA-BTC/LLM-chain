mod hf;
use super::*;
use crate::palw_tb1::mad2_admission::{AdmissionDecision, AdmissionProposal};

fn install_admission_route(parent: &mut PalwChainStateV2) {
    parent.kernel_route = Some(crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h64(1), h64(2)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1 { daa: 1, burned: 0 },
    ));
}

fn admission_proposal() -> AdmissionProposal {
    AdmissionProposal {
        proposal_id: h64(20),
        model: h64(21),
        artifact_root: h64(22),
        registration_ref: h64(23),
        readout: crate::palw_qf1::ReadoutMetadata { manifest: h64(24), final_norm: 1, scales: [h64(25); crate::palw_qf1::ROLES] },
        descriptor: h64(26),
        kernel_contract: h64(27),
        measurement_ref: None,
        policy: h64(28),
        policy_version: 1,
        generation: 1,
        deadline_exclusive: 20,
    }
}

#[test]
fn opposing_decisions_hold_only_the_signed_generation_inside_its_deadline() {
    let p = params();
    let mut parent = PalwChainStateV2::genesis();
    install_admission_route(&mut parent);
    let opening = ctx(10, 10, 10);
    let first = ctx(11, 11, 11);
    let second = ctx(12, 12, 12);
    let proposal = admission_proposal();
    for yes in [true, false] {
        let decision = AdmissionDecision { anchor: opening.block, proposal, yes, marker: [31; 64] };
        let opposite = AdmissionDecision { yes: !yes, marker: [32; 64], ..decision };
        for cut in [11, 12] {
            let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(cut), ..Default::default() };
            let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
            common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
            assert_eq!(b.state.latest_admission_status(proposal.model, 19).unwrap().state, "VOTING");
            assert_eq!(b.state.latest_admission_status(proposal.model, 20).unwrap().state, "EXPIRED_UNDECIDED");
            common_admission::record_decision(&mut b, &first, &decision).unwrap();
            assert_eq!(b.state.common_admission_pending(opening.block, 12), None);
            let status = b.state.latest_admission_status(proposal.model, 12).unwrap();
            if cut == 12 {
                assert_eq!(status.state, "HISTORICAL_OUTCOME_UNINDEXED");
                assert!(common_admission::record_conflict(&mut b, &second, &opposite).is_err());
                continue;
            }
            assert_eq!(status.state, if yes { "BFT_APPROVED" } else { "REJECTED_BY_VOTE" });
            assert!(common_admission::record_conflict(&mut b, &second, &decision).is_err());
            let changed = AdmissionDecision { proposal: AdmissionProposal { generation: 2, ..proposal }, ..opposite };
            assert!(common_admission::record_conflict(&mut b, &second, &changed).is_err());
            assert!(common_admission::record_conflict(&mut b, &ctx(13, 20, 20), &opposite).is_err());
            common_admission::record_conflict(&mut b, &second, &opposite).unwrap();
            let pair = if yes { (first.block, second.block) } else { (second.block, first.block) };
            assert_eq!(b.state.common_admission_conflict(opening.block), Some(pair));
            assert_eq!(b.state.latest_admission_status(proposal.model, 12).unwrap().state, "CONFLICT_HELD");
            assert_eq!(b.state.common_admission_decision(first.block), Some(decision));
            assert_eq!(b.state.common_admission_decision(second.block), Some(opposite));
            assert_eq!(b.state.effective_admission_at_cut(proposal.model, 12, Some(cut)), None);
            assert!(common_admission::record_conflict(&mut b, &second, &opposite).is_err());
        }
    }

    // Register three approvals for the same funded model. Withholding the
    // middle generation must reconnect its two eligible neighbours.
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(10), ..Default::default() };
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let mut decisions = Vec::new();
    for generation in 1..=3 {
        let point = ctx(100 + generation, 10 + generation, 10 + generation);
        let accepted = ctx(110 + generation, 10 + generation, 10 + generation);
        let terms = AdmissionProposal { generation, proposal_id: h64(120 + generation), ..proposal };
        let decision = AdmissionDecision { anchor: point.block, proposal: terms, yes: true, marker: [30; 64] };
        common_admission::record_opening(&mut b, &point, &terms).unwrap();
        common_admission::record_decision(&mut b, &accepted, &decision).unwrap();
        common_admission::link_live_approval(&mut b, terms.model, accepted.block).unwrap();
        decisions.push(decision);
    }
    for (idx, remaining) in [(1, Some(decisions[2])), (2, Some(decisions[0])), (0, None)] {
        let opposite = AdmissionDecision { yes: false, marker: [32; 64], ..decisions[idx] };
        let point = ctx(130 + idx as u64, 15, 15);
        common_admission::record_conflict(&mut b, &point, &opposite).unwrap();
        assert_eq!(b.state.effective_admission_at_cut(proposal.model, 15, Some(10)), remaining);
    }
}

#[test]
fn autonomous_t12_stored_approval_and_stop_survive_committee_absence() {
    use crate::palw_tb1::mad2_admission::control::{Action, Control};
    let (mut parent, p, classes) = chain_with_classes(2, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[1];
    let artifact = parent.class(&model).unwrap().artifact_root;
    let proposal = AdmissionProposal { model, artifact_root: artifact, ..admission_proposal() };
    let opening = ctx(10, 10, 10);
    let first = ctx(11, 11, 11);
    let cut = Some(11);
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: cut, t12_model_authority_cut: Some(12), ..Default::default() };
    // Selected rows after verification. No vote is synthesized by the cut.
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    assert!(!b.state.model_mining_authorized_at_cut(model, 21, cut));
    let decision = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    common_admission::record_decision(&mut b, &first, &decision).unwrap();
    common_admission::link_live_approval(&mut b, model, first.block).unwrap();
    let approved = b.state.state_root();
    for daa in [11, 12, 21, 4096] {
        assert!(b.state.mad2_admission_authority().is_none());
        assert!(b.state.model_mining_authorized_at_cut(model, daa, cut));
        assert!(!b.state.model_mining_authorized_at_cut(classes[0], daa, cut));
        assert_eq!(b.state.effective_admission_receipt_at_cut(model, daa, cut), Some((first.block, decision)));
        assert_eq!(b.state.state_root(), approved);
    }
    let stop = Control {
        model,
        artifact,
        policy: proposal.policy,
        version: 1,
        parent: first.block,
        predecessor: None,
        sequence: 1,
        deadline: 20,
        action: Action::Stop { cause: h64(40) },
    };
    let stopped = ctx(12, 12, 12);
    common_admission::apply_safety(&mut b, &stopped, &stop).unwrap();
    let held = b.state.state_root();
    let release = Control {
        action: Action::Release { stop: stopped.block },
        sequence: 2,
        parent: stopped.block,
        predecessor: Some(stopped.block),
        ..stop
    };
    assert!(common_admission::apply_safety(&mut b, &ctx(13, 13, 13), &release).is_err());
    assert_eq!(b.state.state_root(), held);
    assert!(!b.state.model_mining_authorized_at_cut(model, 4096, cut));
}

#[test]
fn autonomous_model_addition_preflight_preserves_genesis_and_yes_without_online_voters() {
    use crate::{
        config::params::{ForkActivation, MAINNET_PARAMS, palw_t12_shipped_params},
        palw_producer_v2::palw_producer_class_hold_v1,
        palw_state_v2::qf1_terminal_court::{TABLE, key},
        palw_tb1::{
            mad2_admission::control::{Action, Control},
            mad2_profile::{ModelGovernanceProfile, test_profile},
            qf1_original_carrier::check_winner_intake_authority,
        },
    };

    let mut network = MAINNET_PARAMS;
    let terms = ModelGovernanceProfile { service_grant: false, ..test_profile(11, 10) };
    let mut payload = network.genesis.coinbase_payload.to_vec();
    payload.extend(terms.autonomous_genesis_trailer().unwrap());
    network.genesis.coinbase_payload = Box::leak(payload.into_boxed_slice());
    network.palw_full_protocol_v1 = Some(ForkActivation::new(10));
    network.palw_current_protocol_v1 = Some(ForkActivation::new(11));
    network.palw_common_admission_v1 = network.palw_current_protocol_v1;
    let cut = network.palw_current_protocol_cut();
    let (mut parent, p, classes) = chain_with_classes(3, 1_000_000);
    install_admission_route(&mut parent);
    let (genesis, model, other) = (classes[0], classes[1], classes[2]);
    let artifact = parent.class(&model).unwrap().artifact_root;
    let initial = parent.class(&genesis).unwrap().artifact_root;
    let proposal = AdmissionProposal { model, artifact_root: artifact, ..admission_proposal() };
    let opening = ctx(11, 11, 11);
    let first = ctx(12, 12, 12);
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: cut, ..Default::default() };
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    // Supply already checked rows, as on re-open. There is no live roster,
    // and the genesis row alone must not satisfy a signed winner descriptor.
    b.write_kernel_row_encoded_v1(TABLE, &key(b'z', &genesis.as_bytes()), Some(&initial)).unwrap();
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    let yes = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    common_admission::record_decision(&mut b, &first, &yes).unwrap();
    common_admission::link_live_approval(&mut b, model, first.block).unwrap();
    let root = b.state.state_root();
    assert!(b.state.mad2_admission_authority().is_none());
    assert!(b.state.preflight_model_addition(&network, model, 10).is_ok());
    let automatic = PalwTransitionExtrasV1 {
        autonomous_genesis_models: Some(std::sync::Arc::new(vec![(genesis, initial)])),
        current_protocol_cut: cut, ..Default::default()
    };
    let native = TransitionBuilder::new(&b.state, &p, false, false, false, false, &automatic);
    for id in [genesis, model] {
        assert!(common_admission::check_fold_addition(&native, id, 12).is_err());
        assert!(common_admission::check_fold_addition(&b, id, 12).is_ok());
    }
    common_admission::check_fold_addition(&native, other, 12).unwrap();
    drop(native);
    assert!(b.state.preflight_model_addition(&palw_t12_shipped_params(), model, 12).is_ok());
    for daa in [12, terms.service_until_exclusive, 4096] {
        for id in [genesis, model] {
            assert!(b.state.preflight_model_addition(&network, id, daa).is_err());
            assert_eq!(palw_producer_class_hold_v1(&b.state, id, daa, true, cut), None);
        }
        assert!(b.state.preflight_model_addition(&network, other, daa).is_ok());
        assert!(!b.state.model_mining_authorized_at_cut(other, daa, cut));
        let intake = |id| check_winner_intake_authority(
            &b.state, &p, cut, daa, (id, first.block, proposal.descriptor), bond_key(1),
        );
        intake(model).unwrap();
        assert!(intake(genesis).is_err());
        assert_eq!(b.state.state_root(), root);
    }

    let stop = Control {
        model, artifact, policy: proposal.policy, version: 1, parent: first.block, predecessor: None,
        sequence: 1, deadline: 20, action: Action::Stop { cause: h64(40) },
    };
    let mut selected = TransitionBuilder::new(&b.state, &p, false, false, false, false, &automatic);
    assert!(common_admission::apply_safety(&mut selected, &ctx(13, stop.deadline, 13), &stop).is_err());
    let stopped = ctx(13, 13, 13);
    common_admission::apply_safety(&mut selected, &stopped, &stop).unwrap();
    let release = Control {
        action: Action::Release { stop: stopped.block }, sequence: 2, parent: stopped.block,
        predecessor: Some(stopped.block), ..stop
    };
    let held = selected.state.state_root();
    assert!(common_admission::apply_safety(&mut selected, &ctx(14, 14, 14), &release).is_err());
    assert_eq!(selected.state.state_root(), held);
    assert!(selected.state.preflight_model_addition(&network, model, 4096).is_err());
    assert!(!selected.state.model_mining_authorized_at_cut(model, 4096, cut));
    assert!(selected.state.model_mining_authorized_at_cut(genesis, 4096, cut));
    assert_eq!(selected.state.common_admission_decision(first.block), Some(yes));
}

#[test]
fn paid_winner_intake_keeps_the_selected_yes_after_service_plan_and_committee_expiry() {
    use crate::{
        palw_model_market_v1::moe3::MarketAmounts,
        palw_producer_v2::palw_producer_class_hold_v1,
        palw_state_v2::{
            bmr1::{model_service::GENERATION, qf1::service_key},
            qf1_terminal_court::{MAD2_AUTHORITY_KEY, TABLE, key},
        },
        palw_tb1::{
            mad2_admission::service::Plan, mad2_authority::AdmissionAuthorityReceipt, mad2_first,
            qf1_original_carrier::check_winner_intake_authority,
        },
    };

    let (mut network, first) = mad2_first::fixture();
    network.install_mad2_first_activation(first).unwrap();
    let start = first.activation_daa;
    let profile = mad2_first::carrier_profile(&network, start).unwrap();
    let until = profile.service_until_exclusive;
    let policy = network.palw_bmr1_policy.unwrap();
    let cut = network.palw_current_protocol_cut();
    let (mut parent, params, classes) = chain_with_classes(2, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[1];
    let authority = AdmissionAuthorityReceipt { block: h64(9), marker: [9; 64], policy: profile.policy_id, version: 1 };
    let opening = ctx(10, start + 1, 10);
    let accepted = ctx(11, start + 2, 11);
    let proposal = AdmissionProposal {
        model,
        artifact_root: parent.class(&model).unwrap().artifact_root,
        policy: authority.policy,
        deadline_exclusive: start + 10,
        ..admission_proposal()
    };
    let decision = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    let extras = PalwTransitionExtrasV1 {
        current_protocol_cut: cut,
        model_review_limit_daa: Some(profile.max_retirement_review_daa),
        bmr1_policy: Some(policy),
        ..Default::default()
    };
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    // Model the selected rows after verification. Neither the committee
    // nor its payment plan is renewed while the original YES stays live.
    let generation = (1u64, profile.safety_assignment, profile.resume_assignment, until);
    b.write_kernel_row_encoded_v1(TABLE, MAD2_AUTHORITY_KEY, Some(&authority)).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &[GENERATION, authority.block.as_byte_slice()].concat(), Some(&generation)).unwrap();
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    common_admission::record_decision(&mut b, &accepted, &decision).unwrap();
    common_admission::link_live_approval(&mut b, model, accepted.block).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&MarketAmounts::at_registration())).unwrap();
    let period = policy.period(accepted.daa_score + 1).unwrap() + 1;
    let plan = Plan { parent: accepted.block, period, payees: vec![h64(40), h64(41), h64(42), h64(43)] };
    let saved = (authority.block, plan);
    b.write_kernel_row_encoded_v1(TABLE, &service_key(policy.id(), period), Some(&saved)).unwrap();
    let end = policy.from_daa + (period + 1) * policy.service_period_daa;
    assert!(proposal.deadline_exclusive < end && end < until);

    for daa in [end - 1, end, until - 1, until, until + profile.evidence_window_daa] {
        b.state.last_point = Some(ctx(daa, daa, daa));
        let state = &b.state;
        let root = state.state_root();
        let current = state.model_governance_profile_at(&network, daa).unwrap();
        assert_eq!(state.mad2_admission_authority(), Some(authority));
        assert_eq!(current.service_until_exclusive, until);
        assert_eq!(daa < current.service_until_exclusive, first.accepts(daa));
        let live = state.read_bmr1_service_plan(Some(policy), policy.period(daa).unwrap()).unwrap();
        assert_eq!(live.as_ref(), (daa < end).then_some(&saved));
        assert_eq!(state.read_bmr1_service_plan(Some(policy), period).unwrap().as_ref(), Some(&saved));
        assert_eq!(state.frozen_admission_authority(opening.block), Some(authority));
        assert_eq!(state.effective_admission_receipt_at_cut(model, daa, cut), Some((accepted.block, decision)));
        assert_eq!(palw_producer_class_hold_v1(state, model, daa, true, cut), None);
        let intake =
            |block, descriptor, bond| check_winner_intake_authority(state, &params, cut, daa, (model, block, descriptor), bond);
        intake(accepted.block, proposal.descriptor, bond_key(1)).unwrap();
        assert!(intake(opening.block, proposal.descriptor, bond_key(1)).is_err());
        assert!(intake(accepted.block, h64(50), bond_key(1)).is_err());
        assert!(intake(accepted.block, proposal.descriptor, bond_key(2)).is_err());
        assert_eq!(state.state_root(), root);
    }
}

#[test]
fn temporary_mining_pause_requires_the_same_live_approval_and_a_reversible_hold() {
    use super::super::qf1_terminal_court::{TABLE, key};
    use crate::palw_model_pause_v1::ModelPauseModeV1;
    use crate::palw_tb1::mad2_admission::{
        control::{Action, Control},
        review,
    };

    let (mut parent, p, classes) = chain_with_classes(2, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[1];
    let artifact = parent.class(&model).unwrap().artifact_root;
    let proposal = AdmissionProposal { model, artifact_root: artifact, ..admission_proposal() };
    let opening = ctx(10, 10, 10);
    let first = ctx(11, 11, 11);
    let decision = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    let cut = Some(11);
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: cut, ..Default::default() };
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let paused = |state: &PalwChainStateV2, daa| {
        state.model_mining_temporarily_paused_at_cut(model, artifact, first.block, proposal.descriptor, daa, cut)
    };
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    common_admission::record_decision(&mut b, &first, &decision).unwrap();
    common_admission::link_live_approval(&mut b, model, first.block).unwrap();
    assert!(b.state.model_mining_authorized_at_cut(model, 11, cut));
    assert!(!paused(&b.state, 11));

    let stop = Control {
        model,
        artifact,
        policy: proposal.policy,
        version: 1,
        parent: first.block,
        predecessor: None,
        sequence: 1,
        deadline: 20,
        action: Action::Stop { cause: h64(40) },
    };
    let stopped = ctx(12, 12, 12);
    common_admission::apply_safety(&mut b, &stopped, &stop).unwrap();
    assert!(!b.state.model_mining_authorized_at_cut(model, 12, cut));
    assert!(paused(&b.state, 12));
    for (root, block, descriptor, fence) in [
        (artifact, first.block, proposal.descriptor, None),
        (artifact, first.block, proposal.descriptor, Some(13)),
        (h64(41), first.block, proposal.descriptor, cut),
        (artifact, h64(42), proposal.descriptor, cut),
        (artifact, first.block, h64(43), cut),
    ] {
        assert!(!b.state.model_mining_temporarily_paused_at_cut(model, root, block, descriptor, 12, fence));
    }
    let release = Control {
        action: Action::Release { stop: stopped.block },
        sequence: 2,
        parent: stopped.block,
        predecessor: Some(stopped.block),
        ..stop
    };
    common_admission::apply_safety(&mut b, &ctx(13, 13, 13), &release).unwrap();
    assert!(b.state.model_mining_authorized_at_cut(model, 13, cut));
    assert!(!paused(&b.state, 13));

    // Read the selected rows at the exclusive review boundary and across a
    // funded pause/resume. This tests the reader, not carrier authorization.
    let review = review::Record {
        block: h64(14),
        terms: review::Terms {
            action: review::Action::Open,
            case_id: h64(44),
            model,
            artifact,
            parent: h64(13),
            predecessor: None,
            sequence: 1,
            deadline: 15,
        },
    };
    b.write_kernel_row_encoded_v1(TABLE, &key(b'Y', &model.as_bytes()), Some(&review)).unwrap();
    assert!(paused(&b.state, 14));
    assert!(!paused(&b.state, 15));
    assert!(b.state.model_mining_authorized_at_cut(model, 15, cut));
    for (generation, mode, expected) in [(1u64, ModelPauseModeV1::Paused, true), (2, ModelPauseModeV1::Active, false)] {
        let row = (model, artifact, generation, mode, h64(50 + generation));
        b.write_kernel_row_encoded_v1(TABLE, &key(b'u', &model.as_bytes()), Some(&row)).unwrap();
        assert_eq!(paused(&b.state, 15), expected);
    }

    let next = Control { parent: h64(15), predecessor: Some(h64(13)), sequence: 3, ..stop };
    common_admission::apply_safety(&mut b, &ctx(16, 16, 16), &next).unwrap();
    assert!(paused(&b.state, 16));
    let active = b.state.class(&model).unwrap().clone();
    b.write_class(model, Some(PalwClassStateV2 { status: PalwClassStatusV2::Frozen { since_daa: 16 }, ..active.clone() })).unwrap();
    assert!(!paused(&b.state, 16));
    b.write_class(model, Some(PalwClassStateV2 { artifact_root: h64(45), ..active.clone() })).unwrap();
    assert!(!paused(&b.state, 16));
    b.write_class(model, Some(active)).unwrap();
    let retired_key = [b"BMR1/retired-root/".as_slice(), artifact.as_byte_slice()].concat();
    b.write_kernel_row_encoded_v1(TABLE, &retired_key, Some(&model)).unwrap();
    assert!(!paused(&b.state, 16));
    b.write_kernel_row_encoded_v1(TABLE, &retired_key, None::<&Hash64>).unwrap();
    assert!(paused(&b.state, 16));
    let opposite = AdmissionDecision { yes: false, marker: [32; 64], ..decision };
    common_admission::record_conflict(&mut b, &ctx(17, 17, 17), &opposite).unwrap();
    assert!(!paused(&b.state, 17));
    // A stale pointer must not conceal the opposing quorum on the same anchor.
    common_admission::link_live_approval(&mut b, model, first.block).unwrap();
    assert!(!paused(&b.state, 17));
}

#[test]
fn admission_index_rows_round_trip_through_the_snapshot_resource_scanner() {
    use super::super::common_admission::{CONFLICT, FIRST_DECISION, LIVE_HEAD, NEXT_YES, PRIOR_YES, REGISTERED_HEX64_OPENING};
    use crate::palw_native_resource_v1::NativeWireReaderV1;
    let scan = |key: &[u8], bytes: &[u8]| {
        let mut frame = NativeWireReaderV1::new(bytes, bytes.len() as u64);
        super::super::qf1_terminal_court::scan_row(key, &mut frame).is_ok() && frame.remaining() == 0
    };
    for (prefix, bytes) in [
        (REGISTERED_HEX64_OPENING, borsh::to_vec(&h64(2)).unwrap()),
        (FIRST_DECISION, borsh::to_vec(&h64(3)).unwrap()),
        (PRIOR_YES, borsh::to_vec(&h64(4)).unwrap()),
        (NEXT_YES, borsh::to_vec(&h64(5)).unwrap()),
        (CONFLICT, borsh::to_vec(&(h64(6), h64(7))).unwrap()),
        (LIVE_HEAD, borsh::to_vec(&Some(h64(8))).unwrap()),
        (LIVE_HEAD, borsh::to_vec(&None::<Hash64>).unwrap()),
    ] {
        let key = [prefix, h64(1).as_byte_slice()].concat();
        assert!(scan(&key, &bytes));
        assert!(!scan(&key[..key.len() - 1], &bytes));
        assert!(!scan(&key, &bytes[..bytes.len() - 1]));
    }
}

#[test]
fn restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone() {
    use crate::palw_tb1::{
        mad2_authority::{AdmissionAuthorityReceipt, FundedRoster},
        mad2_proposal::{ModelClass, Proposal},
        mad2_quorum::VerifiedBallot,
    };
    use Qf1TerminalUpdate as Update;

    let receipt = AdmissionAuthorityReceipt { block: h64(1), marker: [2; 64], policy: h64(3), version: 1 };
    let proposal = Proposal {
        id: h64(4),
        descriptor: h64(5),
        kernel_contract: h64(6),
        requested: ModelClass::ForkDesignated,
        origin: ModelClass::Additional,
        policy: receipt.policy,
        policy_version: receipt.version,
        generation: 1,
        deadline_exclusive: 42,
    };
    let ballot = |track_generation| Update::AdmissionBallot {
        vote: VerifiedBallot { anchor: h64(7), proposal, yes: true, marker: [8; 64] },
        track_generation,
    };
    for legacy in [
        Update::AdmissionAuthority(receipt),
        Update::AdmissionOpening(proposal),
        ballot(false),
        ballot(true),
        Update::CommonAuthority { receipt, funded: None, genesis_models: vec![] },
    ] {
        assert!(common_admission::check_autonomous_authority(Some(&legacy)).is_err());
        assert!(common_admission::check_migrated_authority(Some(&legacy)).is_err());
    }

    // Test only routing to the downstream funding and signature checks.
    let enrollment = |genesis_models| Update::CommonAuthority {
        receipt,
        funded: Some(FundedRoster {
            seats: vec![],
            release_daa: 100,
            generation: (1, h64(9), h64(10), 90),
            opening: vec![],
            exposure: 1,
            authority: receipt,
        }),
        genesis_models,
    };
    let first = enrollment(vec![]);
    assert!(common_admission::check_autonomous_authority(Some(&first)).is_ok());
    assert!(common_admission::check_migrated_authority(Some(&first)).is_err());
    assert!(common_admission::check_autonomous_authority(Some(&enrollment(vec![(h64(11), h64(12))]))).is_err());
    let expiry = Update::HolderLeaseExpire(h64(13));
    for ordinary in [None, Some(&expiry)] {
        assert!(common_admission::check_autonomous_authority(ordinary).is_ok());
        assert!(common_admission::check_migrated_authority(ordinary).is_ok());
    }
}

#[test]
fn active_class_without_committee_cannot_self_admit_at_or_after_current_cut() {
    let (mut state, _, classes) = chain_with_classes(1, 1_000_000);
    install_admission_route(&mut state);
    let model = classes[0];
    assert!(state.mad2_admission_authority().is_none());
    assert!(state.model_authorized_at_cut(model, 10, Some(11)));
    assert!(!state.model_authorized_at_cut(model, 11, Some(11)));
    assert!(!state.model_authorized_at_cut(model, u64::MAX, Some(11)));
    assert!(!state.model_authorized_at_cut(model, 11, None));
}

const EXEC_FENCE_DAA: u64 = 33_520;

fn first_exec_admission_seed() -> (PalwChainStateV2, PalwStateParamsV2, PalwTransitionExtrasV1) {
    use crate::palw_bond_budget_v1::{
        PalwBondBudgetMirrorV1, PalwBondBudgetPolicyV1, first_lead, palw_model_bond_allocation_estimate_v1,
    };
    let (mut parent, params, classes) = chain_with_classes(2, 1_000_000);
    let model = classes[1];
    parent.tir_classes.insert(model, crate::palw_tir_admission_v1::PalwTirClassRecordV1::test_row_v1(model));
    let mirror = PalwBondBudgetMirrorV1 {
        from_daa: 18_400,
        policy: PalwBondBudgetPolicyV1::unapproved_probe_v1(),
        allocation: Some((18_400, palw_model_bond_allocation_estimate_v1())),
    };
    let fence = first_lead::Testnet12Fence {
        prior_params: crate::Hash::from_u64_word(1),
        prior_schedule: crate::Hash::from_u64_word(2),
        genesis: h64(3),
        activation_daa: EXEC_FENCE_DAA,
        openings: [None; 7],
        exec_history: Some(first_lead::ExecHistory {
            selected_block: h64(4),
            through_daa: EXEC_FENCE_DAA - 1,
            census: h64(5),
            unused_mask: 0,
        }),
    };
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, current_protocol_cut: Some(10), ..Default::default() };
    let mut params = params.with_bond_budget(Some(mirror));
    params.first_lead_testnet12 = Some(fence);
    params.first_lead_policy = Some(first_lead::Policy {
        activation: 18_400,
        epoch_daa: 720,
        epoch_reward_limit: 100,
        dedicated_leads: 1,
        dedicated_reward: 5,
        lead_reward: 5,
        lifetime_daa: 720,
        budget_digest: params.bond_budget().unwrap().policy.digest(),
    });
    (parent, params, extras)
}

fn first_exec_admission_fixture() -> (PalwChainStateV2, PalwStateParamsV2, PalwTransitionExtrasV1) {
    use crate::palw_bond_budget_v1::{PalwAllocationEpochV1, PalwAllocationWeightV1, PalwBondBudgetStateV1, first_exec};
    let (mut parent, params, extras) = first_exec_admission_seed();
    install_admission_route(&mut parent);
    let mirror = params.bond_budget().unwrap();
    let fence = params.first_lead_testnet12.unwrap();
    let mut book = PalwBondBudgetStateV1::new(mirror.from_daa, &mirror.policy);
    book.header.allocation = Some(PalwAllocationEpochV1 {
        index: mirror.allocation_epoch_at(EXEC_FENCE_DAA).unwrap(),
        start_daa: EXEC_FENCE_DAA,
        sum_a: PalwAllocationWeightV1::ZERO,
        accrued_sompi: 0,
    });
    first_exec::tick(&mut book, &parent, mirror, fence, 5, EXEC_FENCE_DAA, extras.current_protocol_cut, 0, &mut vec![]).unwrap();
    parent.bond_budget = Some(book);
    (parent, params, extras)
}

#[test]
fn first_exec_active_parent_cannot_recreate_a_missing_pool_at_a_later_boundary() {
    let (mut parent, params, extras) = first_exec_admission_fixture();
    parent.last_point = Some(ctx(10, EXEC_FENCE_DAA, 10));
    assert!(params.first_exec_schedule().unwrap().exec_state_matches(EXEC_FENCE_DAA, &parent));
    parent.bond_budget.as_mut().unwrap().models.clear();
    assert!(!params.first_exec_schedule().unwrap().exec_state_matches(EXEC_FENCE_DAA, &parent));
    for daa in [EXEC_FENCE_DAA, EXEC_FENCE_DAA + 720, EXEC_FENCE_DAA + 3 * 720 + 1] {
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        assert!(matches!(
            super::super::palw_bond_budget_fold_v1::tick_bond_budget_v1(&mut builder, &ctx(11, daa, 11)),
            Err(PalwStateV2Error::DeltaMismatch("missing or stale parent first EXEC pool"))
        ));
        assert!(builder.entries.is_empty());
        assert_eq!(builder.state.bond_budget(), parent.bond_budget());
    }
}

#[test]
fn first_exec_yes_protects_only_its_original_registration_window_without_live_voters() {
    use super::super::qf1_terminal_court::{TABLE, fold_terminal_court, key};
    use crate::palw_tb1::mad2_admission::registration::RegistrationOpening;
    let (parent, params, extras) = first_exec_admission_fixture();
    let opening = ctx(10, EXEC_FENCE_DAA, 10);
    let ballot = ctx(11, EXEC_FENCE_DAA + 1, 11);
    let end = EXEC_FENCE_DAA + 10;
    let proposal = AdmissionProposal { deadline_exclusive: end, ..admission_proposal() };
    let model = proposal.model;
    let anchor = opening.block;
    let mut network = crate::config::params::palw_t12_shipped_params();
    network.palw_first_lead_t12 = params.first_lead_testnet12;
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    let yes = AdmissionDecision { anchor, proposal, yes: true, marker: [31; 64] };
    common_admission::record_decision(&mut b, &ballot, &yes).unwrap();
    assert!(b.state.mad2_admission_authority().is_none());
    let root = b.state.state_root();
    let retry = AdmissionProposal { proposal_id: h64(77), generation: 2, deadline_exclusive: end + 10, ..proposal };
    let update = || Qf1TerminalUpdate::CommonOpening(Box::new(retry), RegistrationOpening::NewRegistration);
    for now in [ballot.daa_score, end - 1] {
        assert!(b.state.preflight_model_addition(&network, model, now).is_err());
        assert!(b.state.preflight_model_addition(&network, h64(99), now).is_ok());
        assert!(common_admission::check_fold_addition(&b, h64(99), now).is_ok());
        assert!(fold_terminal_court(&mut b, None, &ctx(12, now, 12), update()).is_err());
        assert_eq!(b.state.state_root(), root);
        assert!(b.state.first_exec_plan_live(model, anchor, now));
    }
    let mut missing = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    missing.write_kernel_row(TABLE, key(b'o', &model.as_bytes()), None).unwrap();
    assert!(missing.state.preflight_model_addition(&network, model, end - 1).is_err());
    assert!(common_admission::check_fold_addition(&missing, model, end - 1).is_err());
    drop(missing);
    assert!(b.state.preflight_model_addition(&network, model, end).is_ok());
    for invalid in [
        AdmissionProposal { generation: 1, ..retry },
        AdmissionProposal { proposal_id: proposal.proposal_id, ..retry },
        AdmissionProposal { deadline_exclusive: end, ..retry },
    ] {
        let stale = Qf1TerminalUpdate::CommonOpening(Box::new(invalid), RegistrationOpening::NewRegistration);
        assert!(fold_terminal_court(&mut b, None, &ctx(13, end, 13), stale).is_err());
        assert_eq!(b.state.state_root(), root);
    }
    fold_terminal_court(&mut b, None, &ctx(13, end, 13), update()).unwrap();
    assert!(!b.state.first_exec_plan_live(model, anchor, end));
    assert!(!b.state.first_exec_plan_live(model, h64(13), end));
    assert_eq!(b.state.first_exec_proposal_deadline(model, h64(13), end), None);
}

#[test]
fn first_exec_plan_follows_the_selected_proposal_through_vote_and_registration_wait() {
    let (parent, params, extras) = first_exec_admission_fixture();
    let opening = ctx(10, EXEC_FENCE_DAA, 10);
    let ballot = ctx(11, EXEC_FENCE_DAA + 1, 11);
    let end = EXEC_FENCE_DAA + 10;
    let proposal = AdmissionProposal { deadline_exclusive: end, ..admission_proposal() };
    let model = proposal.model;
    let anchor = opening.block;
    let initial = &parent.bond_budget().unwrap().models;
    let mut legacy = params.clone();
    let fence = legacy.first_lead_testnet12.as_mut().unwrap();
    fence.activation_daa = EXEC_FENCE_DAA - 1;
    fence.exec_history = None;
    let mut old = TransitionBuilder::new(&parent, &legacy, false, false, false, false, &extras);
    common_admission::record_opening(&mut old, &opening, &proposal).unwrap();
    assert_eq!(&old.state.bond_budget().unwrap().models, initial);
    let legacy_vote = AdmissionDecision { anchor, proposal, yes: true, marker: [31; 64] };
    common_admission::record_decision(&mut old, &ballot, &legacy_vote).unwrap();
    assert!(common_admission::check_fold_addition(&old, model, end - 1).is_ok());
    assert_eq!(&old.state.bond_budget().unwrap().models, initial);

    for yes in [false, true] {
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
        let planned = b.state.bond_budget().unwrap().models.clone();
        assert_eq!(planned.len(), initial.len() + 2);
        assert_eq!(b.state.first_exec_proposal_deadline(model, anchor, end - 1), Some(end));
        assert_eq!(b.state.first_exec_proposal_deadline(model, anchor, end), None);
        assert_eq!(b.state.first_exec_proposal_deadline(h64(99), anchor, end - 1), None);
        assert_eq!(b.state.first_exec_proposal_deadline(model, ballot.block, end - 1), None);
        assert!(b.state.first_exec_plan_live(model, anchor, end - 1));
        assert!(!b.state.first_exec_plan_live(model, anchor, end));
        assert!(!b.state.first_exec_plan_live(model, ballot.block, end - 1));
        assert!(!b.state.first_exec_plan_live(h64(99), anchor, end - 1));
        let vote = AdmissionDecision { anchor, proposal, yes, marker: [31; 64] };
        common_admission::record_decision(&mut b, &ballot, &vote).unwrap();
        assert!(b.state.common_admission_pending(anchor, ballot.daa_score).is_none());
        assert_eq!(b.state.first_exec_plan_live(model, anchor, end - 1), yes);
        assert_eq!(b.state.first_exec_proposal_deadline(model, anchor, end - 1), yes.then_some(end));
        assert!(!b.state.first_exec_plan_live(model, anchor, end));
        assert_eq!(&b.state.bond_budget().unwrap().models, if yes { &planned } else { initial });
        if yes {
            // A restored budget with a YES awaiting registration survives the
            // pre-block tick until the exact exclusive boundary.
            let bytes = borsh::to_vec(b.state.bond_budget().unwrap()).unwrap();
            let mut book = borsh::from_slice::<crate::palw_bond_budget_v1::PalwBondBudgetStateV1>(&bytes).unwrap();
            for now in [end - 1, end] {
                crate::palw_bond_budget_v1::first_exec::tick(
                    &mut book,
                    &b.state,
                    params.bond_budget().unwrap(),
                    params.first_lead_testnet12.unwrap(),
                    5,
                    now,
                    extras.current_protocol_cut,
                    0,
                    &mut vec![],
                )
                .unwrap();
                assert_eq!(&book.models, if now == end { initial } else { &planned });
            }
            let opposite = AdmissionDecision { yes: false, marker: [32; 64], ..vote };
            common_admission::record_conflict(&mut b, &ctx(12, end - 1, 12), &opposite).unwrap();
            assert!(!b.state.first_exec_plan_live(model, anchor, end - 1));
            assert_eq!(b.state.first_exec_proposal_deadline(model, anchor, end - 1), Some(end));
            assert!(common_admission::check_fold_addition(&b, model, end - 1).is_ok());
        }
        let next = ctx(13, end, 13);
        let retry = AdmissionProposal { proposal_id: h64(77), generation: 2, deadline_exclusive: end + 10, ..proposal };
        common_admission::record_opening(&mut b, &next, &retry).unwrap();
        assert!(!b.state.first_exec_plan_live(model, next.block, end));
        assert_eq!(&b.state.bond_budget().unwrap().models, if yes { &planned } else { initial });
    }
}

#[test]
fn first_exec_plan_is_prospective_and_only_a_first_non_migrating_hex64_listing_can_convert_it() {
    use super::super::qf1_terminal_court::{TABLE, fold_terminal_court, key};
    use crate::palw_model_market_v1::moe3::MarketAmounts;
    use crate::palw_tb1::mad2_admission::{
        control::{Action, Control},
        registration::RegistrationOpening,
    };
    let (parent, params, extras) = first_exec_admission_fixture();
    let initial = &parent.bond_budget().unwrap().models;
    let opening = ctx(10, EXEC_FENCE_DAA, 10);
    let ballot = ctx(11, EXEC_FENCE_DAA + 1, 11);
    let model = h64(2);
    let artifact_root = parent.class(&model).unwrap().artifact_root;
    let proposal = AdmissionProposal { model, artifact_root, deadline_exclusive: EXEC_FENCE_DAA + 10, ..admission_proposal() };
    let hex64_update = || Qf1TerminalUpdate::CommonOpening(Box::new(proposal), RegistrationOpening::RegisteredHex64);
    for (daa, hex64, legacy) in [(EXEC_FENCE_DAA - 1, true, false), (EXEC_FENCE_DAA, false, false), (EXEC_FENCE_DAA, true, true)] {
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let point = ctx(9, daa, 9);
        if legacy {
            moe3_migration::close_unused_whole_market(&mut b, &point, model).unwrap();
        }
        let update = if hex64 {
            hex64_update()
        } else {
            Qf1TerminalUpdate::CommonOpening(Box::new(proposal), RegistrationOpening::NewRegistration)
        };
        fold_terminal_court(&mut b, None, &point, update).unwrap();
        assert_eq!(&b.state.bond_budget().unwrap().models, initial);
    }
    let mut existing = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    existing.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&MarketAmounts::at_registration())).unwrap();
    fold_terminal_court(&mut existing, None, &opening, hex64_update()).unwrap();
    assert_eq!(&existing.state.bond_budget().unwrap().models, initial);

    for stop in [false, true] {
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        fold_terminal_court(&mut b, None, &opening, hex64_update()).unwrap();
        assert!(b.state.first_exec_plan_live(model, opening.block, opening.daa_score));
        assert_eq!(b.state.bond_budget().unwrap().models.len(), initial.len() + 2);
        if stop {
            let control = Control {
                model,
                artifact: artifact_root,
                policy: proposal.policy,
                version: 1,
                parent: opening.block,
                predecessor: None,
                sequence: 1,
                deadline: proposal.deadline_exclusive,
                action: Action::Stop { cause: h64(40) },
            };
            common_admission::apply_safety(&mut b, &ballot, &control).unwrap();
        } else {
            let vote = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
            // The accounting fixture starts at the decision fold. Only the
            // separate quorum verifier can construct a VerifiedAdmission.
            common_admission::record_decision(&mut b, &ballot, &vote).unwrap();
            assert!(b.state.moe3_market(model).is_some());
            assert_eq!(b.state.first_lead_market_position(model), Some(0));
            assert_eq!(b.state.bond_budget().unwrap().models.len(), initial.len() + 1);
        }
        assert!(!b.state.first_exec_plan_live(model, opening.block, ballot.daa_score));
    }
}

#[test]
fn qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa() {
    use super::super::qf1_terminal_court::{TABLE, fold_terminal_court, key};
    use crate::palw_tb1::mad2_admission::{
        control::{Action, Control}, registration::{RegistrationOpening, active_kernel},
    };
    let (parent, params, extras) = first_exec_admission_fixture();
    let model = h64(2);
    let network = crate::config::params::palw_t12_shipped_params();
    let daa = EXEC_FENCE_DAA;
    let kernel_contract = active_kernel(&network, daa).unwrap();
    let artifact = parent.class(&model).unwrap().artifact_root;
    let opening = ctx(10, daa, 10);
    let ballot = ctx(11, daa, 11);
    let proposal = AdmissionProposal {
        model, artifact_root: artifact, kernel_contract, deadline_exclusive: daa + 10, ..admission_proposal()
    };
    let current = |s: &PalwChainStateV2| s.paid_model_input_at(&network, model, daa).unwrap();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    let update = Qf1TerminalUpdate::CommonOpening(Box::new(proposal), RegistrationOpening::RegisteredHex64);
    fold_terminal_court(&mut b, None, &opening, update).unwrap();
    assert!(b.state.paid_kernel_matches(&network, model, daa, kernel_contract));
    assert_eq!(current(&b.state), None);
    let yes = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    let mut rejected = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    common_admission::record_decision(&mut rejected, &ctx(12, daa, 11), &AdmissionDecision { yes: false, ..yes }).unwrap();
    assert_eq!(current(&rejected.state), None);
    drop(rejected);
    common_admission::record_decision(&mut b, &ballot, &yes).unwrap();
    assert!(b.state.mad2_admission_authority().is_none());
    let expected = Some((ballot.block, proposal.descriptor));
    assert_eq!(current(&b.state), expected);
    assert_eq!(b.state.paid_model_input_at(&network, model, proposal.deadline_exclusive).unwrap(), expected);
    let mut unsupported = network.clone();
    unsupported.palw_tir_v1 = None;
    assert_eq!(b.state.paid_model_input_at(&unsupported, model, daa).unwrap(), None);
    let mut missing = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    missing.write_kernel_row(TABLE, key(b'l', &proposal.proposal_id.as_bytes()), None).unwrap();
    assert_eq!(current(&missing.state), None);
    drop(missing);
    let mut changed = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    let wrong = AdmissionDecision { proposal: AdmissionProposal { kernel_contract: h64(88), ..proposal }, ..yes };
    changed.write_kernel_row_encoded_v1(TABLE, &key(b'k', &ballot.block.as_bytes()), Some(&wrong)).unwrap();
    assert_eq!(current(&changed.state), None);
    changed.write_kernel_row(TABLE, key(b'k', &ballot.block.as_bytes()), None).unwrap();
    assert_eq!(current(&changed.state), None);
    drop(changed);
    let mut stopped = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    let control = Control {
        model, artifact, policy: proposal.policy, version: 1, parent: ballot.block, predecessor: None,
        sequence: 1, deadline: proposal.deadline_exclusive, action: Action::Stop { cause: h64(40) },
    };
    common_admission::apply_safety(&mut stopped, &ctx(13, daa, 12), &control).unwrap();
    assert_eq!(current(&stopped.state), None);
    assert_eq!(stopped.state.common_admission_decision(ballot.block), Some(yes));
    assert_eq!(current(&b.state), expected);
}

#[test]
fn first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop() {
    use super::super::qf1_terminal_court::{TABLE, fold_terminal_court, key};
    use crate::palw_tb1::mad2_admission::{control::{Action, Control}, registration::RegistrationOpening};
    let (parent, params, extras) = first_exec_admission_fixture();
    let model = h64(2);
    let artifact_root = parent.class(&model).unwrap().artifact_root;
    let opening = ctx(10, EXEC_FENCE_DAA, 10);
    let ballot = ctx(11, EXEC_FENCE_DAA + 1, 11);
    let mut proposal = AdmissionProposal { model, artifact_root, deadline_exclusive: EXEC_FENCE_DAA + 10, ..admission_proposal() };
    proposal.readout.final_norm = u16::MAX;
    proposal.readout.scales.fill(Hash64::default());
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    let update = Qf1TerminalUpdate::CommonOpening(Box::new(proposal), RegistrationOpening::RegisteredHex64);
    fold_terminal_court(&mut b, None, &opening, update).unwrap();
    let rank = |s: &PalwChainStateV2| s.first_exec_opening_ranks().unwrap().get(&model).copied();
    assert_eq!(rank(&b.state), None);
    let yes = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    common_admission::record_decision(&mut b, &ballot, &yes).unwrap();
    assert_eq!(rank(&b.state), Some(7));
    let original = b.state.bond_budget().unwrap().models.clone();
    let no = AdmissionDecision { yes: false, marker: [32; 64], ..yes };
    common_admission::record_conflict(&mut b, &ctx(12, EXEC_FENCE_DAA + 2, 12), &no).unwrap();
    assert!(!b.state.model_mining_authorized_at_cut(model, EXEC_FENCE_DAA + 2, extras.current_protocol_cut));
    assert_eq!(rank(&b.state), Some(7));
    let next = ctx(13, EXEC_FENCE_DAA + 3, 13);
    let retry = AdmissionProposal { proposal_id: h64(77), generation: 2, ..proposal };
    common_admission::record_opening(&mut b, &next, &retry).unwrap();
    let reapproval = AdmissionDecision { anchor: next.block, proposal: retry, yes: true, marker: [33; 64] };
    let accepted = ctx(14, EXEC_FENCE_DAA + 4, 14);
    common_admission::record_decision(&mut b, &accepted, &reapproval).unwrap();
    assert_eq!(rank(&b.state), Some(7));
    let control = Control {
        model, artifact: artifact_root, policy: proposal.policy, version: 1, parent: accepted.block, predecessor: None,
        sequence: 1, deadline: proposal.deadline_exclusive, action: Action::Stop { cause: h64(40) },
    };
    let stopped = ctx(15, EXEC_FENCE_DAA + 5, 15);
    common_admission::apply_safety(&mut b, &stopped, &control).unwrap();
    assert_eq!(rank(&b.state), Some(7));
    assert_eq!(b.state.bond_budget().unwrap().models, original);
    // The legacy fixture permits a scoped release, unlike autonomous governance.
    let resumed = ctx(16, EXEC_FENCE_DAA + 6, 16);
    let release = Control {
        action: Action::Release { stop: stopped.block }, sequence: 2, parent: stopped.block,
        predecessor: Some(stopped.block), ..control
    };
    common_admission::apply_safety(&mut b, &resumed, &release).unwrap();
    assert!(b.state.model_mining_authorized_at_cut(model, resumed.daa_score, extras.current_protocol_cut));
    assert_eq!(rank(&b.state), Some(7));
    assert_eq!(b.state.bond_budget().unwrap().models, original);

    assert_eq!(b.state.first_exec_selected_opening(model), Some((0, opening.block, ballot.block, ballot.block)));
    // A current YES or market row alone cannot replace the opening evidence.
    for id in [
        key(b'l', &proposal.proposal_id.as_bytes()),
        key(b'k', &ballot.block.as_bytes()),
        key(b'n', &model.as_bytes()),
        [common_admission::OPENING_PREFIX, model.as_byte_slice()].concat(),
    ] {
        let mut lost = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        lost.write_kernel_row(TABLE, id, None).unwrap();
        assert_eq!(rank(&lost.state), None);
        assert_eq!(lost.state.first_exec_selected_opening(model), None);
    }
    let mut genesis = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
    genesis.write_kernel_row_encoded_v1(TABLE, &key(b'z', &model.as_bytes()), Some(&artifact_root)).unwrap();
    assert_eq!(rank(&genesis.state), None);
    drop(genesis);
    let active = [moe3_migration::ACTIVE, model.as_byte_slice()].concat();
    b.write_kernel_row_encoded_v1(TABLE, &active, Some(&accepted.block)).unwrap();
    assert_eq!(rank(&b.state), None);
}

#[test]
fn first_exec_selected_ledger_funds_and_reverses_mad2_yes_no_and_expiry() {
    exercise_first_exec_opening(false);
}

#[test]
fn genesis_first_exec_reads_only_the_exact_opening_and_discards_stale_visits() {
    exercise_first_exec_opening(true);
}

fn exercise_first_exec_opening(fresh: bool) {
    use crate::{
        palw_kernel_route_v1::PalwKernelRouteExtrasV1,
        palw_tb1::{
            mad2_admission::{self as mad2, registration::RegistrationOpening},
            mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
        },
        palw_user_status_v1::palw_model_allocation_json_v1,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::Transaction,
    };
    use libcrux_ml_dsa::ml_dsa_87;

    let (seed, mut params, mut extras) = first_exec_admission_seed();
    if fresh {
        params.first_lead_testnet12 = None;
        params.genesis_exec = Some(crate::palw_bond_budget_v1::first_exec::GenesisExec {
            activation_daa: EXEC_FENCE_DAA, reward_sompi: 5, slots: 1,
        });
    }
    let params = params.with_worker_carve_permille(1000).unwrap();
    let network = [42; 64];
    extras.kernel_route =
        Some(PalwKernelRouteExtrasV1 { network_domain: Hash64::from_bytes(network), ruleset_digest: h64(2), ..Default::default() });
    let fold = |parent: &PalwChainStateV2, point: PalwBlockContextV2, update: Option<Qf1TerminalUpdate>| {
        let replay = PositiveCaseReplayInputV2 {
            selected_parent: parent.last_point().unwrap().block,
            live_case_cap: 0,
            load: &mut |_, _| unreachable!("no positive cases in the admission fixture"),
        };
        let (state, delta, skipped, _) = apply_palw_transition_retained_v8(
            parent,
            &params,
            None,
            &point,
            &[],
            PalwBlockWorkV3::None,
            &[],
            Hash64::default(),
            false,
            false,
            false,
            false,
            &extras,
            replay,
            None,
            update,
        )
        .unwrap();
        assert!(skipped.is_empty());
        let back = revert_delta_v2(&state, &delta, &params).unwrap();
        assert_eq!(back.state_root(), parent.state_root());
        assert_eq!(back.bond_budget(), parent.bond_budget());
        let redo = apply_delta_v2(&back, &delta, &params).unwrap();
        assert_eq!(redo.state_root(), state.state_root());
        assert_eq!(redo.bond_budget(), state.bond_budget());
        redo
    };
    let pool = |state: &PalwChainStateV2| {
        let tip = state.last_point().unwrap();
        let view = palw_model_allocation_json_v1(state, &params, None, tip.daa_score).unwrap();
        assert_eq!(view["tipBlock"], tip.block.to_string());
        view["firstExecPool"].clone()
    };

    let keys = (1..=4).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
    let authority_point = ctx(4, EXEC_FENCE_DAA - 1, 2);
    let authority = AdmissionAuthorityReceipt {
        block: authority_point.block,
        marker: roster_marker(network, 7, 1, keys.iter().map(|key| key.verification_key.as_slice())),
        policy: admission_proposal().policy,
        version: 1,
    };
    let enrolled = fold(
        &seed,
        authority_point,
        Some(Qf1TerminalUpdate::CommonAuthority { receipt: authority, funded: None, genesis_models: vec![] }),
    );
    assert_eq!(enrolled.mad2_admission_authority(), Some(authority));
    assert!(pool(&enrolled).is_null());

    let carrier_params = crate::config::params::palw_t12_shipped_params();
    let end = EXEC_FENCE_DAA + 10;
    let opening = ctx(5, EXEC_FENCE_DAA, 3);
    let model = h64(2);
    let proposal = AdmissionProposal {
        model,
        artifact_root: enrolled.class(&model).unwrap().artifact_root,
        deadline_exclusive: end,
        kernel_contract: mad2::registration::active_kernel(&carrier_params, opening.daa_score).unwrap(),
        ..admission_proposal()
    };
    let tx = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
    let accepted = mad2::opening(&[tx(proposal.evidence_payload().unwrap())], authority, opening.daa_score).unwrap();
    // The fixture supplies the typed result of registered-class disclosure
    // validation. Ballot carriers below go through the quorum verifier.
    let opened =
        fold(&enrolled, opening, Some(Qf1TerminalUpdate::CommonOpening(Box::new(accepted), RegistrationOpening::RegisteredHex64)));
    let first = pool(&opened);
    assert_eq!(first["planned"][0]["anchor"], opening.block.to_string());
    assert_eq!(first["planned"][0]["model"], model.to_string());
    assert_eq!(first["planned"][0]["deadlineExclusiveDaa"], end);
    assert_eq!(first["planned"][0]["fundedSompi"], 0);
    let partial = fold(&opened, PalwBlockContextV2 { subsidy: 3, ..ctx(6, end - 1, 4) }, None);
    assert_eq!(pool(&partial)["planned"][0]["fundedSompi"], 3);
    assert!(!partial.model_mining_authorized_at_cut(model, end - 1, extras.current_protocol_cut));

    // Identical selected parent and DAA. The pre-object worker carve
    // completes the price before this block accepts its verified decision.
    let verify = |state: &PalwChainStateV2, terms: AdmissionProposal, anchor: Hash64, yes: bool, daa: u64| {
        let message = mad2::ballot(terms.commitment(authority), anchor, yes);
        let mut wire = mad2::QUORUM_TAG.to_vec();
        wire.extend_from_slice(&7u64.to_be_bytes());
        wire.extend_from_slice(&1u32.to_be_bytes());
        for key in &keys {
            wire.extend_from_slice(key.verification_key.as_slice());
        }
        wire.extend_from_slice(anchor.as_byte_slice());
        wire.push(u8::from(yes));
        for (slot, key) in keys[..3].iter().enumerate() {
            let signature = ml_dsa_87::sign(&key.signing_key, &message, mad2::SIGN_DOMAIN, [88; 32]).unwrap();
            wire.extend_from_slice(&(slot as u32).to_be_bytes());
            wire.extend_from_slice(signature.as_slice());
        }
        state
            .common_admission_update(&[tx(wire)], network, daa, &carrier_params, |_, _| {
                unreachable!("a quorum publication carries no registration")
            })
            .map(|(_, update)| update)
    };
    let last = |block| PalwBlockContextV2 { subsidy: 2, ..ctx(block, end - 1, 5) };
    let branch = |block, yes| {
        let update = verify(&partial, proposal, opening.block, yes, end - 1).unwrap();
        fold(&partial, last(block), Some(update))
    };
    let yes = branch(7, true);
    let no = branch(8, false);
    let pending = fold(&partial, last(9), None);
    assert!(verify(&partial, proposal, opening.block, true, end).is_none());
    assert_eq!(pool(&pending)["planned"][0]["fundedSompi"], 5);
    let expired = fold(&pending, ctx(10, end, 6), None);
    assert_eq!(expired.latest_admission_status(model, end).unwrap().state, "EXPIRED_UNDECIDED");
    assert_eq!(no.latest_admission_status(model, end - 1).unwrap().state, "REJECTED_BY_VOTE");
    for (state, block) in [(&no, 11), (&expired, 16)] {
        let released = pool(state);
        assert_eq!(released["planned"], serde_json::json!([]));
        assert_eq!(released["deductedSompi"], 0);
        assert_eq!(released["refundedSompi"], 5);
        // The full EXEC refund returns to gross. Without the T12 fence
        // the fixture's Lead allocation still reserves 5 out of 100.
        let gross = state.bond_budget().unwrap().header.allocation.unwrap().accrued_sompi;
        assert_eq!(gross, 5);
        assert_eq!(released["ordinaryAccruedSompi"], if fresh { gross * 95 / 100 } else { gross });
        assert_eq!(released["count"], 0);
        assert!(state.moe3_market(model).is_none());
        assert_eq!(pool(&fold(state, ctx(block, end + 1, 7), None)), released);
    }
    assert!(yes.model_mining_authorized_at_cut(model, end, extras.current_protocol_cut));
    assert_eq!(yes.first_lead_market_position(model), Some(0));
    let assigned = pool(&yes);
    assert_eq!(assigned["planned"], serde_json::json!([]));
    assert_eq!(assigned["deductedSompi"], 5);
    assert_eq!(assigned["refundedSompi"], 0);
    assert_eq!(assigned["ordinaryAccruedSompi"], 0);
    assert_eq!(assigned["count"], 1);
    assert_eq!(assigned["models"][0]["model"], model.to_string());
    assert_eq!(assigned["models"][0]["fundedSompi"], 5);
    assert_eq!(assigned["models"][0]["status"], "waitingForJointReady");
    assert_eq!(assigned["models"][0]["budgetReady"], false);
    let measurement = &assigned["models"][0]["measurement"];
    assert_eq!(measurement["A"]["block"], last(7).block.to_string());
    assert_eq!(measurement["A"]["proposalBlock"], opening.block.to_string());
    assert_eq!(measurement["A"]["marketPosition"], 0);
    assert_eq!(measurement["A"]["blueScore"], 5);
    assert!(measurement["P"].is_null() && measurement["J"].is_null());
    // A new block at the same DAA is not the YES. Without its header
    // retain the opening identity but do not borrow the new tip's clock.
    let later = fold(&yes, ctx(12, end - 1, 6), None);
    let pruned = pool(&later);
    assert_eq!(pruned["models"][0]["measurement"]["A"]["block"], last(7).block.to_string());
    assert!(pruned["models"][0]["measurement"]["A"]["blueScore"].is_null());
    let recovered = crate::palw_user_status_v1::palw_model_allocation_with_history_v1(
        &later, &params, None, end - 1, None, |id| (id == last(7).block).then_some((end - 1, 5)), |_, _, _| None,
    ).unwrap();
    // The assessment identifies the selected tip. Recovering A must not
    // substitute the YES block's tip for that of its child.
    let at_tip = |mut expected: serde_json::Value, point: PalwBlockContextV2| {
        if fresh {
            let view = &mut expected["models"][0]["measurement"]["assessment"];
            view["selectedTip"] = serde_json::json!(point.block.to_string());
            view["selectedBlueScore"] = serde_json::json!(point.blue_score);
            view["selectedDaa"] = serde_json::json!(point.daa_score);
        }
        expected
    };
    assert_eq!(recovered["firstExecPool"], at_tip(assigned.clone(), ctx(12, end - 1, 6)));
    let read = |reader: &crate::palw_user_status_v1::FirstExecHistoryV1<'_>| {
        let doc = crate::palw_user_status_v1::palw_model_allocation_with_anchors_v1(
            &later, &params, Some(&model), end - 1, None, |id| (id == last(7).block).then_some((end - 1, 5)),
            |_, _, _| None, Some(reader),
        ).unwrap();
        doc["firstExecPool"]["models"][0]["measurement"].clone()
    };
    if fresh {
        let child = later.last_point().unwrap().block;
        let selected = read(&|tip, block, visit| {
            assert_eq!((tip, block), (child, last(7).block));
            visit(&yes, Some(child))
        });
        assert_eq!(selected["openingBudget"]["stateRoot"], yes.state_root().to_string());
        assert_eq!(selected["openingBudget"]["fundedSompi"], 5);
        assert_eq!(selected["openingBudget"]["budgetReady"], false);
        assert!(selected["additionalBudgetDaa"].is_null() && selected["P"].is_null() && selected["J"].is_null());
        let stale = read(&|_, _, visit| {
            visit(&yes, Some(child))?;
            Err(std::io::ErrorKind::WouldBlock.into())
        });
        assert_eq!(stale["openingBudgetReason"], "selectedOpeningUnavailable");
        assert!(stale["openingBudget"].is_null());
        for bad in [
            read(&|_, _, visit| visit(&later, Some(child))),
            read(&|_, _, visit| visit(&no, Some(child))),
            read(&|_, _, visit| visit(&yes, None)),
            read(&|_, _, _| Ok(())),
            read(&|_, _, visit| { visit(&yes, Some(child))?; visit(&yes, Some(child)) }),
        ] {
            assert_eq!(bad["openingBudgetReason"], "inconsistentSelectedOpening");
            assert!(bad["openingBudget"].is_null() && bad["P"].is_null());
        }
    } else {
        assert_eq!(read(&|_, _, _| panic!("migration must not use the Genesis reader")), *measurement);
    }
    let next = ctx(17, end, 7);
    assert_eq!(pool(&fold(&later, next, None)), at_tip(pruned, next));

    // A YES for a new registration has no listing to consume the plan.
    // It survives the decision block but cannot reset the original deadline.
    let another = ctx(13, EXEC_FENCE_DAA, 3);
    let terms = AdmissionProposal { model: h64(21), artifact_root: h64(22), proposal_id: h64(41), ..proposal };
    let pending =
        fold(&enrolled, another, Some(Qf1TerminalUpdate::CommonOpening(Box::new(terms), RegistrationOpening::NewRegistration)));
    let vote = verify(&pending, terms, another.block, true, end - 1).unwrap();
    let approved = fold(&pending, PalwBlockContextV2 { subsidy: 5, ..ctx(14, end - 1, 4) }, Some(vote));
    assert_eq!(approved.latest_admission_status(terms.model, end - 1).unwrap().state, "BFT_APPROVED");
    assert!(approved.moe3_market(terms.model).is_none());
    assert_eq!(pool(&approved)["planned"][0]["fundedSompi"], 5);
    let expired = fold(&approved, ctx(15, end, 5), None);
    assert_eq!(pool(&expired), pool(&no));
}

#[test]
fn autonomous_restore_requires_each_stop_id_and_its_original_owner() {
    use crate::palw_state_v2::qf1_terminal_court::{TABLE, key};
    use crate::palw_tb1::mad2_admission::control::{Action, Control};

    let (mut parent, p, classes) = chain_with_classes(2, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[1];
    let artifact = parent.class(&model).unwrap().artifact_root;
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(10), ..Default::default() };
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let first = ctx(11, 11, 11);
    let second = ctx(12, 12, 12);
    let stop = Control {
        model, artifact, policy: h64(28), version: 1, parent: h64(10), predecessor: None,
        sequence: 1, deadline: 20, action: Action::Stop { cause: h64(40) },
    };
    common_admission::apply_safety(&mut b, &first, &stop).unwrap();
    common_admission::apply_safety(&mut b, &second, &Control {
        parent: first.block, sequence: 2, predecessor: Some(first.block), ..stop
    }).unwrap();
    let root = b.state.state_root();
    assert!(b.state.check_genesis_market_history(&[], true).is_ok());
    assert!(b.state.check_genesis_market_history(&[], false).is_err());
    assert_eq!(b.state.model_safety_predecessor(model), Some((Some(second.block), 3)));
    let head = key(b's', &model.as_bytes());
    let prior = key(b't', &first.block.as_bytes());
    for (k, row) in [
        (prior.clone(), None),
        (prior.clone(), Some(borsh::to_vec(&(model, false)).unwrap())),
        (prior, Some(borsh::to_vec(&(classes[0], true)).unwrap())),
        (head.clone(), None),
        (head.clone(), Some(borsh::to_vec(&(second.block, 2u64, 0u64)).unwrap())),
        (head, Some(borsh::to_vec(&(h64(90), 2u64, 2u64)).unwrap())),
    ] {
        let mut altered = TransitionBuilder::new(&b.state, &p, false, false, false, false, &extras);
        altered.write_kernel_row(TABLE, k, row).unwrap();
        assert!(altered.state.check_genesis_market_history(&[], true).is_err());
    }
    assert_eq!(b.state.state_root(), root);
    assert!(b.state.common_model_stopped(model));
    assert!(!parent.common_model_stopped(model));
}

#[test]
fn malformed_safety_head_never_restarts_the_stop_sequence_or_enables_mining() {
    use crate::palw_state_v2::qf1_terminal_court::{TABLE, key};

    let (mut parent, p, classes) = chain_with_classes(1, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[0];
    let artifact = parent.class(&model).unwrap().artifact_root;
    let extras = PalwTransitionExtrasV1::default();
    for row in [
        vec![0],
        borsh::to_vec(&(h64(10), 0u64, 0u64)).unwrap(),
        borsh::to_vec(&(h64(10), 1u64, 0u64)).unwrap(),
        borsh::to_vec(&(h64(10), 1u64, 2u64)).unwrap(),
    ] {
        let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
        b.write_kernel_row_encoded_v1(TABLE, &key(b'z', &model.as_bytes()), Some(&artifact)).unwrap();
        assert!(b.state.model_mining_authorized_at_cut(model, 12, Some(10)));
        b.write_kernel_row(TABLE, key(b's', &model.as_bytes()), Some(row)).unwrap();
        assert_eq!(b.state.model_safety_predecessor(model), None);
        assert!(!b.state.model_mining_authorized_at_cut(model, 12, Some(10)));
    }
}

#[test]
fn autonomous_restore_binds_live_registration_to_selected_yes_and_conflict() {
    use crate::palw_state_v2::common_admission::{FIRST_DECISION, LIVE_HEAD};
    use crate::palw_state_v2::qf1_terminal_court::{TABLE, key};

    let (mut parent, p, classes) = chain_with_classes(1, 1_000_000);
    install_admission_route(&mut parent);
    let model = classes[0];
    parent.classes.get_mut(&model).unwrap().registrant_bond = Some(bond_key(1));
    let proposal = AdmissionProposal { model, artifact_root: parent.class(&model).unwrap().artifact_root, ..admission_proposal() };
    let opening = ctx(10, 10, 10);
    let first = ctx(11, 11, 11);
    let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(10), ..Default::default() };
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let yes = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
    common_admission::record_decision(&mut b, &first, &yes).unwrap();
    common_admission::link_live_approval(&mut b, model, first.block).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(b'v', &model.as_bytes()), Some(&first.block)).unwrap();
    // A YES pointer alone is not a market. Bind the registration to its
    // original pending opening while this test exercises approval history.
    b.write_kernel_row(TABLE, key(b'o', &model.as_bytes()), None).unwrap();
    assert!(b.state.check_genesis_market_history(&[], true).is_err());
    moe3_migration::begin_whole_market(&mut b, &first, model, proposal.artifact_root).unwrap();
    let live = [LIVE_HEAD, model.as_byte_slice()].concat();
    assert!(b.state.check_genesis_market_history(&[], true).is_ok());
    for k in [
        live.clone(),
        key(b'v', &model.as_bytes()),
        [FIRST_DECISION, opening.block.as_byte_slice()].concat(),
        key(b'l', &proposal.proposal_id.as_bytes()),
        key(b'k', &first.block.as_bytes()),
    ] {
        let mut altered = TransitionBuilder::new(&b.state, &p, false, false, false, false, &extras);
        altered.write_kernel_row(TABLE, k, None).unwrap();
        assert!(altered.state.check_genesis_market_history(&[], true).is_err());
    }
    let mut altered = TransitionBuilder::new(&b.state, &p, false, false, false, false, &extras);
    altered.write_kernel_row(TABLE, live.clone(), Some(vec![2])).unwrap();
    assert_eq!(altered.state.effective_common_admission(model), None);
    assert!(altered.state.check_genesis_market_history(&[], true).is_err());
    drop(altered);
    let no = AdmissionDecision { yes: false, marker: [32; 64], ..yes };
    common_admission::record_conflict(&mut b, &ctx(12, 12, 12), &no).unwrap();
    assert!(b.state.check_genesis_market_history(&[], true).is_ok());
    assert!(!b.state.model_mining_authorized_at_cut(model, 13, Some(10)));
    b.write_kernel_row_encoded_v1(TABLE, &live, Some(&Some(first.block))).unwrap();
    assert!(b.state.check_genesis_market_history(&[], true).is_err());
}

#[test]
fn hf_only_vote_requires_the_selected_disclosure_and_no_never_installs_a_class() {
    let params = params();
    let mut parent = PalwChainStateV2::genesis();
    install_admission_route(&mut parent);
    let opening = ctx(10, 10, 10);
    let point = ctx(11, 11, 11);
    let proposal = admission_proposal();
    let extras = PalwTransitionExtrasV1 {
        current_protocol_cut: Some(11), bondless_model_registration: true, private_common_admission: true,
        ..Default::default()
    };
    for (anchor, yes, accepted) in [(None, true, false), (Some(point), true, false), (Some(opening), true, false), (Some(opening), false, true)] {
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        common_admission::record_opening(&mut builder, &opening, &proposal).unwrap();
        if let Some(anchor) = anchor {
            // Simulate missing or damaged retained data. A NO never interprets the program.
            common_admission::stage_hf(&mut builder, &anchor, &proposal, None, vec![61]).unwrap();
        }
        let vote = AdmissionDecision { anchor: opening.block, proposal, yes, marker: [31; 64] };
        assert_eq!(common_admission::record_decision(&mut builder, &point, &vote).is_ok(), accepted);
        assert!(builder.state.class(&proposal.model).is_none());
        assert!(builder.state.moe3_market(proposal.model).is_none());
        assert_eq!(builder.tir_registrations, 0);
    }
}
