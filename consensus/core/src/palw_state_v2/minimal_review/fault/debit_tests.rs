use super::*;
use crate::{
    palw_bmr1::{Lot, Purpose, Source},
    palw_canonical_ccu_v1::{CanonicalJobSourceV1, WorkAccountingBindingV1},
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
    palw_minimal_review_v1::court::{WorkFactsEvidenceV1, WorkFactsFaultKindV1, WorkFaultActorV1},
    palw_state_v2::bmr1::{self, Duty, minimal_review as lots, panel_v2, qf1},
};

#[test]
fn collected_review_lots_release_only_their_remainder_and_restore_exact_pointers() {
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        for debit in [0, 31, 100] {
            exercise_release(role, debit);
        }
    }
}

fn exercise_release(role: ReviewRoleV1, debit: u64) {
    let h = Hash64::from_u64_word;
    let mut parent = PalwChainStateV2::genesis();
    parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(3), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    let model = h(4);
    let owner = h(5);
    let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(6), 1));
    let claim = h(7);
    let accepted = PalwBlockContextV2 { block: h(8), daa_score: 19, blue_score: 19, subsidy: 0 };
    let candidate = MinimalCandidateV1 {
        panel_id: h(9),
        operator_id: owner,
        control_group: h(10),
        signing_key: [1; 2592],
        payout_payload: h(11),
        model,
        execution_contract: h(12),
        ability_commitment: h(13),
        responsibility_source: bond,
        role_mask: 3,
        liability_sompi: [100; 2],
        fee_cap_sompi: [1; 2],
    };
    let randomness = MinimalRandomnessV1 {
        version: VERSION,
        role,
        candidate_set: h(14),
        round: h(15),
        certificate: h(16),
        commitment: h(17),
        seed: [1; 32],
        accepted,
    };
    let a = MinimalAllocationV1 {
        version: VERSION,
        claim,
        original_admission: h(18),
        role,
        candidate_set: h(14),
        randomness,
        ordered_candidates: vec![candidate.panel_id],
        position: 0,
        original_deadline_ms: 900,
        original_deadline_daa: 80,
        accepted,
        liability_lot: 1,
        responsibility_source: bond,
    };
    let (actor, duty, purpose) = match role {
        ReviewRoleV1::G14 => (WorkFaultActorV1::G14, Duty::Gc2G14, Purpose::Panel),
        ReviewRoleV1::GateC => (WorkFaultActorV1::GateC, Duty::Gc2GateC, Purpose::GateC),
    };
    let source = CanonicalJobSourceV1 {
        network: h(1),
        profile: h(2),
        registration_id: h(19),
        claim,
        work_key: h(20),
        original_block: h(21),
        execution_contract: h(12),
        model,
        four_roots: [h(22); 4],
    };
    let work = WorkAccountingBindingV1 { model_version: h(23), meter: h(24), work_profile: h(25), facts: h(26), ccu: 1, job_max: 10 };
    let fault =
        WorkFactsFaultReceiptV1 { version: VERSION, source, work, evidence: h(27), kind: WorkFactsFaultKindV1::RoutingIndices };
    let who = IndividualWorkFaultV1 {
        version: VERSION,
        claim,
        fault: fault.id(),
        actor,
        operator: owner,
        statement: h(28),
        allocation: a.id(),
        responsibility_source: bond,
        liability_lot: 1,
    };
    let offence = qf1::minimal_work_offence_id(&who);
    let decision = PalwBlockContextV2 { block: h(29), daa_score: 20, blue_score: 20, subsidy: 0 };
    // This fixture starts at an already authenticated Court archive.
    let judgement = FaultRecord {
        lease: h(30),
        case: WorkFactsCaseV1 {
            version: VERSION,
            claim,
            evidence: WorkFactsEvidenceV1::Route { route: 1, first: 0, program: vec![1, 2], opening: vec![3] },
        },
        fault,
        actors: vec![who],
        accepted: decision,
        clock_ms: 500,
    };
    let reserve = crate::palw_bmr1::CourtSplit::Legacy49.reserve(debit.into()) as u64;
    let receipt = qf1::RecoveryReceipt {
        claim,
        decision: decision.block,
        case: who.fault,
        evidence_case: decision.block,
        evidence: fault.evidence,
        funding: bond,
        lot: 1,
        opening_sequence: 0,
        cap: 100,
        principal_debit: debit,
        finder_reserve: reserve,
        initial_burn: debit - reserve,
        filing_daa: 20,
        finder_output: None,
        awarded: 0,
        terminal_burn: 0,
    };
    let left = 100 - debit;
    b.write_bond(
        bond,
        Some(PalwBondStateV2 {
            pubkey: vec![],
            operator_id: owner,
            collateral: 1000 - debit,
            slashed: debit,
            status: PalwBondStatusV2::Active,
            registered_daa: 0,
            payout_payload: h(11),
            capable_classes: [model].into_iter().collect(),
        }),
    )
    .unwrap();
    let portfolio = Source { funding: bond, owner, reserved: left + 17, sequence: 2 };
    let lot = Lot {
        funding: bond,
        owner,
        index: 1,
        model,
        purpose,
        remaining: left,
        liability_until: None,
        held: true,
        sequence: u64::from(debit > 0),
    };
    let sibling = Lot { index: 2, remaining: 17, sequence: 0, ..lot };
    b.write_kernel_row_encoded_v1(TABLE, &bmr1::source_key(bond), Some(&portfolio)).unwrap();
    for l in [lot, sibling] {
        b.write_kernel_row_encoded_v1(TABLE, &bmr1::lot_key(bond, l.index), Some(&l)).unwrap();
        let pointer = if l.index == 1 { a.id() } else { h(31) };
        b.write_kernel_row_encoded_v1(TABLE, &duty.key(pointer, bond), Some(&(bond, l.index))).unwrap();
    }
    panel_v2::change_balance(&mut b, bond, true, portfolio.reserved).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &key(FAULT, claim), Some(&judgement)).unwrap();
    let by_id = |actor: &IndividualWorkFaultV1| qf1::minimal_work_offence_id(actor) == offence;
    assert_eq!(b.state.minimal_work_debit_actor(claim, by_id).unwrap(), (who, decision, fault.evidence));
    assert!(b.state.minimal_work_debit_actor(claim, |actor| actor.allocation == h(31)).is_err());
    let mut duplicate = judgement.clone();
    duplicate.actors.push(who);
    let mut malformed = b.state.clone();
    malformed.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(FAULT, claim)), borsh::to_vec(&duplicate).unwrap());
    assert!(malformed.minimal_work_debit_actor(claim, by_id).is_err());
    if debit > 0 {
        assert!(lots::release(&mut b, &a, &candidate, 100).is_err());
        let wrong = qf1::RecoveryReceipt { principal_debit: debit - 1, initial_burn: receipt.initial_burn - 1, ..receipt };
        b.write_kernel_row_encoded_v1(TABLE, &qf1::recovery_key(offence), Some(&wrong)).unwrap();
        assert!(lots::release(&mut b, &a, &candidate, 100).is_err());
    }
    b.write_kernel_row_encoded_v1(TABLE, &qf1::recovery_key(offence), Some(&receipt)).unwrap();
    let before = b.state.clone();
    let start = b.entries.len();
    lots::release(&mut b, &a, &candidate, 100).unwrap();
    let after = b.state.clone();
    let closed = lots::check(&after, &a, &candidate, 100).unwrap();
    assert_eq!((closed.held, closed.remaining, closed.sequence), (false, 0, lot.sequence + 1));
    assert_eq!(after.bmr1_lot(bond, 2), Some(sibling));
    assert_eq!(after.bmr1_source(bond).unwrap().reserved, 17);
    assert_eq!(panel_v2::balance(&after, bond).unwrap(), 17);
    assert_eq!(after.bond(&bond).unwrap().slashed, debit);
    lots::release(&mut b, &a, &candidate, 100).unwrap();
    assert_eq!(after.state_root(), b.state.state_root());
    for e in b.entries[start..].iter().rev() {
        apply_delta_entry(&mut b.state, e, true).unwrap();
    }
    assert_eq!(before.state_root(), b.state.state_root());
    assert_eq!(lots::check(&b.state, &a, &candidate, 100).unwrap(), lot);
    for e in &b.entries[start..] {
        apply_delta_entry(&mut b.state, e, false).unwrap();
    }
    assert_eq!(after.state_root(), b.state.state_root());
}
