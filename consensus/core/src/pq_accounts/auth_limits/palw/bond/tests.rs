use super::*;
use crate::{
    Hash64,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN as SIG,
    palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOpeningV1, PalwArtifactOperandV1},
    palw_execution_lane_v1::{PalwExecEquivocationV1, PalwExecSignedRoundV1},
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    pq_accounts::{
        auth_limits::{Block, native_static},
        native,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionInput, TransactionOutpoint},
};

fn bond() -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(19), 3))
}

fn carried(object: Object, n: u32) -> Transaction {
    let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    let mut script = native::MAGIC.to_vec();
    script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
    let inputs =
        (0..n).map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(20), i), script.clone(), 0, 1)).collect();
    Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

#[test]
fn both_permit_signatures_and_native_inputs_share_the_replayed_ceiling() {
    let side = PalwExecSignedRoundV1 { pre_pow_hash: Hash64::from_u64_word(42), timestamp_ms: 8, nonce: 17, signature: vec![0; SIG] };
    let mut evidence = PalwExecEquivocationV1 {
        version: PALW_EXEC_EQUIVOCATION_VERSION_V1,
        span: 3,
        round: 1,
        permit_index: 0,
        bond: bond(),
        first: side.clone(),
        second: side,
    };
    let tx = |e: &PalwExecEquivocationV1, n| carried(Object::RoundPermitEquivocated { evidence: Box::new(e.clone()) }, n);
    evidence.second.signature[0] = 1;
    assert!(native_static(&tx(&evidence, 0)).is_err());
    evidence.second.nonce += 1;
    let exact = tx(&evidence, 16);
    let over = tx(&evidence, 17);
    assert_eq!(native_static(&tx(&evidence, 0)).unwrap(), seats(2).unwrap());
    for _ in 0..2 {
        let mut meter = Block::default();
        meter.reserve_native(&exact).unwrap();
        assert!(meter.reserve_native(&over).is_err());
        assert_eq!(meter.used(), seats(18).unwrap());
    }
    evidence.second.signature.pop();
    assert!(native_static(&tx(&evidence, 0)).is_err());
    evidence.second.signature.push(0);
    evidence.permit_index = PALW_EXEC_MAX_PERMITS_PER_ROUND_V1;
    assert!(native_static(&tx(&evidence, 0)).is_err());
}

fn sample(n: usize) -> PalwArtifactOperandV1 {
    PalwArtifactOperandV1 { tensor_name: "input".into(), layer: Some(0), row_start: 0, bytes: vec![7; n] }
}

fn quote(shard: bool, proof: PalwArtifactMultiproofV1) -> io::Result<Usage> {
    let class_id = Hash64::from_u64_word(9);
    let signature = vec![0; SIG];
    let proof = Box::new(proof);
    // Shape only. The fresh paid Genesis licence-issuer gate still
    // refuses a new TirSeatReadinessProved under the retired contract.
    let object = if shard {
        Object::TirSeatReadinessProved { bond: bond(), class_id, shard: 2, span: 7, proof, signature }
    } else {
        Object::SeatReadinessProvedV2 { bond: bond(), class_id, span: 7, proof, signature }
    };
    native_static(&carried(object, 1))
}

#[test]
fn readiness_counts_one_signature_and_preserves_only_the_original_full_width_exception() {
    let width = PALW_READINESS_V2_CHUNKS_V1;
    let mut proof =
        PalwArtifactMultiproofV1 { leaf_count: width, opened: (0..width).map(|i| (i, sample(1))).collect(), siblings: vec![] };
    proof.opened[0].1 = sample(PALW_READINESS_V2_OPERAND_MAX_BYTES_V1 - (width as usize - 1));
    for shard in [false, true] {
        assert_eq!(quote(shard, proof.clone()).unwrap(), seats(2).unwrap());
    }
    proof.opened[1].1.bytes.push(0);
    assert!(quote(true, proof.clone()).is_err());
    assert_eq!(quote(false, proof.clone()).unwrap(), seats(2).unwrap());
    proof.opened[0].1.bytes.push(0);
    proof.opened.pop();
    assert!(quote(false, proof).is_err());
}

#[test]
fn readiness_refuses_duplicate_rows_overlong_lists_and_trailing_data_before_decode() {
    let class_id = Hash64::from_u64_word(1);
    let mut data = sample(3);
    data.layer = None;
    let opening = PalwArtifactOpeningV1 { operand: data, leaf_index: 0, leaf_count: 1, path: vec![] };
    let mut tx = carried(Object::SeatReadinessProved { bond: bond(), class_id, span: 1, opening, signature: vec![0; SIG] }, 1);
    assert_eq!(native_static(&tx).unwrap(), seats(2).unwrap());
    tx.payload.push(0);
    assert!(native_static(&tx).is_err());
    tx.payload.pop();
    let name_start = 3 + BOND + 64 + 8;
    tx.payload[name_start..name_start + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(native_static(&tx).is_err());

    let width = PALW_READINESS_V2_CHUNKS_V1;
    for rows in [vec![], vec![0, 0], vec![2, 1], vec![width + 1], (0..=width).collect()] {
        let proof = PalwArtifactMultiproofV1 {
            leaf_count: width + 1,
            opened: rows.into_iter().map(|i| (i, sample(1))).collect(),
            siblings: vec![],
        };
        assert!(quote(false, proof.clone()).is_err());
        assert!(quote(true, proof).is_err());
    }
}

#[test]
fn reporter_commit_adds_one_bond_check_and_reveal_keeps_every_native_input() {
    let digest = Hash64::from_u64_word(44);
    let commit = |n, width| carried(Object::ReporterCommitted { commitment: digest, reporter: bond(), signature: vec![0; width] }, n);
    let reveal = |n| carried(Object::ReporterRevealed { offence_key: digest, reporter: bond(), salt: [3; 32] }, n);
    assert_eq!(native_static(&commit(0, SIG)).unwrap(), seats(1).unwrap());
    assert_eq!(native_static(&reveal(0)).unwrap(), Usage::default());
    assert_eq!(native_static(&commit(17, SIG)).unwrap(), seats(18).unwrap());
    assert_eq!(native_static(&reveal(17)).unwrap(), seats(17).unwrap());
    for width in [0, SIG - 1, SIG + 1] {
        assert!(native_static(&commit(0, width)).is_err());
    }
    assert!(native_static(&commit(18, SIG)).is_err());
    let mut tx = reveal(18);
    assert_eq!(native_static(&tx).unwrap(), seats(18).unwrap());
    tx.payload.push(0);
    assert!(native_static(&tx).is_err());
    tx.payload.truncate(tx.payload.len() - 2);
    assert!(native_static(&tx).is_err());
}

mod reporting;
