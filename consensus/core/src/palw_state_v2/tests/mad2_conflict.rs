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
        model, artifact, policy: proposal.policy, version: 1, parent: first.block, predecessor: None,
        sequence: 1, deadline: 20, action: Action::Stop { cause: h64(40) },
    };
    let stopped = ctx(12, 12, 12);
    common_admission::apply_safety(&mut b, &stopped, &stop).unwrap();
    let held = b.state.state_root();
    let release = Control {
        action: Action::Release { stop: stopped.block }, sequence: 2, parent: stopped.block,
        predecessor: Some(stopped.block), ..stop
    };
    assert!(common_admission::apply_safety(&mut b, &ctx(13, 13, 13), &release).is_err());
    assert_eq!(b.state.state_root(), held);
    assert!(!b.state.model_mining_authorized_at_cut(model, 4096, cut));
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
        let intake = |block, descriptor, bond| check_winner_intake_authority(state, &params, cut, daa, (model, block, descriptor), bond);
        intake(accepted.block, proposal.descriptor, bond_key(1)).unwrap();
        assert!(intake(opening.block, proposal.descriptor, bond_key(1)).is_err());
        assert!(intake(accepted.block, h64(50), bond_key(1)).is_err());
        assert!(intake(accepted.block, proposal.descriptor, bond_key(2)).is_err());
        assert_eq!(state.state_root(), root);
    }
}

#[test]
fn temporary_mining_pause_requires_the_same_live_approval_and_a_reversible_hold() {
    use crate::palw_model_pause_v1::ModelPauseModeV1;
    use crate::palw_tb1::mad2_admission::{control::{Action, Control}, review};
    use super::super::qf1_terminal_court::{TABLE, key};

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
        model, artifact, policy: proposal.policy, version: 1, parent: first.block, predecessor: None,
        sequence: 1, deadline: 20, action: Action::Stop { cause: h64(40) },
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
        action: Action::Release { stop: stopped.block }, sequence: 2, parent: stopped.block,
        predecessor: Some(stopped.block), ..stop
    };
    common_admission::apply_safety(&mut b, &ctx(13, 13, 13), &release).unwrap();
    assert!(b.state.model_mining_authorized_at_cut(model, 13, cut));
    assert!(!paused(&b.state, 13));

    // Read the selected rows at the exclusive review boundary and across a
    // funded pause/resume. This tests the reader, not carrier authorization.
    let review = review::Record {
        block: h64(14),
        terms: review::Terms {
            action: review::Action::Open, case_id: h64(44), model, artifact, parent: h64(13),
            predecessor: None, sequence: 1, deadline: 15,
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
        id: h64(4), descriptor: h64(5), kernel_contract: h64(6),
        requested: ModelClass::ForkDesignated, origin: ModelClass::Additional,
        policy: receipt.policy, policy_version: receipt.version, generation: 1, deadline_exclusive: 42,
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
            seats: vec![], release_daa: 100, generation: (1, h64(9), h64(10), 90),
            opening: vec![], exposure: 1, authority: receipt,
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
