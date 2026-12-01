use super::*;
use crate::palw_tb1::mad2_admission::{AdmissionDecision, AdmissionProposal};

#[test]
fn opposing_decisions_hold_only_the_signed_generation_inside_its_deadline() {
    let p = params();
    let mut parent = PalwChainStateV2::genesis();
    parent.kernel_route = Some(crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h64(1), h64(2)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1 { daa: 1, burned: 0 },
    ));
    let opening = ctx(10, 10, 10);
    let first = ctx(11, 11, 11);
    let second = ctx(12, 12, 12);
    let proposal = AdmissionProposal {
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
    };
    for yes in [true, false] {
        let decision = AdmissionDecision { anchor: opening.block, proposal, yes, marker: [31; 64] };
        let opposite = AdmissionDecision { yes: !yes, marker: [32; 64], ..decision };
        for cut in [11, 12] {
            let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(cut), ..Default::default() };
            let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
            common_admission::record_opening(&mut b, &opening, &proposal).unwrap();
            common_admission::record_decision(&mut b, &first, &decision).unwrap();
            assert_eq!(b.state.common_admission_pending(opening.block, 12), None);
            if cut == 12 {
                assert!(common_admission::record_conflict(&mut b, &second, &opposite).is_err());
                continue;
            }
            assert!(common_admission::record_conflict(&mut b, &second, &decision).is_err());
            let changed = AdmissionDecision { proposal: AdmissionProposal { generation: 2, ..proposal }, ..opposite };
            assert!(common_admission::record_conflict(&mut b, &second, &changed).is_err());
            assert!(common_admission::record_conflict(&mut b, &ctx(13, 20, 20), &opposite).is_err());
            common_admission::record_conflict(&mut b, &second, &opposite).unwrap();
            let pair = if yes { (first.block, second.block) } else { (second.block, first.block) };
            assert_eq!(b.state.common_admission_conflict(opening.block), Some(pair));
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
