use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, MAINNET_PARAMS},
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    palw_state_v2::PalwBlockContextV2,
    palw_tb1::{fast_cycle_release as release, fast_cycle_vss as vss, moe2_exec_close::BALLOT_PROGRAM_TAG, qualification::Tb1VssEnd},
    tx::{ScriptPublicKey, TransactionInput, TransactionOutpoint, TransactionOutput},
};

fn control(txs: &[Transaction]) -> io::Result<(&Transaction, Option<&Transaction>)> {
    control_for(txs, false)
}

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

// The envelope tests exercise extraction only. Native acceptance still
// requires the actual funded signatures and the exact computed disclosure.
fn tx(n: u64, payload: &[u8]) -> Transaction {
    Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(TransactionOutpoint::new(h(n), 0), vec![1], MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(1, ScriptPublicKey::new(0, Default::default()))],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload.to_vec(),
    )
}

#[test]
fn empty_mixed_unfunded_unsigned_and_duplicated_carriers_are_rejected() {
    let start = direct::start_payload(h(8), [h(1), h(2), h(3), h(4)]);
    let a = tx(9, &start);
    assert!(control(&[]).is_err());
    assert!(control(&[tx(9, &[])]).is_err());
    assert!(control(std::slice::from_ref(&a)).unwrap().1.is_none());
    assert!(control(&[a.clone(), a.clone()]).is_err());
    assert!(control(&[a.clone(), tx(10, &start)]).is_err());
    assert!(control(&[a.clone(), tx(10, b"Job")]).is_err());
    for i in 0..6 {
        let mut bad = a.clone();
        match i {
            0 => bad.inputs.clear(),
            1 => bad.inputs[0].signature_script.clear(),
            2 => bad.outputs.clear(),
            3 => bad.inputs.push(a.inputs[0].clone()),
            4 => bad.subnetwork_id = crate::subnets::SUBNETWORK_ID_NATIVE,
            _ => bad.outputs[0].value = 0,
        }
        bad.finalize();
        assert!(control(&[bad]).is_err());
    }
    let mut stale = a;
    stale.payload.push(0);
    assert!(control(&[stale]).is_err());
}

#[test]
fn exec_envelope_requires_exactly_one_separately_funded_program() {
    let exec = tx(1, execution::TAG);
    let program = tx(2, BALLOT_PROGRAM_TAG);
    assert!(control(std::slice::from_ref(&exec)).is_err());
    assert!(control(&[exec.clone(), tx(1, BALLOT_PROGRAM_TAG)]).is_err());
    assert!(control(&[exec.clone(), tx(3, b"Claim")]).is_err());
    assert!(control(&[exec.clone(), program.clone(), tx(4, BALLOT_PROGRAM_TAG)]).is_err());
    for pair in [[program.clone(), exec.clone()], [exec.clone(), program.clone()]] {
        let (first, second) = control(&pair).unwrap();
        assert_eq!(first.id(), exec.id());
        assert_eq!(second.unwrap().id(), program.id());
    }
}

#[test]
fn independent_round_comes_from_its_specific_wire_format() {
    let rounds = [h(51), h(52)];
    let mut ready = vss::ready_message(rounds[0], 1, 2, Tb1VssEnd { transcript_root: [1; 64], end_anchor: [2; 64] }).unwrap();
    ready.resize(vss::READY_PACKET_BYTES, 1);
    let mut short = release::short_message(rounds[1], h(3), h(4));
    short.resize(release::SHORT_PACKET_BYTES, 1);
    let certificate =
        release::certificate_payload(rounds[1], h(3), h(4), release::ReconstructedCycleSeedV1 { release_root: h(5), seed: [6; 32] });
    for (mut payload, p) in [(ready, 0), (short, 1), (certificate, 1)] {
        let id = independent::wire_round(&DEVNET_PARAMS, &payload).unwrap();
        assert_eq!(independent::purpose(rounds, id).unwrap(), p);
        assert!(independent::purpose([h(8), h(9)], id).is_err());
        assert!(independent::purpose([id, id], id).is_err());
        assert!(independent::wire_round(&DEVNET_PARAMS, &payload[..payload.len() - 1]).is_err());
        payload.push(0);
        assert!(independent::wire_round(&DEVNET_PARAMS, &payload).is_err());
    }
    for tag in [
        direct::START,
        direct::REGISTER,
        cycle::LEASE_TAG,
        authorization::TAG,
        handover::TAG,
        b"TB1RCV03",
        b"TB1CHP01",
        b"TB1REG01",
        b"TB1REL03",
        b"TB1ROLE1",
        b"FFEXE002",
        b"FOW1MP01",
    ] {
        assert!(independent::wire_round(&DEVNET_PARAMS, tag).is_err());
    }
}

#[test]
fn payment_replacement_preserves_logical_slot_but_seats_rounds_and_authorities_are_separate() {
    let a = tx(1, b"a");
    let b = tx(2, b"b");
    let share = |tx, r, s| Original::new(tx, Kind::Share, r, &[s], Some(0));
    let original = share(&a, h(6), 0);
    let replacement = share(&b, h(6), 0);
    assert_ne!(original.transaction, replacement.transaction);
    assert_eq!(original.id, replacement.id);
    assert_ne!(original.id, share(&a, h(6), 1).id);
    assert_ne!(original.id, share(&a, h(7), 0).id);
    assert_ne!(original.id, Original::new(&a, Kind::Vss, h(6), &[0], Some(0)).id);
    assert_ne!(Original::new(&a, Kind::Authorization, h(6), &[], None).id, Original::new(&a, Kind::Handover, h(6), &[], None).id);
    let panel = Original::new(&a, Kind::Share, h(7), &[0], Some(1));
    assert_eq!(original.carriage_purpose(), carriage::Purpose::ExecShare);
    assert_eq!(panel.carriage_purpose(), carriage::Purpose::PanelShare);
    assert!(!Stage::Genesis.carriage_stage().permits(panel.carriage_purpose()));
    assert!(!Stage::FirstLease { assignment: h(1) }.carriage_stage().permits(panel.carriage_purpose()));
    assert!(Stage::Cycle { lease: h(1), sequence: 1 }.carriage_stage().permits(panel.carriage_purpose()));
}

#[test]
fn no_old_genesis_recovery_or_conditional_codec_can_enable_carriage() {
    let mut state = PalwChainStateV2::genesis();
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(1), blue_score: 1, daa_score: 1, subsidy: 0 }));
    for params in [&DEVNET_PARAMS, &MAINNET_PARAMS] {
        for tag in [b"TB1RCV01", b"TB1RCV02", b"TB1RCV03", b"TB1CHP01", direct::START, direct::REGISTER] {
            let txs = [tx(1, tag)];
            assert!(infer(&state, params, &txs).is_err());
            assert!(inspect(&state, params, Stage::Genesis, &txs).is_err());
            assert!(inspect(&state, params, Stage::Recovery { assignment: h(1) }, &txs).is_err());
            assert!(decode_opening(tag).is_err());
            assert!(decode_lease(tag).is_err());
        }
    }
}

#[test]
fn only_the_four_distinct_paid_members_can_route_together() {
    use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
    use crate::palw_tb1::{exec_registration, material_supplier, qf1_original_carrier};
    let reference = Moe2AwardReference { claim: h(1), attempt: [2; 32], close: h(3), slot: 0, reservation: h(4) };
    let group = [
        tx(1, &reference.encode()),
        tx(2, exec_registration::PRODUCER_TAG),
        tx(3, qf1_original_carrier::TAG),
        tx(4, material_supplier::FUNDED_TAG),
    ];
    assert!(control_for(&group, false).is_err());
    assert_eq!(control_for(&group, true).unwrap().0.id(), group[2].id());
    for i in 0..4 {
        let mut partial = group.to_vec();
        partial.remove(i);
        assert!(control_for(&partial, true).is_err());
        partial.push(tx(5, b"unrelated"));
        assert!(control_for(&partial, true).is_err());
    }
    let mut shared = group;
    shared[3] = tx(2, material_supplier::FUNDED_TAG);
    assert!(control_for(&shared, true).is_err());
}

#[test]
fn paid_end_and_final_are_separate_complete_groups_bound_to_the_claim() {
    use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
    use crate::palw_tb1::{panel_material, qf1_work_carrier as work};
    use carriage::Purpose::*;
    let r = Moe2AwardReference { claim: h(1), attempt: [3; 32], close: h(2), slot: 0, reservation: h(4) };
    let reference = tx(1, &r.encode());
    let mut supply = panel_material::PUBLIC_END_REQUEST_TAG.to_vec();
    supply.extend_from_slice(r.claim.as_byte_slice());
    supply.extend_from_slice(&[0x83,1]);
    supply.extend_from_slice(&[0;10]);
    let pair = [reference.clone(), tx(2, &supply)];
    let disclosure = tx(3, &[work::TAG.as_slice(), &[1]].concat());
    let triple = [disclosure.clone(), tx(4, work::FINAL_TAG), reference.clone()];
    for (group,purpose,other) in [(&pair[..],PaidSupply,PaidFinal),(&triple[..],PaidFinal,PaidSupply)] {
        assert!(control(group).is_err());
        assert!(control_for(group,true).is_ok());
        assert_eq!(accepted_subject(purpose, group).unwrap(),Some((r.claim,None)));
        assert!(accepted_subject(other,group).is_err());
        let mut reverse = group.to_vec();
        reverse.reverse();
        assert!(control_for(&reverse,true).is_ok());
    }
    for i in [8,72,73] {
        let mut bad = supply.clone();
        bad[i] ^= 1;
        assert!(control_for(&[reference.clone(),tx(2,&bad)],true).is_err());
    }
    assert!(control_for(&triple[1..],true).is_err());
    assert!(control_for(&[disclosure,tx(4,work::FINAL_TAG),tx(5,work::FINAL_TAG)],true).is_err());
}
