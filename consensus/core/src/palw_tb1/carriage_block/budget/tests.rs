use super::*;
use crate::{
    config::params::DEVNET_PARAMS,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mass::{MassCalculator, transaction_estimated_serialized_size},
    palw_state_v2::{PalwBlockContextV2, qf1_terminal_court::TABLE},
    palw_tb1::{
        rebootstrap::{RecoveryPlan, RecoveryRound},
        stage_capacity::{ACTIVE, RECORD, Reservation, TESTNET12_INITIAL_POLICY},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, ScriptPublicKey, TransactionInput, TransactionOutput},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn entry(amount: u64) -> UtxoEntry {
    UtxoEntry::new(amount, ScriptPublicKey::new(0, Default::default()), 9, false)
}

const BALANCE: u64 = 100_000_000;

fn packet(n: u64, fee: u64, bytes: usize) -> Transaction {
    let tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(TransactionOutpoint::new(h(n), 0), vec![7; 32], MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(BALANCE - fee, ScriptPublicKey::new(0, Default::default()))],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        vec![1; bytes],
    );
    let mass = MassCalculator::new_with_consensus_params(&DEVNET_PARAMS);
    let storage = mass.calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry(BALANCE)])).unwrap();
    tx.set_mass(storage.storage_mass);
    tx
}

fn original(kind: Kind, tx: &Transaction) -> payload::Original {
    payload::Original { kind, transaction: tx.id(), id: h(99), purpose: None, round: None }
}

#[test]
fn original_signatures_and_all_three_mass_axes_are_independent_of_the_header_proof() {
    let tx = packet(1, 1000, 512);
    let mass = MassCalculator::new_with_consensus_params(&DEVNET_PARAMS).calc_non_contextual_masses(&tx);
    let txs = std::slice::from_ref(&tx);
    for (kind, inner) in [
        (Kind::Register, 7),
        (Kind::PaidJob, 3),
        (Kind::Start, 0),
        (Kind::InitialLease, 8),
        (Kind::NextLease, 8),
        (Kind::Ready, 1),
        (Kind::Vss, 1),
        (Kind::Short, 3),
        (Kind::Share, 1),
        (Kind::Certificate, 0),
        (Kind::Authorization, 3),
        (Kind::Handover, 0),
    ] {
        let got = meter::measure(&DEVNET_PARAMS, &original(kind, &tx), txs, &[(tx.id(), 1000)], |_| Some(entry(BALANCE))).unwrap();
        assert_eq!(got.signatures, 4 + 1 + inner);
        assert_eq!(got.fee_sompi, 1000);
        let bytes = transaction_estimated_serialized_size(&tx) + super::super::BYTES as u64;
        assert_eq!(got.packet().unwrap(), [1, bytes, mass.compute_mass, mass.transient_mass, tx.mass(), bytes + got.signatures]);
        assert_eq!(got.resources.0[5], super::super::BYTES as u64);
        assert!(got.resources.0[3] > bytes);
        assert_eq!(got, borsh::from_slice::<Charge>(&borsh::to_vec(&got).unwrap()).unwrap());
    }
}

#[test]
fn freeze_and_disclosure_consume_one_position_but_both_actual_invoices() {
    let exec = packet(2, 1050, 128);
    let program = packet(3, 1100, 1024);
    let row = original(Kind::ExecFreeze, &exec);
    let fees = [(exec.id(), 1050), (program.id(), 1100)];
    let txs = [exec, program];
    let read = |body: &[Transaction], invoice: &[(Hash64, u64)]| {
        meter::measure(&DEVNET_PARAMS, &row, body, invoice, |_| Some(entry(BALANCE)))
    };
    let charge = read(&txs, &fees).unwrap();
    assert_eq!((charge.packet().unwrap()[0], charge.fee_sompi, charge.signatures), (1, 2150, 6));
    let calc = MassCalculator::new_with_consensus_params(&DEVNET_PARAMS);
    let a = calc.calc_non_contextual_masses(&txs[0]);
    let b = calc.calc_non_contextual_masses(&txs[1]);
    assert_eq!(charge.resources.0[0], a.compute_mass + b.compute_mass);
    assert_eq!(charge.resources.0[1], a.transient_mass + b.transient_mass);
    assert_eq!(charge.storage_mass, txs[0].mass() + txs[1].mass());
    assert!(read(&txs[..1], &fees[..1]).is_err());
    assert!(read(&txs, &fees[..1]).is_err());
    assert!(read(&txs, &[fees[1], fees[0]]).is_err());
    assert!(read(&txs, &[fees[0], (fees[1].0, 1101)]).is_err());
    assert!(read(&[txs[0].clone(), packet(2, 1100, 1024)], &[fees[0], (packet(2, 1100, 1024).id(), 1100)]).is_err());
    assert!(meter::measure(&DEVNET_PARAMS, &row, &txs, &fees, |_| None).is_err());
    txs[1].set_mass(txs[1].mass() + 1);
    assert!(read(&txs, &fees).is_err());
}

#[test]
fn reject_any_resource_overage_and_never_wrap_reader_work_or_hide_dust() {
    let charge = Charge { resources: Resources([7, 9, 3, 15, 14, 6]), storage_mass: 9, signatures: 3, fee_sompi: 7 };
    assert!(charge.within(charge.resources).is_ok());
    for axis in 0..6 {
        let mut budget = charge.resources;
        budget.0[axis] -= 1;
        assert!(charge.within(budget).is_err());
    }
    assert!(Charge { storage_mass: 10, ..charge }.within(charge.resources).is_err());
    let mut overflow = charge;
    overflow.resources.0[4] = u64::MAX;
    assert!(overflow.packet().is_err());
    let tx = packet(4, BALANCE - 1, 12);
    assert!(meter::measure(&DEVNET_PARAMS, &original(Kind::Short, &tx), &[tx.clone()], &[(tx.id(), BALANCE - 1)],
        |_| Some(entry(BALANCE))).is_err());
}

#[test]
fn only_the_owning_hcr_can_spend_a_phase_and_it_cannot_take_the_court_turn() {
    let mut state = PalwChainStateV2::genesis();
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(3), blue_score: 100, daa_score: 30, subsidy: 0 }));
    let owner = h(4);
    let plan = RecoveryPlan {
        suite: h(7),
        roster: h(8),
        rounds: std::array::from_fn(|index| RecoveryRound {
            vss_and_freeze_blue: [10, 11, 12, 13, 14, 17],
            release_from_daa: 20,
            deadline_exclusive_daa: if index == 2 { 64 } else { 30 },
            freeze_policy: h(9),
        }),
    };
    let policy = TESTNET12_INITIAL_POLICY;
    let row = Reservation::make(&policy, owner, &plan, 9, 10, 80, 1).unwrap();
    state.set_kernel_aux_row_for_tests(TABLE, ACTIVE.to_vec(), Some(borsh::to_vec(&vec![owner]).unwrap()));
    state.set_kernel_aux_row_for_tests(TABLE, [RECORD, owner.as_byte_slice()].concat(), Some(borsh::to_vec(&row).unwrap()));
    let turn = HandoverTurn { assignment: owner, rate: policy.phases[2][7] };
    let load = [1, 1024, 1024, 4096, 1, 1100];
    assert!(!state.tb1_conditional_packet_room(101, 40, load, 2048, 1024, [0; 2]).unwrap());
    let fits = |blue, daa, role: &HandoverTurn| state.tb1_handover_packet_room(blue, daa, role, load, 2048, 1024).unwrap();
    assert!(fits(101, 40, &turn));
    assert!(!fits(101, 35, &turn));
    assert!(!fits(100, 40, &turn));
    assert!(!fits(101, 40, &HandoverTurn { assignment: h(5), rate: turn.rate }));
    assert!(turn.residual([0; 6]).is_err());
}

#[test]
fn paid_original_charges_all_four_inputs_and_all_nested_consents() {
    let txs = [1, 2, 3, 4].map(|n| packet(n, 1000, 512));
    let fees = txs.each_ref().map(|tx| (tx.id(), 1000));
    let row = original(Kind::PaidOriginal, &txs[2]);
    let read = |n: usize, fees: &[(Hash64, u64)]| {
        meter::measure(&DEVNET_PARAMS, &row, &txs[..n], fees, |_| Some(entry(BALANCE)))
    };
    let charge = read(4, &fees).unwrap();
    assert_eq!((charge.signatures, charge.fee_sompi, charge.packet().unwrap()[0]), (14, 4000, 1));
    assert!(read(3, &fees[..3]).is_err());
    assert!(read(4, &fees[..3]).is_err());
    let mut other = fees;
    other[3].1 += 1;
    assert!(read(4, &other).is_err());
}

#[test]
fn paid_original_needs_both_the_winner_mass_and_the_live_lease_overhead() {
    use crate::palw_tb1::winner_capacity::ServiceVector;
    let charge = Charge { resources: Resources([104000, 245000, 14, 70000, 65000, 18543]), storage_mass: 120, signatures: 14, fee_sompi: 4000 };
    let rate = ServiceVector { compute_mass: 104000, transient_mass: 245000, verification_units: 1 };
    let lease = Resources([56019, 181236, 14, 70000, 65000, 18543]);
    assert!(charge.within(lease).is_err());
    assert!(charge.within(charge.original_limits(rate, lease).unwrap()).is_ok());
    for axis in 2..6 {
        let mut short = lease;
        short.0[axis] -= 1;
        assert!(charge.within(charge.original_limits(rate, short).unwrap()).is_err());
    }
    for short in [
        ServiceVector { compute_mass: 103999, ..rate },
        ServiceVector { transient_mass: 244999, ..rate },
        ServiceVector { verification_units: 0, ..rate },
    ] {
        assert!(charge.original_limits(short, lease).is_err());
    }
}
