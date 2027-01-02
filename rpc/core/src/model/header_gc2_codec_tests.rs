use super::*;
use borsh::BorshSerialize;
use kaspa_consensus_core::header::Header;
use workflow_serializer::prelude::{Deserializer as WireDeserializer, Serializer as WireSerializer};

fn native(version: u16) -> Header {
    let id = Hash64::from_u64_word;
    let mut header = Header::from_precomputed_hash(id(1), vec![id(2)]);
    header.version = version;
    header.hash_merkle_root = id(3);
    header.accepted_id_merkle_root = id(4);
    header.utxo_commitment = id(5);
    header.timestamp = 123_456;
    header.bits = 0x1f00_ffff;
    header.nonce = 31;
    header.pow_algo_id = 1;
    header.daa_score = 29;
    header.blue_work = 27u64.into();
    header.blue_score = 25;
    header.pruning_point = id(6);
    header.evm_payload_hash = id(7);
    header.evm_commitment_root = id(8);
    header.overlay_commitment_root = id(9);
    header.palw_state_root = id(10);
    header.palw_commitment = vec![11, 12, 13];
    if version == GC2_HEADER_VERSION {
        header.gc2_extension = Gc2HeaderExtension { contract_id: id(101), security_parent: id(102), ordered_acceptance_root: id(103) };
    }
    header.try_finalize().unwrap();
    header
}

// Frozen pre-GC2 field sequence, independently derived with Borsh. Its tail
// differs between the old derived Borsh struct and workflow wire 6.
#[derive(BorshSerialize)]
struct LegacyCommon {
    version: u16,
    parents_by_level: Vec<Vec<BlockHash>>,
    hash_merkle_root: Hash64,
    accepted_id_merkle_root: Hash64,
    utxo_commitment: Hash64,
    timestamp: u64,
    bits: u32,
    nonce: u64,
    pow_algo_id: u8,
    daa_score: u64,
    blue_work: BlueWorkType,
    blue_score: u64,
    pruning_point: BlockHash,
    evm_payload_hash: Hash64,
    evm_commitment_root: Hash64,
    overlay_commitment_root: Hash64,
}

fn legacy_body(header: &RpcRawHeader, workflow_order: bool) -> Vec<u8> {
    let common = LegacyCommon {
        version: header.version,
        parents_by_level: header.parents_by_level.clone(),
        hash_merkle_root: header.hash_merkle_root,
        accepted_id_merkle_root: header.accepted_id_merkle_root,
        utxo_commitment: header.utxo_commitment,
        timestamp: header.timestamp,
        bits: header.bits,
        nonce: header.nonce,
        pow_algo_id: header.pow_algo_id,
        daa_score: header.daa_score,
        blue_work: header.blue_work,
        blue_score: header.blue_score,
        pruning_point: header.pruning_point,
        evm_payload_hash: header.evm_payload_hash,
        evm_commitment_root: header.evm_commitment_root,
        overlay_commitment_root: header.overlay_commitment_root,
    };
    let mut bytes = borsh::to_vec(&common).unwrap();
    if workflow_order {
        BorshSerialize::serialize(&header.palw_commitment, &mut bytes).unwrap();
        BorshSerialize::serialize(&header.palw_state_root, &mut bytes).unwrap();
    } else {
        BorshSerialize::serialize(&header.palw_state_root, &mut bytes).unwrap();
        BorshSerialize::serialize(&header.palw_commitment, &mut bytes).unwrap();
    }
    bytes
}

fn wire<T: WireSerializer>(value: &T) -> Vec<u8> {
    let mut bytes = Vec::new();
    WireSerializer::serialize(value, &mut bytes).unwrap();
    bytes
}

#[test]
fn legacy_rpc_borsh_and_workflow_six_keep_exact_pre_gc2_bytes() {
    for version in 0..=2 {
        let header = native(version);
        let rpc = RpcHeader::from(&header);
        let raw = RpcRawHeader::from(&header);
        let expected_raw = legacy_body(&raw, false);
        let mut expected = borsh::to_vec(&header.hash).unwrap();
        expected.extend(&expected_raw);
        assert_eq!(borsh::to_vec(&raw).unwrap(), expected_raw);
        assert_eq!(borsh::to_vec(&rpc).unwrap(), expected);
        let mut expected_raw = 6u16.to_le_bytes().to_vec();
        expected_raw.extend(legacy_body(&raw, true));
        let mut expected = 6u16.to_le_bytes().to_vec();
        expected.extend(header.hash.as_bytes());
        expected.extend(legacy_body(&raw, true));
        assert_eq!(wire(&raw), expected_raw);
        assert_eq!(wire(&rpc), expected);
        let round: RpcHeader = WireDeserializer::deserialize(&mut expected.as_slice()).unwrap();
        assert_eq!(Header::try_from(round).unwrap().hash, header.hash);
        assert!(serde_json::to_value(&rpc).unwrap().get("gc2Extension").is_none());
    }
}

#[test]
fn gc2_rpc_roundtrips_fixed_suffix_in_borsh_workflow_and_json() {
    let header = native(GC2_HEADER_VERSION);
    let rpc = RpcHeader::from(&header);
    let raw = RpcRawHeader::from(&header);
    let suffix = header.gc2_extension.to_bytes();
    let mut expected_raw = legacy_body(&raw, false);
    expected_raw.extend(suffix);
    assert_eq!(borsh::to_vec(&raw).unwrap(), expected_raw);
    let raw_round: RpcRawHeader = borsh::from_slice(&expected_raw).unwrap();
    assert_eq!(Header::try_from(raw_round).unwrap().hash, header.hash);
    let rpc_bytes = borsh::to_vec(&rpc).unwrap();
    let round: RpcHeader = borsh::from_slice(&rpc_bytes).unwrap();
    assert_eq!(Header::try_from(round).unwrap().hash, header.hash);
    for bytes in [wire(&rpc), wire(&raw)] {
        assert_eq!(&bytes[..2], &7u16.to_le_bytes());
        assert_eq!(&bytes[bytes.len() - 192..], &suffix);
    }
    let wire_bytes = wire(&rpc);
    let mut input = wire_bytes.as_slice();
    let round: RpcHeader = WireDeserializer::deserialize(&mut input).unwrap();
    assert!(input.is_empty());
    assert_eq!(Header::try_from(round).unwrap().hash, header.hash);
    let json = serde_json::to_value(&rpc).unwrap();
    assert_eq!(json["gc2Extension"]["securityParent"], header.gc2_extension.security_parent.to_string());
    let round: RpcHeader = serde_json::from_value(json).unwrap();
    assert_eq!(Header::try_from(round).unwrap().hash, header.hash);
}

#[test]
fn gc2_wire_refuses_missing_partial_zero_extended_and_wrong_version_suffixes() {
    let header = native(GC2_HEADER_VERSION);
    let raw = RpcRawHeader::from(&header);
    let bytes = borsh::to_vec(&raw).unwrap();
    for remove in [1, 64, 192] {
        assert!(borsh::from_slice::<RpcRawHeader>(&bytes[..bytes.len() - remove]).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(borsh::from_slice::<RpcRawHeader>(&extra).is_err());
    for offset in [0, 64, 128] {
        let mut zeroed = bytes.clone();
        let at = zeroed.len() - 192 + offset;
        zeroed[at..at + 64].fill(0);
        assert!(borsh::from_slice::<RpcRawHeader>(&zeroed).is_err());
    }
    let rpc = RpcHeader::from(&header);
    for version in [0u16, 6, 8, u16::MAX] {
        let mut malformed = wire(&rpc);
        malformed[..2].copy_from_slice(&version.to_le_bytes());
        assert!(<RpcHeader as WireDeserializer>::deserialize(&mut malformed.as_slice()).is_err());
    }
    let mut legacy_with_new_wire = wire(&RpcHeader::from(&native(2)));
    legacy_with_new_wire[..2].copy_from_slice(&7u16.to_le_bytes());
    assert!(<RpcHeader as WireDeserializer>::deserialize(&mut legacy_with_new_wire.as_slice()).is_err());
}

#[test]
fn gc2_json_rejects_missing_unknown_and_legacy_smuggled_extension() {
    let mut json = serde_json::to_value(RpcRawHeader::from(&native(GC2_HEADER_VERSION))).unwrap();
    json.as_object_mut().unwrap().remove("gc2Extension");
    assert!(serde_json::from_value::<RpcRawHeader>(json).is_err());
    let mut json = serde_json::to_value(RpcRawHeader::from(&native(GC2_HEADER_VERSION))).unwrap();
    json["version"] = 4.into();
    assert!(serde_json::from_value::<RpcRawHeader>(json).is_err());
    let mut json = serde_json::to_value(RpcRawHeader::from(&native(GC2_HEADER_VERSION))).unwrap();
    json["version"] = 2.into();
    assert!(serde_json::from_value::<RpcRawHeader>(json).is_err());
    let mut raw = RpcRawHeader::from(&native(2));
    raw.version = 4;
    assert!(serde_json::to_vec(&raw).is_err());
    assert!(borsh::to_vec(&raw).is_err());
    assert!(WireSerializer::serialize(&raw, &mut Vec::new()).is_err());
}

#[derive(BorshSerialize)]
struct LegacyOptional {
    hash: Option<BlockHash>,
    version: Option<u16>,
    parents_by_level: Option<RpcCompressedParents>,
    hash_merkle_root: Option<Hash64>,
    accepted_id_merkle_root: Option<Hash64>,
    utxo_commitment: Option<Hash64>,
    timestamp: Option<u64>,
    bits: Option<u32>,
    nonce: Option<u64>,
    daa_score: Option<u64>,
    blue_work: Option<BlueWorkType>,
    blue_score: Option<u64>,
    pruning_point: Option<BlockHash>,
}

fn legacy_optional(header: &RpcOptionalHeader) -> Vec<u8> {
    borsh::to_vec(&LegacyOptional {
        hash: header.hash,
        version: header.version,
        parents_by_level: header.parents_by_level.clone(),
        hash_merkle_root: header.hash_merkle_root,
        accepted_id_merkle_root: header.accepted_id_merkle_root,
        utxo_commitment: header.utxo_commitment,
        timestamp: header.timestamp,
        bits: header.bits,
        nonce: header.nonce,
        daa_score: header.daa_score,
        blue_work: header.blue_work,
        blue_score: header.blue_score,
        pruning_point: header.pruning_point,
    })
    .unwrap()
}

#[test]
fn optional_legacy_bytes_stay_fixed_and_gc2_view_cannot_become_a_complete_header() {
    for version in 0..=2 {
        let optional = RpcOptionalHeader::from(&native(version));
        let legacy = legacy_optional(&optional);
        assert_eq!(borsh::to_vec(&optional).unwrap(), legacy);
        assert_eq!(wire(&optional), [1u16.to_le_bytes().as_slice(), legacy.as_slice()].concat());
    }
    let header = native(GC2_HEADER_VERSION);
    let optional = RpcOptionalHeader::from(&header);
    let bytes = wire(&optional);
    assert_eq!(&bytes[..2], &7u16.to_le_bytes());
    let round: RpcOptionalHeader = WireDeserializer::deserialize(&mut bytes.as_slice()).unwrap();
    assert_eq!(round.gc2_extension, Some(header.gc2_extension));
    assert!(Header::try_from(round).is_err());
    let mut json = serde_json::to_value(&optional).unwrap();
    json.as_object_mut().unwrap().remove("gc2Extension");
    assert!(serde_json::from_value::<RpcOptionalHeader>(json).is_err());
    let mut malformed = bytes;
    malformed[..2].copy_from_slice(&1u16.to_le_bytes());
    assert!(<RpcOptionalHeader as WireDeserializer>::deserialize(&mut malformed.as_slice()).is_err());
}
