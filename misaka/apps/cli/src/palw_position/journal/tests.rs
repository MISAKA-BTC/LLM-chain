use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    network::{NetworkId, NetworkType},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn fixture() -> (Params, ValidatorKey, Order, Review) {
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let key = ValidatorKey::from_seed([9; 32]);
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let order = Order {
        genesis: params.genesis.hash,
        model: h(6),
        bond: None,
        deadline: 101,
        side: Side::Limit { buy: true, period: 1, tick: 100, lots: 5000, max_fee: 5_000_000, expires_ms: 720000, nonce: 3 },
    };
    let spk = p2pkh_mldsa87_spk(&payer.as_bytes());
    let inputs = (0..2).map(|n| (TransactionOutpoint::new(h(11), n), UtxoEntry::new(30_000_000, spk.clone(), 80, false))).collect();
    let plan = funding::plan(&params, payer, order, inputs).unwrap();
    assert_eq!(plan.inputs.len(), 2);
    let review = Review::new(&params, payer, order, &plan, h(2), Some(h(3)), 100);
    (params, key, order, review)
}

#[test]
fn nonce_cannot_be_reopened_by_switching_order_kind_or_deadline() {
    let (_, _, order, r) = fixture();
    let id = operation(r.payer, order).unwrap();
    let cancel = Order { deadline: 102, side: Side::Cancel { period: 2, target: h(8), nonce: 3 }, ..order };
    assert_eq!(operation(r.payer, cancel).unwrap(), id);
    assert_ne!(operation(h(4), cancel).unwrap(), id);
    assert_ne!(operation(r.payer, Order { side: Side::Cancel { period: 2, target: h(8), nonce: 4 }, ..order }).unwrap(), id);
    assert_ne!(operation(r.payer, Order { genesis: h(99), ..order }).unwrap(), id);
}

#[test]
fn restart_loads_exact_bytes_without_reopening_signature_or_input_reservations() {
    let base = tempfile::tempdir().unwrap();
    let (params, key, order, r) = fixture();
    let id = operation(r.payer, order).unwrap();
    let tx = retain(base.path(), id, &r, &params, &key).unwrap();
    let directory = base.path().join(id.to_string());
    let saved: Review = read(&directory.join("review.json"), MAX_REQUEST).unwrap().unwrap();
    let journal = Journal::resume(&directory, digest(&saved).unwrap()).unwrap();
    let (_, plan) = saved.restore(&params, id).unwrap();
    let packet: Packet = journal.inspect(STAGE, &saved, LIMIT).unwrap().unwrap();
    let original = packet.transaction(&plan).unwrap();
    assert_eq!(borsh::to_vec(&tx).unwrap(), borsh::to_vec(&original).unwrap());
    assert!(retain(base.path(), id, &r, &params, &key).is_err());
    assert!(available(base.path(), saved.inputs.clone()).unwrap().is_empty());
    let stamp = Stamp::new(id, &saved, &original).unwrap();
    write_new_json(&directory.join("dispatch.json"), &stamp).unwrap();
    assert!(write_new_json(&directory.join("dispatch.json"), &stamp).is_err());
    assert!(!directory.join("ack.json").exists());
    std::fs::remove_file(reservation(base.path(), saved.inputs[1].0)).unwrap();
    assert!(check_inputs(base.path(), &saved).is_err());
}

#[test]
fn altered_second_witness_fails_even_with_a_recomputed_packet_hash() {
    let (params, key, order, r) = fixture();
    let (_, plan) = r.restore(&params, operation(r.payer, order).unwrap()).unwrap();
    let mut tx = plan.sign(&params, &key, order).unwrap();
    tx.inputs[1].signature_script[10] ^= 1;
    tx.finalize();
    assert_eq!(tx.id(), r.txid);
    assert!(Packet::new(&tx).unwrap().transaction(&plan).is_err());
}

#[test]
fn no_funding_substitution_or_unsigned_packet() {
    let (params, _, order, mut r) = fixture();
    let id = operation(r.payer, order).unwrap();
    let (_, plan) = r.restore(&params, id).unwrap();
    assert!(Packet::new(&plan.template).unwrap().transaction(&plan).is_err());
    r.inputs[1].0 = r.inputs[0].0;
    assert!(r.restore(&params, id).is_err());
}

#[test]
fn interrupted_input_reservation_never_reopens_an_earlier_grant() {
    let base = tempfile::tempdir().unwrap();
    let (params, key, order, r) = fixture();
    let id = operation(r.payer, order).unwrap();
    write_new_json(&reservation(base.path(), r.inputs[1].0), &h(3)).unwrap();
    assert!(retain(base.path(), id, &r, &params, &key).is_err());
    assert!(!base.path().join(id.to_string()).join("position-sign.completed.json").exists());
    assert!(retain(base.path(), id, &r, &params, &key).is_err());
}

#[test]
fn offline_discovery_survives_a_crash_before_any_packet_or_printout() {
    use std::os::unix::fs::symlink;
    let base = tempfile::tempdir().unwrap();
    let mut expected = Vec::new();
    for n in 1..=66 {
        let id = h(n);
        std::fs::create_dir(base.path().join(id.to_string())).unwrap();
        expected.push(id);
    }
    expected.sort();
    symlink(base.path(), base.path().join(h(99).to_string())).unwrap();
    std::fs::write(base.path().join(h(100).to_string()), b"not a reservation").unwrap();
    std::fs::write(base.path().join("input-placeholder"), b"").unwrap();
    let (first, next) = page(base.path(), None).unwrap();
    assert_eq!(first, expected[..64]);
    assert_eq!(next, first.last().copied());
    let (last, next) = page(base.path(), next).unwrap();
    assert_eq!(last, expected[64..]);
    assert!(next.is_none());
}
