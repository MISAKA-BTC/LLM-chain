use super::super::tests::{h, terms};
use super::*;
use libcrux_ml_dsa::ml_dsa_87;

fn sample() -> (Capacity, CustodyBatch, Vec<Reference>) {
    let c = terms();
    let round = h(52);
    let mut slots = [[0; 4]; MAX_BATCH];
    slots[..3].copy_from_slice(&[[0, 0, 0, 1], [2, 0, 0, 4], [3, 1, 1, 0]]);
    let rows: Vec<_> = slots[..3]
        .iter()
        .enumerate()
        .map(|(i, slot)| Reference {
            grant: c.id(),
            lease: c.lease.unwrap(),
            model: c.model,
            opening: c.opening,
            lane: c.lane,
            sequence: 3,
            boundary: 4,
            round,
            accepted: fast_vss::PhaseCutV1 {
                block: h(40 + i as u8),
                blue_score: 5 + i as u64,
                daa_score: 7,
                clock_ms: 1000 + i as u64,
            },
            source: packet_id(&source(round, *slot).unwrap()),
            original: h(30 + i as u8),
            length: 5_000,
        })
        .collect();
    (c, compose(&c, round, slots, &rows).unwrap(), rows)
}

#[test]
fn custody_batch_binds_order_grant_and_each_original() {
    let (c, b, mut rows) = sample();
    b.check_references(&c, &rows).unwrap();
    assert_eq!(compose(&c, b.round, b.slots, &rows).unwrap(), b);
    rows.swap(0, 1);
    assert!(b.check_references(&c, &rows).is_err());
    rows.swap(0, 1);
    assert!(b.check_references(&c, &rows[..2]).is_err());
    let mut cut = rows[2].accepted;
    cut.block = h(95);
    for altered in [
        Reference { original: h(98), ..rows[2] },
        Reference { accepted: cut, ..rows[2] },
        Reference { sequence: 5, ..rows[2] },
        Reference { boundary: 3, ..rows[2] },
        Reference { opening: h(97), ..rows[2] },
        Reference { length: 4999, ..rows[2] },
    ] {
        assert!(b.check_references(&c, &[rows[0], rows[1], altered]).is_err());
    }
    assert!(b.check_references(&Capacity { until_daa: c.until_daa - 1, ..c }, &rows).is_err());
}

#[test]
fn custody_batch_rejects_aliases_oversize_and_partial_replay() {
    let (_, b, _) = sample();
    for count in [0, MAX_BATCH as u8 + 1, u8::MAX] {
        assert!(CustodyBatch { count, ..b }.sources().is_err())
    }
    for (i, slot) in [(0, b.slots[1]), (2, [3, 0, 0, 1]), (3, [1, 0, 0, 0]), (0, [0, 1, 1, 1]), (0, [4, 0, 0, 0])] {
        let mut bad = b;
        bad.slots[i] = slot;
        assert!(bad.sources().is_err());
    }
    let receipt = h(73);
    assert!(!already_selected(&[None, None], receipt).unwrap());
    assert!(already_selected(&[Some(receipt); 3], receipt).unwrap());
    assert!(already_selected(&[Some(receipt), None], receipt).is_err());
    assert!(already_selected(&[Some(receipt), Some(h(74))], receipt).is_err());
}

#[test]
fn custody_batch_four_signed_slots_and_fixed_wire() {
    let (c, b, _) = sample();
    let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 138; 32]));
    let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let signatures: Signatures = std::array::from_fn(|i| {
        ml_dsa_87::sign(&actors[i].signing_key, b.id().as_byte_slice(), CONTEXT, [0; 32]).unwrap().as_slice().try_into().unwrap()
    });
    let mut packet = SignedBatch { terms: b, signatures };
    verify(&keys, &packet.signatures, b.id(), CONTEXT).unwrap();
    let wire = borsh::to_vec(&packet).unwrap();
    assert_eq!(wire.len(), 419 + 4 * crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN);
    let mut reader = NativeWireReaderV1::new(wire.as_slice(), wire.len() as u64);
    SignedBatch::scan_native_wire_v1(&mut reader).unwrap();
    assert_eq!(reader.remaining(), 0);
    assert!(borsh::from_slice::<SignedBatch>(&wire[..wire.len() - 1]).is_err());
    assert!(verify(&keys, &packet.signatures, b.id(), TRANSFER_CONTEXT).is_err());
    assert!(verify(&keys, &packet.signatures, CustodyBatch { references: h(99), ..b }.id(), CONTEXT).is_err());
    let empty = PalwChainStateV2::genesis();
    assert!(packet.verify_selected(&empty, &c).is_err());
    assert!(next_batch(&empty, &c, b.round).is_err());
    packet.signatures[3][0] ^= 1;
    assert!(verify(&keys, &packet.signatures, b.id(), CONTEXT).is_err());
}
