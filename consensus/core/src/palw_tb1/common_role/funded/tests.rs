//! Shape, resource and branch tests only. No synthetic signature is accepted
//! as authorization by the actual lifecycle verifier.
use super::*;
use crate::{
    Hash64,
    config::params::palw_t12_shipped_params,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::qf1_terminal_court::TABLE,
    palw_tb1::{
        common_role::handover::{generation::Rules, restart::RestartWindows},
        stage_capacity::TESTNET12_INITIAL_POLICY,
    },
    tx::{TransactionInput, TransactionOutput},
};

fn payment(tag: &[u8; 8], extent: usize) -> (Transaction, UtxoEntry) {
    let mut body = vec![0; extent];
    body[..8].copy_from_slice(tag);
    let point = TransactionOutpoint::new(Hash64::from_u64_word(1), 1);
    let script = p2pkh_mldsa87_spk(&[7; 64]);
    let entry = UtxoEntry::new(100_000_000, script.clone(), 1, false);
    let tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(
            point,
            vec![0; funded_control_envelope().max_signature_script_bytes as usize],
            MAX_TX_IN_SEQUENCE_NUM,
            1,
        )],
        vec![TransactionOutput::new(99_000_000, script)],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0,
        body,
    );
    set_storage(&tx, &entry);
    (tx, entry)
}

fn set_storage(tx: &Transaction, entry: &UtxoEntry) {
    tx.set_mass(
        calc_storage_mass(
            false,
            std::iter::once(UtxoCell::from(entry)),
            std::iter::once(UtxoCell::from(&tx.outputs[0])),
            palw_t12_shipped_params().storage_mass_parameter,
        )
        .unwrap(),
    );
}

#[test]
fn every_fixed_packet_is_priced_independently_including_payer_and_full_transport() {
    let native = NativeCarriageMassParamsV22::from_consensus_params(&palw_t12_shipped_params());
    let room = TESTNET12_INITIAL_POLICY.partition;
    for (tag, kind) in [
        (intent::JOIN, Control::Join),
        (intent::WITHDRAW, Control::Withdraw),
        (common_keys::TAG, Control::Key),
        (common_keys::SPLIT_TAG, Control::Key),
        (common_keys::EVENT_TAG, Control::Key),
        (common_keys::SCHEDULE_TAG, Control::ScheduledKey),
    ] {
        let (len, checks) = kind.cost();
        let (mut tx, entry) = payment(tag, len);
        let e = kind.envelope(&native, room).unwrap();
        let mass = native.non_contextual_envelope(&e).unwrap();
        let wire = crate::mass::transaction_estimated_serialized_size(&tx);
        assert!(wire > len as u64);
        let exact = Resources([mass.compute_mass, mass.transient_mass, checks + 1, wire, wire, 0]);
        assert!(fits(&native, exact, &tx, entry.clone(), true));
        for axis in 0..5 {
            let mut short = exact;
            short.0[axis] -= 1;
            assert!(kind.envelope(&native, short).is_none(), "{kind:?} {axis}");
        }
        assert!(!fits(&native, exact, &tx, entry.clone(), false));
        tx.inputs[0].signature_script.clear();
        assert!(fits(&native, exact, &tx, entry.clone(), false));
        assert!(!fits(&native, exact, &tx, entry, true));
    }
}

#[test]
fn no_cross_kind_headroom_oversized_payer_or_hidden_storage() {
    let native = NativeCarriageMassParamsV22::from_consensus_params(&palw_t12_shipped_params());
    let room = TESTNET12_INITIAL_POLICY.partition;
    let (tx, entry) = payment(intent::WITHDRAW, intent::WITHDRAW_LEN);
    for case in 0..10 {
        let mut changed = tx.clone();
        match case {
            0 => changed.inputs.push(tx.inputs[0].clone()),
            1 => changed.outputs.push(tx.outputs[0].clone()),
            2 => changed.inputs[0].signature_script.push(0),
            3 => changed.inputs[0].sig_op_count = 2,
            4 => changed.outputs[0].script_public_key = p2pkh_mldsa87_spk(&[9; 64]),
            5 => changed.payload.resize(intent::JOIN_LEN, 0),
            6 => changed.set_mass(tx.mass() + 1),
            7 => {
                changed.outputs[0].value = 1;
                set_storage(&changed, &entry);
            }
            8 => changed.outputs[0].value = entry.amount,
            _ => changed.lock_time = 1,
        }
        changed.finalize();
        assert!(!fits(&native, room, &changed, entry.clone(), true), "{case}");
    }
}

fn configured() -> Params {
    let mut params = palw_t12_shipped_params();
    params.palw_tb1_common_roles_v1 = Some(crate::config::params::ForkActivation::new(500));
    params.palw_tb1_generation = Some(Rules {
        prior_params: Default::default(),
        prior_schedule: Default::default(),
        genesis: params.genesis.hash,
        activation_daa: 500,
        candidate_intent: true,
        bounded_role_controls: true,
        protected_key_intake: false,
        shared_job_capacity: false,
        receipt_calendar: true,
        edge_commitments: None,
        follow_plan: None,
        restart: Some(RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 }),
        blue_after_result: [[110, 130, 150, 170, 190, 210], [60, 80, 100, 120, 140, 230], [240, 260, 280, 300, 320, 340]],
        daa_after_start: [[100, 110], [112, 120], [160, 185]],
        max_shift: 3,
    });
    params
}

#[test]
fn activation_and_reorg_recheck_parent_before_the_payment_input() {
    let params = configured();
    let mut state = PalwChainStateV2::genesis();
    let (join, entry) = payment(intent::JOIN, intent::JOIN_LEN);
    assert!(permits(&params, &state, 499, &join, |_| panic!("pre-fence input lookup")).unwrap());
    assert!(!permits(&params, &state, 500, &join, |_| None).unwrap());
    let mut missing = params.clone();
    missing.palw_tb1_common_roles_v1 = None;
    assert!(!permits(&missing, &state, 500, &join, |_| Some(entry.clone())).unwrap());
    assert!(permits(&params, &state, 500, &join, |_| Some(entry.clone())).unwrap());
    let (key, _) = payment(common_keys::TAG, common_keys::PAYLOAD_LEN);
    let legacy = || panic!("payment lookup for legacy or mismatched keys");
    assert!(permits(&params, &state, 500, &key, |_| legacy()).unwrap());
    let row = [intent::LOCK.as_slice(), Hash64::default().as_byte_slice()].concat();
    state.set_kernel_aux_row_for_tests(TABLE, row.clone(), Some(borsh::to_vec(&[Hash64::default(); 4]).unwrap()));
    assert!(!permits(&params, &state, 500, &key, |_| legacy()).unwrap());
    state.set_kernel_aux_row_for_tests(TABLE, row.clone(), Some(vec![1]));
    assert!(permits(&params, &state, 500, &key, |_| legacy()).is_err());
    state.set_kernel_aux_row_for_tests(TABLE, row, None);
    assert!(permits(&params, &state, 500, &key, |_| legacy()).unwrap());
}

#[test]
fn schedule_cannot_borrow_the_last_byte_or_signature_from_a_role_slot() {
    let params = configured();
    let total = TESTNET12_INITIAL_POLICY.partition;
    assert!(fits_in(&params, total));
    let (tx, _) = payment(intent::JOIN, intent::JOIN_LEN);
    let wire = crate::mass::transaction_estimated_serialized_size(&tx);
    let mut room = total;
    room.0[4] = wire - 1;
    assert!(!fits_in(&params, room));
    room.0[4] = wire;
    room.0[2] = 6;
    assert!(!fits_in(&params, room));
    room.0[2] = 7;
    assert!(fits_in(&params, room));
}
