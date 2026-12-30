use super::*;
use crate::{
    palw_state_v2::{PalwBondKeyV2, palw_bond_state_from_registration_v2},
    palw_tb1::common_role::{
        CommonRoleTerms,
        intent::succession::{Application, Fee, Mandate, Scope},
        promotion::{Roster as Ranked, Window},
    },
};
use libcrux_ml_dsa::ml_dsa_87;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn point(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(id(n), 0)
}

fn at(n: u64) -> Position {
    Position { daa: n, blue: 2 * n, edge: n }
}

// This test begins at a selected, authenticated admission index. The native
// payment witness and the original draw are checked at their own entry points.
fn selected() -> (StoredRegistration, Election, Roster, Registration, Transaction) {
    let mut scope = Scope {
        network: id(1),
        genesis: id(2),
        rules: id(3),
        predecessor: id(4),
        generation: 5,
        authority: id(17),
        round: Hash64::default(),
        recovery: false,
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
        window: Window { open: at(10), close: at(20) },
    };
    scope.round = Purpose::Return.round(scope.transition(), scope.rules, scope.authority);
    let pairs: Vec<_> = (1u8..=6).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
    let public = |i: usize| -> &Owner { pairs[i].verification_key.as_slice().try_into().unwrap() };
    let bond = palw_bond_state_from_registration_v2(public(0), public(2), 1_000_000, id(102), 1, Default::default());
    let seat = CommonRoleSeat { operator: bond.operator_id, bond: PalwBondKeyV2(point(103)) };
    let mut state = PalwChainStateV2::genesis();
    state.set_bond_for_tests(seat.bond, Some(bond));
    let mut draw = Election {
        contract: id(44),
        purpose: Purpose::Return,
        result: id(45),
        roster: Ranked { round: scope.round, freeze: id(22), ranked: vec![], windows: vec![Window { open: at(20), close: at(29) }] },
        keys: vec![],
    };
    let binding = CommonDutyKeyBinding {
        network: scope.network,
        assignment: draw.binding_id(),
        operator: seat.operator,
        bond: seat.bond,
        seat: 0,
        signing_key: *public(1),
        channels: [3, 4, 5].map(|i| channel_commitment(public(i))),
    };
    let mut history = vec![];
    for n in 0..4u64 {
        let participant = if n == 0 { seat } else { CommonRoleSeat { operator: id(200 + n), bond: PalwBondKeyV2(point(210 + n)) } };
        let keys = if n == 0 { intent::binding_keys(&binding) } else { std::array::from_fn(|i| id(300 + 4 * n + i as u64)) };
        let owner = if n == 0 { channel_commitment(public(0)) } else { id(400 + n) };
        let mandate = Mandate {
            payer: id(500 + n),
            join: Fee { input: point(600 + n), cap: 10 },
            registration: Fee { input: point(700 + n), cap: 20 },
            total_cap: 30,
            until_exclusive_daa: 30,
        };
        draw.roster.ranked.push(participant);
        draw.keys.push(intent::key_id(&keys));
        let app = Application { scope: scope.id(), participant, keys, mandate };
        history.push((app, at(11 + n), 8u64, owner, id(800 + n), None::<(Position, Hash64)>));
    }
    history.sort_by_key(|row| row.0.participant.operator);
    let index = borsh::to_vec(&([Some(scope), None], [history, vec![]])).unwrap();
    let intents: Roster = borsh::from_slice(&index).unwrap();
    intents.validate_ranking(0, &draw.roster, &draw.keys).unwrap();
    let msg = draw.registration_message(&binding).unwrap();
    let mut payload = msg.clone();
    for (i, domain) in DOMAINS.into_iter().enumerate() {
        if i >= 2 {
            payload.extend_from_slice(public(i));
        }
        payload.extend_from_slice(ml_dsa_87::sign(&pairs[i].signing_key, &msg, domain, [1; 32]).unwrap().as_slice());
    }
    authenticate(&binding, public(0), &msg, &payload[msg.len()..]).unwrap();
    let tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point(700), vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(90, p2pkh_mldsa87_spk(id(500).as_byte_slice()))],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let row = Registration { slot: 0, seat, keys: draw.keys[0], accepted: at(21), block: id(110) };
    let receipt = |row| Receipt { row, binding: binding.clone(), fee: 10, txid: tx.id(), new_root: id(112) };
    assert!(StoredRegistration::capture(receipt(Registration { slot: 1, ..row }), &tx, &state).is_err());
    let saved = StoredRegistration::capture(receipt(row), &tx, &state).unwrap();
    assert_eq!(saved.binding(), &binding);
    assert_eq!(saved.txid(), tx.id());
    (saved, draw, intents, row, tx)
}

#[test]
fn selected_registration_rechecks_each_signature_even_with_a_matching_transaction_id() {
    let (saved, draw, intents, row, mut tx) = selected();
    let bytes = borsh::to_vec(&saved).unwrap();
    assert_eq!(bytes.len(), StoredRegistration::BYTES);
    assert!(borsh::from_slice::<StoredRegistration>(&bytes[..bytes.len() - 1]).is_err());
    let restored: StoredRegistration = borsh::from_slice(&bytes).unwrap();
    assert_eq!(restored.reopen(&draw, &intents).unwrap(), row);
    let mut offset = 0;
    for i in 0..6 {
        if i >= 2 {
            offset += MLDSA87_PUBKEY_LEN;
        }
        let mut damaged = restored.clone();
        damaged.proof[offset] ^= 1;
        tx.payload[TAG.len() + BODY_LEN + offset] ^= 1;
        tx.finalize();
        damaged.txid = tx.id();
        assert!(damaged.reopen(&draw, &intents).is_err(), "signature {i}");
        tx.payload[TAG.len() + BODY_LEN + offset] ^= 1;
        offset += MLDSA87_SIGNATURE_LEN;
    }
    assert_eq!(offset, PROOF_BYTES);
}

#[test]
fn original_owner_payment_and_assignment_are_required_on_reopen() {
    let (saved, mut draw, intents, _, _) = selected();
    for case in 0..9 {
        let mut damaged = saved.clone();
        match case {
            0 => damaged.owner[0] ^= 1,
            1 => damaged.fee = 21,
            2 => damaged.accepted = at(30),
            3 => damaged.binding.network = id(77),
            4 => damaged.binding.channels.swap(1, 2),
            5 => damaged.change += 1,
            6 => damaged.txid = id(78),
            7 => damaged.binding.seat = 1,
            _ => damaged.change = u64::MAX,
        }
        assert!(damaged.reopen(&draw, &intents).is_err(), "case {case}");
    }
    draw.purpose = Purpose::Independent;
    assert!(saved.reopen(&draw, &intents).is_err());
    draw.purpose = Purpose::Return;
    draw.result = id(79);
    assert!(saved.reopen(&draw, &intents).is_err());
}
