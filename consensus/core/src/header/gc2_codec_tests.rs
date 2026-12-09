use super::{CompressedParents, GC2_HEADER_VERSION, Gc2HeaderExtension, Header};
use crate::hashing::header::{hash, hash_with_parent_run_cache, pre_pow_hash_64, pre_pow_hash_with_parent_run_cache};
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
use crate::{BlockHash, BlueWorkType, Hash64, PruningPoint};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};

// This is the frozen pre-GC2 derived layout, independent of Header's new codec.
// It also catches a change in serde's nested Header boundary.
#[derive(Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyHeader {
    hash: BlockHash,
    version: u16,
    parents_by_level: CompressedParents,
    hash_merkle_root: crate::MerkleRoot,
    accepted_id_merkle_root: crate::AcceptedIdMerkleRoot,
    utxo_commitment: Hash64,
    timestamp: u64,
    bits: u32,
    nonce: u64,
    pow_algo_id: u8,
    daa_score: u64,
    blue_work: BlueWorkType,
    blue_score: u64,
    pruning_point: PruningPoint,
    evm_payload_hash: Hash64,
    evm_commitment_root: Hash64,
    overlay_commitment_root: Hash64,
    palw_state_root: Hash64,
    palw_commitment: Vec<u8>,
}

impl From<&Header> for LegacyHeader {
    fn from(h: &Header) -> Self {
        Self {
            hash: h.hash,
            version: h.version,
            parents_by_level: h.parents_by_level.clone(),
            hash_merkle_root: h.hash_merkle_root,
            accepted_id_merkle_root: h.accepted_id_merkle_root,
            utxo_commitment: h.utxo_commitment,
            timestamp: h.timestamp,
            bits: h.bits,
            nonce: h.nonce,
            pow_algo_id: h.pow_algo_id,
            daa_score: h.daa_score,
            blue_work: h.blue_work,
            blue_score: h.blue_score,
            pruning_point: h.pruning_point,
            evm_payload_hash: h.evm_payload_hash,
            evm_commitment_root: h.evm_commitment_root,
            overlay_commitment_root: h.overlay_commitment_root,
            palw_state_root: h.palw_state_root,
            palw_commitment: h.palw_commitment.clone(),
        }
    }
}

fn h(byte: u8) -> Hash64 {
    Hash64::from_bytes([byte; 64])
}
fn extension() -> Gc2HeaderExtension {
    Gc2HeaderExtension { contract_id: h(0x11), security_parent: h(0x22), ordered_acceptance_root: h(0x33) }
}
fn fixture(version: u16) -> Header {
    let mut header = Header::new_finalized(
        version,
        vec![vec![h(0x22), h(2)], vec![h(0x22), h(2)], vec![h(4)]].try_into().unwrap(),
        h(5),
        h(6),
        h(7),
        234,
        23,
        567,
        crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
        12,
        45u64.into(),
        67,
        h(8),
    );
    header.overlay_commitment_root = h(9);
    header.palw_state_root = h(10);
    if version >= 2 {
        header.evm_payload_hash = h(11);
        header.evm_commitment_root = h(12);
    }
    if version == GC2_HEADER_VERSION {
        header.gc2_extension = extension();
    }
    header.try_finalize().unwrap();
    header
}

#[test]
fn gc2_extension_fixed_192_byte_vector() {
    let mut expected = Vec::new();
    expected.extend_from_slice(&[0x11; 64]);
    expected.extend_from_slice(&[0x22; 64]);
    expected.extend_from_slice(&[0x33; 64]);
    let ext = extension();
    assert_eq!(ext.to_bytes().as_slice(), expected);
    assert_eq!(borsh::to_vec(&ext).unwrap(), expected);
    assert_eq!(bincode::serialize(&ext).unwrap(), expected);
    assert_eq!(Gc2HeaderExtension::from_bytes(&expected).unwrap(), ext);
    assert_eq!(bincode::deserialize::<Gc2HeaderExtension>(&expected).unwrap(), ext);
    assert!(Gc2HeaderExtension::from_bytes(&expected[..191]).is_err());
    expected.push(0);
    assert!(Gc2HeaderExtension::from_bytes(&expected).is_err());
}

#[test]
fn gc2_legacy_header_bytes_and_json_are_unchanged() {
    for version in [0, 1, 2] {
        let header = fixture(version);
        let legacy = LegacyHeader::from(&header);
        let borsh = borsh::to_vec(&header).unwrap();
        assert_eq!(borsh, borsh::to_vec(&legacy).unwrap());
        assert_eq!(borsh::from_slice::<Header>(&borsh).unwrap(), header);
        let bincode = bincode::serialize(&header).unwrap();
        assert_eq!(bincode, bincode::serialize(&legacy).unwrap());
        assert_eq!(bincode::deserialize::<Header>(&bincode).unwrap(), header);
        let json = serde_json::to_value(&header).unwrap();
        assert_eq!(json, serde_json::to_value(&legacy).unwrap());
        assert!(json.get("gc2Extension").is_none());
        assert_eq!(serde_json::from_value::<Header>(json).unwrap(), header);
    }
}

#[test]
fn gc2_nested_header_codecs_preserve_following_fields() {
    for version in [0, 1, 2, GC2_HEADER_VERSION] {
        let first = fixture(version);
        let second = fixture(1);
        let tuple = (first.clone(), 0xa5u8, second.clone(), 0x5au8);
        let bytes = bincode::serialize(&tuple).unwrap();
        let decoded: (Header, u8, Header, u8) = bincode::deserialize(&bytes).unwrap();
        assert_eq!(decoded, tuple);
        let bytes = borsh::to_vec(&tuple).unwrap();
        let decoded: (Header, u8, Header, u8) = borsh::from_slice(&bytes).unwrap();
        assert_eq!(decoded, tuple);
        let mut scan = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        Header::scan_native_wire_v1(&mut scan).unwrap();
        assert_eq!(scan.remaining() as usize, borsh::object_length(&second).unwrap() + 2);
        assert_eq!(scan.byte().unwrap(), 0xa5);
        Header::scan_native_wire_v1(&mut scan).unwrap();
        assert_eq!(scan.byte().unwrap(), 0x5a);
        assert_eq!(scan.remaining(), 0);
    }
}

#[test]
fn gc2_v3_suffix_is_exactly_192_bytes_in_both_codecs() {
    let header = fixture(GC2_HEADER_VERSION);
    let base = LegacyHeader::from(&header);
    let suffix = extension().to_bytes();
    for (new, old) in [
        (borsh::to_vec(&header).unwrap(), borsh::to_vec(&base).unwrap()),
        (bincode::serialize(&header).unwrap(), bincode::serialize(&base).unwrap()),
    ] {
        assert_eq!(new.len(), old.len() + 192);
        assert_eq!(&new[..old.len()], old.as_slice());
        assert_eq!(&new[old.len()..], suffix.as_slice());
    }
    let json = serde_json::to_value(&header).unwrap();
    assert_eq!(json["gc2Extension"]["contractId"], serde_json::to_value(h(0x11)).unwrap());
    assert_eq!(serde_json::from_value::<Header>(json).unwrap(), header);
}

#[test]
fn gc2_version_and_missing_extension_fail_closed() {
    let ext = extension();
    for version in [0, 1, 2] {
        assert!(ext.check_for_version(version).is_err());
        assert!(Gc2HeaderExtension::decode_for_version(version, &[0; 192]).is_err());
        assert_eq!(Gc2HeaderExtension::decode_for_version(version, &[]).unwrap(), Gc2HeaderExtension::default());
    }
    for version in [4, u16::MAX] {
        assert!(Gc2HeaderExtension::encoded_len_for_version(version).is_err());
    }
    let valid = fixture(GC2_HEADER_VERSION);
    let legacy_shape = LegacyHeader::from(&valid);
    assert!(borsh::from_slice::<Header>(&borsh::to_vec(&legacy_shape).unwrap()).is_err());
    assert!(bincode::deserialize::<Header>(&bincode::serialize(&legacy_shape).unwrap()).is_err());
    for index in 0..3 {
        let mut bad = valid.clone();
        match index {
            0 => bad.gc2_extension.contract_id = Hash64::default(),
            1 => bad.gc2_extension.security_parent = Hash64::default(),
            _ => bad.gc2_extension.ordered_acceptance_root = Hash64::default(),
        }
        assert!(bad.try_finalize().is_err());
        assert!(borsh::to_vec(&bad).is_err());
        assert!(bincode::serialize(&bad).is_err());
        let mut bytes = borsh::to_vec(&legacy_shape).unwrap();
        bytes.extend_from_slice(&bad.gc2_extension.to_bytes());
        assert!(borsh::from_slice::<Header>(&bytes).is_err());
        let mut scan = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        assert!(Header::scan_native_wire_v1(&mut scan).is_err());
    }
    let mut json = serde_json::to_value(&valid).unwrap();
    json.as_object_mut().unwrap().remove("gc2Extension");
    assert!(serde_json::from_value::<Header>(json).is_err());
    let mut json = serde_json::to_value(ext).unwrap();
    json.as_object_mut().unwrap().insert("unexpected".into(), true.into());
    assert!(serde_json::from_value::<Gc2HeaderExtension>(json).is_err());
}

#[test]
fn gc2_all_commitments_bind_identity_and_pre_pow_including_cached_parents() {
    let header = fixture(GC2_HEADER_VERSION);
    for index in 0..3 {
        let mut changed = header.clone();
        match index {
            0 => changed.gc2_extension.contract_id = h(90),
            1 => changed.gc2_extension.security_parent = h(91),
            _ => changed.gc2_extension.ordered_acceptance_root = h(92),
        }
        assert_ne!(hash(&header), hash(&changed));
        assert_ne!(pre_pow_hash_64(&header), pre_pow_hash_64(&changed));
    }
    assert_eq!(hash(&header), hash_with_parent_run_cache(&header));
    assert_eq!(pre_pow_hash_64(&header), pre_pow_hash_with_parent_run_cache(&header));
    let mut changed_nonce = header.clone();
    changed_nonce.nonce += 1;
    changed_nonce.timestamp += 1;
    assert_ne!(hash(&header), hash(&changed_nonce));
    assert_eq!(pre_pow_hash_64(&header), pre_pow_hash_64(&changed_nonce));
    let mut incomplete = header.clone();
    incomplete.gc2_extension = Gc2HeaderExtension::default();
    // Even unfinished v3s have a deterministic v3 preimage. They cannot be admitted.
    assert!(incomplete.check_gc2_extension_shape().is_err());
    assert_ne!(hash(&header), hash(&incomplete));
}
