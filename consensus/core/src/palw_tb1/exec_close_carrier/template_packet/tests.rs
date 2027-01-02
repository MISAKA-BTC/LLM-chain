use super::*;
use crate::{
    config::params::palw_t12_shipped_params,
    palw_state_v2::{PalwBondKeyV2, PalwBondStateV2, PalwBondStatusV2, PalwStateCarriageV2, PalwStateParamsV2, palw_operator_id_v2},
    tx::{ScriptPublicKey, TransactionInput, TransactionOutput},
};
use libcrux_ml_dsa::ml_dsa_87;

fn row(tag: &[u8], nonce: u64) -> Transaction {
    Transaction::new(
        0,
        vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(nonce), 0), vec![nonce as u8], 0, 0)],
        vec![TransactionOutput::new(1000, ScriptPublicKey::from_vec(0, vec![0x51]))],
        nonce,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        tag.to_vec(),
    )
}

fn utxo(_: &TransactionOutpoint) -> Option<UtxoEntry> {
    Some(UtxoEntry::new(2000, ScriptPublicKey::from_vec(0, vec![0x51]), 0, false))
}

#[test]
fn exec_packet_removes_every_incomplete_member_and_preserves_fees() {
    let group = vec![
        row(EXEC_CLOSE_CARRIER_TAG, 1),
        row(BALLOT_PROGRAM_TAG, 2),
        row(panel_payee::TAG, 3),
        row(panel_payee::TAG, 4),
        row(panel_payee::TAG, 5),
    ];
    let references: Vec<_> = group.iter().collect();
    let packet = PaidExecTemplatePacket::from_members(&references, HashSet::new());
    let ordinary = row(b"ordinary", 9);
    let extra = row(panel_payee::TAG, 10);
    assert!(packet.complete(&group));
    assert!(packet.all_members_present(&references));
    assert!(!PaidExecTemplatePacket::permits(Some(&packet), &extra));
    assert!(PaidExecTemplatePacket::permits(Some(&packet), &ordinary));
    for tx in &group {
        assert!(!PaidExecTemplatePacket::permits(None, tx));
    }
    for missing in 0..group.len() {
        let mut txs = vec![ordinary.clone()];
        txs.extend(group.iter().enumerate().filter(|(i, _)| *i != missing).map(|(_, tx)| tx.clone()));
        let mut fees: Vec<_> = (0..txs.len() as u64).map(|i| 100 + i).collect();
        packet.remove_if_incomplete(&mut txs, &mut fees);
        assert_eq!(txs.len(), 1);
        assert_eq!(txs[0].id(), ordinary.id());
        assert_eq!(fees, [100]);
    }
    let mut duplicate = group.clone();
    duplicate.push(group[0].clone());
    assert!(!packet.complete(&duplicate));

    // A different native signature is not the signed group, even when the
    // native transaction ID intentionally excludes signature bytes.
    let mut replaced = group.clone();
    replaced[0].inputs[0].signature_script.push(7);
    assert!(!packet.complete(&replaced));
    let mut conflict = ordinary.clone();
    conflict.inputs[0].previous_outpoint = group[0].inputs[0].previous_outpoint;
    assert!(!PaidExecTemplatePacket::permits(Some(&packet), &conflict));
}

#[test]
fn exec_native_group_checks_every_mass_axis_utxo_and_duplicate_input() {
    let mut params = palw_t12_shipped_params();
    let a = row(EXEC_CLOSE_CARRIER_TAG, 1);
    let b = row(BALLOT_PROGRAM_TAG, 2);
    let rows = [&a, &b];
    params.max_block_mass = u64::MAX / 4;
    assert!(native_group_fits(&rows, &params, &HashSet::new(), &mut utxo));
    assert!(!native_group_fits(&rows, &params, &HashSet::new(), &mut |_| None));
    let reserved = HashSet::from([a.inputs[0].previous_outpoint]);
    assert!(!native_group_fits(&rows, &params, &reserved, &mut utxo));
    let mut duplicate = b.clone();
    duplicate.inputs[0].previous_outpoint = a.inputs[0].previous_outpoint;
    duplicate.finalize();
    assert!(!native_group_fits(&[&a, &duplicate], &params, &HashSet::new(), &mut utxo));

    let calculator = MassCalculator::new_with_consensus_params(&params);
    let compute = calculator.calc_non_contextual_masses(&a).compute_mass + calculator.calc_non_contextual_masses(&b).compute_mass;
    params.max_block_mass = compute - 1;
    assert!(!native_group_fits(&rows, &params, &HashSet::new(), &mut utxo));
    params.mass_per_tx_byte = 0;
    params.mass_per_script_pub_key_byte = 0;
    params.mass_per_sig_op = 0;
    let transient =
        calculator.calc_non_contextual_masses(&a).transient_mass + calculator.calc_non_contextual_masses(&b).transient_mass;
    params.max_block_mass = transient - 1;
    assert!(!native_group_fits(&rows, &params, &HashSet::new(), &mut utxo));
    params.max_block_mass = transient + 10;
    a.set_mass(params.max_block_mass);
    b.set_mass(1);
    assert!(!native_group_fits(&rows, &params, &HashSet::new(), &mut utxo));
}

fn signed_payees() -> (PalwChainStateV2, Vec<Hash64>, Vec<Transaction>) {
    let chain = [0x42; 64];
    let freeze = [0x43; 64];
    let mut carriage = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
    let mut actors = Vec::new();
    let mut rows = Vec::new();
    for index in 0..3u8 {
        let actor = ml_dsa_87::generate_key_pair([0x20 + index; 32]);
        let bond_key = ml_dsa_87::generate_key_pair([0x30 + index; 32]);
        let public = bond_key.verification_key.as_ref().to_vec();
        let bond = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(100 + u64::from(index)), 0));
        let payout = Hash64::from_u64_word(200 + u64::from(index));
        carriage.bonds.insert(
            bond,
            PalwBondStateV2 {
                operator_id: palw_operator_id_v2(&public),
                pubkey: public,
                collateral: 1000,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: payout,
                capable_classes: Default::default(),
            },
        );
        let id = actor_id(&actor.verification_key);
        let message = panel_payee::message(&chain, &freeze, id, bond, payout);
        let replay = ml_dsa_87::sign(&actor.signing_key, &message, panel_payee::DOMAIN, [0x51; 32]).unwrap();
        let consent = ml_dsa_87::sign(&bond_key.signing_key, &message, panel_payee::DOMAIN, [0x52; 32]).unwrap();
        let payload = panel_payee::payload(&actor.verification_key, bond, payout, &replay, &consent);
        actors.push(id);
        rows.push(row(&payload, 300 + u64::from(index)));
    }
    let rules = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(3), 4, 1000, 100, 1000, 0).unwrap();
    (carriage.into_state(&rules, None).unwrap(), actors, rows)
}

#[test]
fn exec_payees_require_each_selected_actor_and_original_freeze() {
    let (state, actors, rows) = signed_payees();
    let refs: Vec<_> = rows.iter().collect();
    let mut budget = MAX_VERIFICATION_WORK;
    let options = payee_options(&refs, &state, &actors, &[0x42; 64], &[0x43; 64], 1, &mut budget).unwrap();
    assert_eq!(options.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
    assert_eq!(budget, MAX_VERIFICATION_WORK - 6);
    assert!(payee_options(&refs[..2], &state, &actors, &[0x42; 64], &[0x43; 64], 1, &mut { MAX_VERIFICATION_WORK }).is_none());
    assert!(payee_options(&refs, &state, &actors, &[0x42; 64], &[0x44; 64], 1, &mut { MAX_VERIFICATION_WORK }).is_none());
    assert!(payee_options(&refs, &state, &actors, &[0x45; 64], &[0x43; 64], 1, &mut { MAX_VERIFICATION_WORK }).is_none());
    assert!(payee_options(&refs, &state, &actors, &[0x42; 64], &[0x43; 64], 1, &mut 5).is_none());
    let mut changed = rows.clone();
    *changed[0].payload.last_mut().unwrap() ^= 1;
    let changed: Vec<_> = changed.iter().collect();
    assert!(payee_options(&changed, &state, &actors, &[0x42; 64], &[0x43; 64], 1, &mut { MAX_VERIFICATION_WORK }).is_none());
}

#[test]
fn exec_discovery_is_lifecycle_only_and_search_ends_at_last_combination() {
    let first = row(BALLOT_PROGRAM_TAG, 1);
    let second = row(panel_payee::TAG, 2);
    let choices = vec![vec![&first, &second], vec![&second]];
    let mut indices = vec![0, 0];
    assert!(next_choices(&mut indices, &choices));
    assert_eq!(indices, [1, 0]);
    assert!(!next_choices(&mut indices, &choices));
    let mut ordinary = row(EXEC_CLOSE_CARRIER_TAG, 3);
    ordinary.subnetwork_id = crate::subnets::SUBNETWORK_ID_NATIVE;
    assert_eq!(exec_template_role(&ordinary), None);
    assert!(!has_legacy_nonpaid_exec(&ordinary, &palw_t12_shipped_params()));
    assert!(!has_legacy_nonpaid_exec(&row(EXEC_CLOSE_CARRIER_TAG, 4), &palw_t12_shipped_params()));
}

#[test]
fn legacy_nonpaid_close_keeps_its_original_producer_path() {
    use crate::palw_tb1::{
        exec_registration::{SignedExecRegistration, TIR_CONTEXT_DOMAIN},
        freeze::{Tb1MiningClosure, Tb1MiningPurpose, Tb1MiningRound},
    };
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
    // A decode/classification fixture only. No signature in this test is
    // treated as authorization; the legacy verifier retains that responsibility.
    let mut context = TIR_CONTEXT_DOMAIN.to_vec();
    context.resize(context.len() + 12 * 64 + 2592 + 32, 0);
    let mut target = [0; 33];
    target[32] = 1;
    context.extend(target);
    for number in [1u32, 259, 130, 2] {
        context.extend(number.to_be_bytes());
    }
    for number in [1u64, 1, 2] {
        context.extend(number.to_be_bytes());
    }
    let closure = Tb1MiningClosure {
        round: Tb1MiningRound {
            chain_id: [0; 64],
            roster_root: [0; 64],
            role_epoch: 1,
            logical_round: 1,
            purpose: Tb1MiningPurpose::Exec,
            schedule_id: [0; 64],
            close_blue_score: 12,
            release_from_daa: 10,
            deadline_exclusive_daa: 15,
        },
        qual_root: [0; 64],
        consumer_set_root: [0; 64],
        policy_root: [0; 64],
    };
    let signature = MLDSA87Signature::new([0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN]);
    let registration =
        SignedExecRegistration { context: &context, owner_signature: &signature, slot: 0, funding_ref: [0; 64], quote_consent: None };
    let payload = ExecCloseCarrier::encode(&closure, Hash64::default(), Hash64::default(), &[registration], 1, 100_000).unwrap();
    let tx = row(&payload, 1);
    assert!(has_legacy_nonpaid_exec(&tx, &palw_t12_shipped_params()));
    let mut trailing = tx.clone();
    trailing.payload.push(0);
    assert!(!has_legacy_nonpaid_exec(&trailing, &palw_t12_shipped_params()));
}

#[test]
fn paid_exec_rechecks_witness_and_protected_inputs_after_refill() {
    let group = [row(EXEC_CLOSE_CARRIER_TAG, 1), row(BALLOT_PROGRAM_TAG, 2), row(panel_payee::TAG, 3)];
    let bond = TransactionOutpoint::new(Hash64::from_u64_word(40), 1);
    let packet = PaidExecTemplatePacket::from_members(&group.iter().collect::<Vec<_>>(), HashSet::from([bond]));
    let mut alternative = group[1].clone();
    alternative.inputs[0].signature_script.push(9);
    alternative.finalize();
    assert_eq!(alternative.id(), group[1].id());
    assert!(!packet.all_members_present(&[&group[0], &group[1], &group[2], &alternative]));
    assert!(!packet.all_members_present(&[&group[0], &group[1], &group[2], &group[0]]));
    let ordinary = row(b"separate", 8);
    assert!(packet.all_members_present(&[&ordinary, &group[2], &group[1], &group[0]]));
    for point in [bond, group[0].inputs[0].previous_outpoint] {
        let mut competing = row(b"competing", 9);
        competing.inputs[0].previous_outpoint = point;
        competing.finalize();
        let mut txs = group.to_vec();
        txs.push(competing);
        txs.push(ordinary.clone());
        assert!(!packet.complete(&txs));
        let mut fees = vec![1, 2, 3, 4, 5];
        packet.remove_if_incomplete(&mut txs, &mut fees);
        assert_eq!(txs, [ordinary.clone()]);
        assert_eq!(fees, [5]);
    }
    let mut txs = vec![group[0].clone(), ordinary.clone(), alternative, group[2].clone()];
    let mut fees = vec![1, 2, 3, 4];
    packet.remove_if_incomplete(&mut txs, &mut fees);
    assert_eq!(txs, [ordinary]);
    assert_eq!(fees, [2]);
}

#[test]
fn paid_exec_cannot_depend_on_unconfirmed_change_in_either_order() {
    let mut params = palw_t12_shipped_params();
    params.max_block_mass = u64::MAX / 4;
    let close = row(EXEC_CLOSE_CARRIER_TAG, 1);
    let mut program = row(BALLOT_PROGRAM_TAG, 2);
    program.inputs[0].previous_outpoint = TransactionOutpoint::new(close.id(), 0);
    program.finalize();
    for rows in [[&close, &program], [&program, &close]] {
        assert!(!native_group_fits(&rows, &params, &HashSet::new(), &mut utxo));
    }
}

#[test]
fn paid_exec_defers_stale_slot_before_charging_the_next_jobs_signature_budget() {
    assert!(paid_window_fits(10, 19, 10..20, 10..=20, Some(19)));
    assert!(paid_window_fits(19, 19, 10..20, 10..=20, None));
    assert!(!paid_window_fits(9, 19, 10..20, 9..=20, None));
    assert!(!paid_window_fits(20, 19, 10..20, 10..=20, None));
    assert!(!paid_window_fits(10, 20, 10..20, 10..=20, None));
    assert!(!paid_window_fits(10, 19, 10..20, 11..=20, None));
    assert!(!paid_window_fits(10, 19, 10..20, 10..=19, None));
    assert!(!paid_window_fits(10, 19, 10..20, 10..=20, Some(18)));
    assert!(!paid_window_fits(19, 18, 10..20, 10..=20, Some(18)));
}
