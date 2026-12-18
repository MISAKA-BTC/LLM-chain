//! Continue the isolated YES ledger through the allocation boundaries.
//! No network, admission of fee inputs or fabricated public signatures.
use super::*;
use kaspa_consensus_core::{
    palw_bond_budget_v1::{
        PALW_BUDGET_BLOCK_UNIT_V1, PALW_CAPITAL_ASSIGNMENT_MLDSA87_CONTEXT_V1 as CTX, palw_capital_assignment_message_v1 as message,
    },
    palw_user_status_v1::{PalwStatusViewV1 as View, palw_status_view_checked_with_cut_v1},
    palw_user_views_v1::PalwUserViewClockV1,
};

fn query(params: &Params, s: &State, view: View) -> Value {
    let PalwConsensusMode::ConsensusV2(b) = &params.palw_consensus_mode else { panic!() };
    let clock = PalwUserViewClockV1 { next_daa: s.last_point().unwrap().daa_score + 1, raw_depth: None, objective_offence: false };
    palw_status_view_checked_with_cut_v1(s, &b.state, view, &clock, params.palw_current_protocol_cut()).unwrap().unwrap()
}

pub(super) fn status(params: &Params, s: &State, model: Hash64) -> Value {
    let mut v = query(params, s, View::Mad2Admission(Some(model)));
    v["commonAdmissionActive"] = params.palw_common_admission_active_at(v["nowDaa"].as_u64().unwrap()).into();
    v
}

pub(super) fn exercise(params: &Params, header: &Value, s: &State, model: Hash64, domain: Hash64) -> Value {
    let public = palw_network_domain_v2_for(b"testnet-12", Some(params.genesis.hash));
    assert_ne!(domain, public);
    let PalwConsensusMode::ConsensusV2(b) = &params.palw_consensus_mode else { panic!() };
    let mirror = b.state.bond_budget().unwrap();
    let fixture = dsa::generate_key_pair([201; 32]);
    let operator = dsa::generate_key_pair([202; 32]);
    let bond = PalwBondKeyV2(TransactionOutpoint::new(label("capital", 0), 0));
    let registration = Obj::BondRegistered {
        bond,
        pubkey: fixture.verification_key.as_slice().to_vec(),
        operator_pubkey: operator.verification_key.as_slice().to_vec(),
        collateral: 100 * mad2_first::BOND,
        payout_payload: label("capital-payout", 0),
        capable_classes: Default::default(),
        signature: vec![],
    };
    let registered = step(params, header, s, &next(s, label("capital-registered", 0)), &[registration], None);
    assert_eq!(registered.bond(&bond).unwrap().pubkey, fixture.verification_key.as_slice());
    let submit = next(&registered, label("capital-assigned", 0));
    let at = submit.daa_score;
    let policy = mirror.allocation_at(at).unwrap();
    let epoch = mirror.allocation_epoch_at(at).unwrap();
    assert_eq!((epoch, policy.epoch_daa, policy.seasoning_epochs), (19, 720, 1));
    let amount = 20_165_333_013;
    let assignments = vec![(model, amount)];
    let sign = |assignments: Vec<(Hash64, u64)>, nonce: u8| {
        let digest = message(domain, &bond, &assignments, 1);
        let signature = dsa::sign(&fixture.signing_key, digest.as_byte_slice(), CTX, [nonce; 32]).unwrap();
        dsa::verify(&fixture.verification_key, digest.as_byte_slice(), CTX, &signature).unwrap();
        for other in [message(public, &bond, &assignments, 1), message(domain, &bond, &assignments, 2)] {
            assert!(dsa::verify(&fixture.verification_key, other.as_byte_slice(), CTX, &signature).is_err());
        }
        Obj::BondCapitalAssignedV1 { bond, assignments, sequence: 1, signature: signature.as_slice().to_vec() }
    };
    let assignment = sign(assignments.clone(), 203);
    let mut state = step(params, header, &registered, &submit, std::slice::from_ref(&assignment), None);
    assert!(fold(params, &state, &next(&state, label("duplicate", 0)), header, &[assignment], None).is_err());
    let first = mirror.next_allocation_boundary(at).unwrap();
    let due = mirror.next_allocation_boundary(first).unwrap();
    assert_eq!((first, due), (32800, 33520));
    let mut observations = Vec::new();
    for daa in at..=due + 1 {
        let checkpoint = [at, first - 1, first, due - 1, due, due + 1].contains(&daa);
        if daa > at {
            let block = Hash64::from_bytes(Sha512::digest(format!("MISAKA/offline/MAD2/allocation/v1/{daa}")).into());
            let p = next(&state, block);
            assert_eq!(p.daa_score, daa);
            state = if checkpoint {
                step(params, header, &state, &p, &[], None)
            } else {
                fold(params, &state, &p, header, &[], None).unwrap().0
            };
        }
        assert!(state.model_mining_authorized_at_cut(model, daa, params.palw_current_protocol_cut()));
        let budget = state.bond_budget().unwrap();
        let row = budget.assignment_row(&bond).unwrap();
        assert_eq!(row.sequence, 1);
        assert_eq!(row.pending_since_epoch, epoch);
        if daa < due {
            assert_eq!(row.pending.as_ref(), Some(&assignments));
            assert!(row.effective.is_empty());
        } else {
            assert_eq!(row.effective, assignments);
            assert!(row.pending.is_none());
        }
        if checkpoint {
            let capital = query(params, &state, View::CapitalAssignment(bond));
            let reported = status(params, &state, model);
            // Before promotion the per-model query may legitimately have no row.
            // Use the full allocation read and network policy as the producer does.
            let allocation = kaspa_consensus_core::palw_user_status_v1::palw_model_allocation_with_network_v1(
                &state, &b.state, None, daa + 1, Some(params),
            ).unwrap();
            assert_eq!(capital["pendingPromotionDaa"], if daa < due { json!(due) } else { Value::Null });
            assert_eq!(reported["model"]["miningAuthorized"], true);
            let room = budget.model_block_room_v1(policy, &model, daa);
            let lead = budget.check_model_block_room_v1(mirror, &model, daa, PALW_BUDGET_BLOCK_UNIT_V1).is_ok();
            eprintln!("checked allocation DAA {daa}, bootstrap {}, lead {lead}", budget.allocation_bootstrapping_v1());
            observations.push(json!({"daa":daa,"capital":capital,"admission":reported,"allocation":allocation,
                "budgetOnlyLeadCheck":lead,"selectedRoom":room,"bootstrap":budget.allocation_bootstrapping_v1()}));
        }
    }
    json!({"observations":observations,"assignmentSompi":amount,"promotionDaa":due,"assignmentDaa":at,
        "emptySteps":due+1-at,"scope":"Separate test bond, isolated assignment signature. Increment both scores by one, fixed header economics, no intervening transactions. Not live allocation or Job acceptance."})
}
