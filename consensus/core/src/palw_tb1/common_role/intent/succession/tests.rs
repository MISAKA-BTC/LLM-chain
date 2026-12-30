use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::PalwBondKeyV2,
    tx::{TransactionInput, TransactionOutput},
};
use libcrux_ml_dsa::ml_dsa_87;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn point(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(id(n), 0)
}

fn position(n: u64) -> Position {
    Position { daa: n, blue: n * 2, edge: n }
}

fn scope(recovery: bool) -> Scope {
    let mut s = Scope {
        network: id(1),
        genesis: id(2),
        rules: id(3),
        predecessor: id(4),
        generation: 5,
        authority: id(17),
        round: Hash64::default(),
        recovery,
        policy: id(8),
        terms: CommonRoleTerms {
            next_suite: id(9),
            next_schedule: id(10),
            service_from_daa: 30,
            service_until_exclusive: 40,
            evidence_until_exclusive: 50,
            exposure_sompi: 100,
            max_candidates: 8,
        },
        window: Window { open: position(10), close: position(20) },
    };
    let purpose = if recovery { Purpose::Independent } else { Purpose::Ordinary };
    s.round = purpose.round(s.transition(), s.rules, s.authority);
    s
}

fn candidate(s: &Scope, n: u64) -> Application {
    Application {
        scope: s.id(),
        participant: CommonRoleSeat { operator: id(100 + n), bond: PalwBondKeyV2(point(200 + n)) },
        keys: std::array::from_fn(|i| id(300 + 4 * n + i as u64)),
        mandate: Mandate {
            payer: id(400 + n),
            join: Fee { input: point(500 + n), cap: 10 },
            registration: Fee { input: point(600 + n), cap: 20 },
            total_cap: 30,
            until_exclusive_daa: 30,
        },
    }
}

fn saved(app: Application) -> Record {
    Record { application: app, accepted: position(10), charged: 9, owner: id(16), receipt: id(17), withdrawn: None }
}

#[test]
fn original_contract_and_both_rounds_are_fixed_before_join() {
    let normal = scope(false);
    let recovery = scope(true);
    Roster::new(normal.clone(), Some(recovery.clone())).unwrap();
    assert!(Roster::new(normal.clone(), None).is_err());
    for case in 0..8 {
        let mut other = recovery.clone();
        match case {
            0 => other.network = id(30),
            1 => other.genesis = id(31),
            2 => other.rules = id(32),
            3 => other.predecessor = id(33),
            4 => other.generation += 1,
            5 => other.round = normal.round,
            6 => other.recovery = false,
            _ => other.window.close.edge = other.window.open.edge,
        }
        assert!(Roster::new(normal.clone(), Some(other)).is_err());
    }
    let mut changed = normal.clone();
    changed.terms.service_from_daa += 1;
    assert_ne!(changed.id(), normal.id());
    changed = normal.clone();
    changed.policy = id(199);
    assert_ne!(changed.id(), normal.id());
}

#[test]
fn seven_proofs_sign_the_same_scope_keys_and_fee_approval() {
    let scope = scope(false);
    let keys: Vec<_> = (1u8..=7).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
    let public = |n: usize| -> &[u8; MLDSA87_PUBKEY_LEN] { keys[n].verification_key.as_slice().try_into().unwrap() };
    let mut a = candidate(&scope, 1);
    a.participant.operator = palw_operator_id_v2(public(1));
    a.keys = std::array::from_fn(|i| channel_commitment(public(i + 2)));
    a.mandate.payer = blake2b_512_address_payload(public(6));
    let sign = |withdraw: bool, recovery: bool| {
        let body = a.message(withdraw);
        let mut packet = body.clone();
        for (i, domain) in domains(recovery).into_iter().enumerate().take(if withdraw { 1 } else { 7 }) {
            if i != 0 {
                packet.extend_from_slice(public(i));
            }
            packet.extend_from_slice(ml_dsa_87::sign(&keys[i].signing_key, &body, domain, [1; 32]).unwrap().as_slice());
        }
        packet
    };
    let check_packet = |pkt: &[u8]| {
        let (parsed, _) = Application::parse(pkt)?;
        parsed.authenticate(&scope, public(0), pkt)
    };
    let mut packet = sign(false, false);
    assert_eq!(packet.len(), JOIN_LEN);
    check_packet(&packet).unwrap();
    assert!(!super::super::framed(&packet));
    assert!(check_packet(&sign(false, true)).is_err());
    assert!(check_packet(&packet[..packet.len() - 1]).is_err());
    assert!(a.authenticate(&scope, public(1), &packet).is_err());
    for index in [8, BODY - 16, BODY - 1, BODY, WITHDRAW_LEN + MLDSA87_PUBKEY_LEN, JOIN_LEN - 1] {
        packet[index] ^= 1;
        assert!(check_packet(&packet).is_err(), "altered byte {index}");
        packet[index] ^= 1;
    }
    let (first, rest) = packet[WITHDRAW_LEN + ROW..].split_at_mut(ROW);
    first.swap_with_slice(&mut rest[..ROW]);
    assert!(check_packet(&packet).is_err());
    let mut withdrawal = sign(true, false);
    assert_eq!(withdrawal.len(), WITHDRAW_LEN);
    check_packet(&withdrawal).unwrap();
    withdrawal[BODY..].copy_from_slice(&packet[BODY..WITHDRAW_LEN]);
    assert!(check_packet(&withdrawal).is_err());
}

#[test]
fn placement_is_half_open_on_each_clock_and_withdrawal_cannot_replace_a_candidate() {
    let normal = scope(false);
    let mut roster = Roster::new(normal.clone(), Some(scope(true))).unwrap();
    let app = candidate(&normal, 1);
    let before = position(19);
    assert!(roster.placement(0, &app, position(9), false).is_err());
    assert_eq!(roster.placement(0, &app, position(10), false).unwrap(), 0);
    assert_eq!(roster.placement(0, &app, before, false).unwrap(), 0);
    assert!(roster.placement(0, &app, before, true).is_err());
    let late = [Position { daa: 20, ..before }, Position { blue: 40, ..before }, Position { edge: 20, ..before }, position(21)];
    for at in late {
        assert!(roster.placement(0, &app, at, false).is_err());
    }
    roster.rows[0].push(saved(app));
    for at in late {
        assert!(roster.placement(0, &app, at, true).is_err());
    }
    assert_eq!(roster.placement(0, &app, before, true).unwrap(), 0);
    let mut other = app;
    other.mandate.total_cap += 1;
    assert!(roster.placement(0, &other, before, true).is_err());
    roster.rows[0][0].withdrawn = Some((position(11), id(90)));
    assert!(roster.placement(0, &app, before, true).is_err());
    assert!(roster.placement(0, &app, before, false).is_err());
    assert!(roster.reserved(app.mandate.registration.input));
}

#[test]
fn no_duplicate_operator_bond_key_or_payment_across_lanes() {
    let normal = scope(false);
    let recovery = scope(true);
    let mut roster = Roster::new(normal.clone(), Some(recovery.clone())).unwrap();
    let a = candidate(&normal, 1);
    roster.rows[0].push(saved(a));
    let mut b = candidate(&normal, 2);
    b.participant.operator = a.participant.operator;
    assert!(roster.placement(0, &b, position(11), false).is_err());
    b = candidate(&normal, 2);
    b.participant.bond = a.participant.bond;
    assert!(roster.placement(0, &b, position(11), false).is_err());
    for (lane, s) in [&normal, &recovery].into_iter().enumerate() {
        let b = candidate(s, 2);
        assert!(roster.placement(lane, &b, position(11), false).is_ok());
        for case in 0..5 {
            let mut bad = b;
            match case {
                0 => bad.keys[2] = a.keys[1],
                1 => bad.mandate.join.input = a.mandate.registration.input,
                2 => bad.mandate.registration.input = a.mandate.join.input,
                3 => bad.mandate.registration.input = a.participant.bond.0,
                _ => bad.participant.bond.0 = a.mandate.registration.input,
            }
            assert!(roster.placement(lane, &bad, position(11), false).is_err());
        }
    }
    assert_eq!(roster.exposure(1, a.participant).unwrap(), 200);
    roster.scopes[1].as_mut().unwrap().terms.exposure_sompi = u64::MAX;
    assert!(roster.exposure(1, a.participant).is_err());
}

#[test]
fn payer_approves_exact_mature_inputs_and_own_change_with_bounded_fees() {
    let s = scope(false);
    let app = candidate(&s, 1);
    let m = app.mandate;
    assert!(m.valid(app.participant, &s));
    assert!(!Mandate { total_cap: 29, ..m }.valid(app.participant, &s));
    assert!(!Mandate { registration: m.join, ..m }.valid(app.participant, &s));
    assert!(!Mandate { until_exclusive_daa: 29, ..m }.valid(app.participant, &s));
    let coin = UtxoEntry::new(100, p2pkh_mldsa87_spk(&m.payer.as_bytes()), 10, true);
    let make = |p: TransactionOutpoint, value| {
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(p, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            vec![TransactionOutput::new(value, coin.script_public_key.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1],
        )
    };
    let good = make(m.join.input, 90);
    assert_eq!(m.charge(m.join, &good, &coin, 12, 2, 0).unwrap(), 10);
    assert!(m.charge(m.join, &good, &coin, 11, 2, 0).is_err());
    assert!(m.charge(m.join, &good, &coin, 30, 2, 0).is_err());
    assert!(m.charge(m.join, &make(m.join.input, 89), &coin, 12, 2, 0).is_err());
    assert!(m.charge(m.registration, &good, &coin, 12, 2, 10).is_err());
    let mut second = make(m.registration.input, 80);
    assert_eq!(m.charge(m.registration, &second, &coin, 29, 2, 10).unwrap(), 20);
    assert!(m.charge(m.registration, &second, &coin, 29, 2, 11).is_err());
    assert!(m.charge(m.registration, &second, &coin, 29, 2, u64::MAX).is_err());
    second.outputs[0].script_public_key = p2pkh_mldsa87_spk(&[8; 64]);
    assert!(m.charge(m.registration, &second, &coin, 29, 2, 10).is_err());
}

#[test]
fn fee_witness_work_and_wire_bytes_are_not_borrowed_from_the_legacy_profile() {
    let params = crate::config::params::palw_t12_shipped_params();
    let join = carrier::demand(&params, false).unwrap();
    let withdrawal = carrier::demand(&params, true).unwrap();
    assert_eq!(join.0[2], 8);
    assert_eq!(withdrawal.0[2], 2);
    assert_eq!(join.0[3] - withdrawal.0[3], (JOIN_LEN - WITHDRAW_LEN) as u64);
    assert!(join.0[3] > JOIN_LEN as u64);
    assert_eq!(join.0[3], join.0[4]);
}

#[test]
fn stable_cut_rechecks_selected_bonds_and_payment_history_before_freeze() {
    use crate::{
        config::params::{ForkActivation, palw_t12_shipped_params},
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwBlockContextV2, palw_bond_state_from_registration_v2},
    };
    // Only the post-admission intersection is under test. The seven actual
    // signatures, placement, fee and clock checks are separate regressions.
    let mut params = palw_t12_shipped_params();
    params.palw_tb1_common_roles_v1 = Some(ForkActivation::new(1));
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("missing common ledger") };
    let posted = bundle.state.min_collateral_sompi().max(1_000_000);
    let mut state = PalwChainStateV2::genesis();
    state.set_kernel_aux_row_for_tests(TABLE, vec![], None);
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: id(60), daa_score: 20, blue_score: 40, subsidy: 0 }));
    let mut s = Scope { network: Transition::network_id(params.net), genesis: params.genesis.hash, ..scope(false) };
    s.round = Purpose::Return.round(s.transition(), s.rules, s.authority);
    let mut r = Roster::new(s.clone(), None).unwrap();
    let mut coins = std::collections::HashMap::new();
    for n in 1..=5 {
        let mut a = candidate(&s, n);
        let owner = [n as u8; MLDSA87_PUBKEY_LEN];
        let bond = palw_bond_state_from_registration_v2(&owner, &owner, posted, id(n), 1, Default::default());
        a.participant.operator = bond.operator_id;
        state.set_bond_for_tests(a.participant.bond, Some(bond));
        coins.insert(a.participant.bond.0, UtxoEntry::new(posted, p2pkh_mldsa87_spk(&[1; 64]), 1, false));
        coins.insert(a.mandate.registration.input, UtxoEntry::new(99, p2pkh_mldsa87_spk(&a.mandate.payer.as_bytes()), 1, false));
        let accepted = position(9 + n);
        let slot = r.placement(0, &a, accepted, false).unwrap();
        r.rows[0].insert(slot, Record { owner: channel_commitment(&owner), accepted, receipt: id(2000 + n), ..saved(a) });
    }
    let lookup = |p: &TransactionOutpoint| Ok(coins.get(p).cloned());
    assert!(r.freeze(&params, &state, position(19), false, lookup).is_err());
    let all = r.freeze(&params, &state, position(20), false, lookup).unwrap();
    assert_eq!(all.candidates.len(), 5);
    let first = r.rows[0][0].application;
    assert_eq!(all.key_id(first.participant), Some(super::super::key_id(&first.keys)));
    let cut = r
        .freeze(&params, &state, position(20), false, |p| {
            if *p == first.mandate.registration.input {
                return Ok(None);
            }
            lookup(p)
        })
        .unwrap();
    assert_eq!(cut.candidates.len(), 4);
    assert_ne!(cut.root, all.root);
    assert!(cut.key_id(first.participant).is_none());
    let reopened: Roster = borsh::from_slice(&borsh::to_vec(&r).unwrap()).unwrap();
    let snapshot = reopened.reopen_frozen(0, &cut.candidates, id(60), state.state_root(), position(20), cut.root).unwrap();
    assert_eq!(snapshot.keys, cut.keys);
    assert!(reopened.reopen_frozen(0, &all.candidates, id(60), state.state_root(), position(20), cut.root).is_err());
    assert!(
        r.freeze(&params, &state, position(20), false, |p| {
            if *p == first.mandate.registration.input {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            lookup(p)
        })
        .is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock)
    );
    state.set_bond_for_tests(first.participant.bond, None);
    assert_eq!(r.freeze(&params, &state, position(20), false, lookup).unwrap().candidates, cut.candidates);
    state.set_bond_for_tests(cut.candidates[0].bond, None);
    assert!(r.freeze(&params, &state, position(20), false, lookup).is_err());
}

mod history;
