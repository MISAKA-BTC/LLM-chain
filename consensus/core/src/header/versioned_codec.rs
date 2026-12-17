//! Explicit versioned Header codecs. The v0/v1/v2 field sequence is frozen.
//! In particular, a Header nested in a bincode row must not consume its sibling.
use super::{CompressedParents, GC2_HEADER_VERSION, Gc2HeaderExtension, Header};
use crate::{BlockHash, BlueWorkType, Hash64, PruningPoint};
use serde::{
    Deserialize, Serialize,
    de::{self, SeqAccess, Visitor},
    ser::SerializeStruct,
};
use std::fmt;

impl Serialize for Header {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.check_gc2_extension_shape().map_err(serde::ser::Error::custom)?;
        let mut state = serializer.serialize_struct("Header", if self.version == GC2_HEADER_VERSION { 20 } else { 19 })?;
        state.serialize_field("hash", &self.hash)?;
        state.serialize_field("version", &self.version)?;
        state.serialize_field("parentsByLevel", &self.parents_by_level)?;
        state.serialize_field("hashMerkleRoot", &self.hash_merkle_root)?;
        state.serialize_field("acceptedIdMerkleRoot", &self.accepted_id_merkle_root)?;
        state.serialize_field("utxoCommitment", &self.utxo_commitment)?;
        state.serialize_field("timestamp", &self.timestamp)?;
        state.serialize_field("bits", &self.bits)?;
        state.serialize_field("nonce", &self.nonce)?;
        state.serialize_field("powAlgoId", &self.pow_algo_id)?;
        state.serialize_field("daaScore", &self.daa_score)?;
        state.serialize_field("blueWork", &self.blue_work)?;
        state.serialize_field("blueScore", &self.blue_score)?;
        state.serialize_field("pruningPoint", &self.pruning_point)?;
        state.serialize_field("evmPayloadHash", &self.evm_payload_hash)?;
        state.serialize_field("evmCommitmentRoot", &self.evm_commitment_root)?;
        state.serialize_field("overlayCommitmentRoot", &self.overlay_commitment_root)?;
        state.serialize_field("palwStateRoot", &self.palw_state_root)?;
        state.serialize_field("palwCommitment", &self.palw_commitment)?;
        if self.version == GC2_HEADER_VERSION {
            state.serialize_field("gc2Extension", &self.gc2_extension)?;
        }
        state.end()
    }
}

// Human-readable maps have explicit keys. Default only the historically absent
// extension; v3 shape validation below still makes it mandatory and nonzero.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HumanHeader {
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
    #[serde(default)]
    gc2_extension: Gc2HeaderExtension,
}

impl From<HumanHeader> for Header {
    fn from(wire: HumanHeader) -> Self {
        Self {
            hash: wire.hash,
            version: wire.version,
            parents_by_level: wire.parents_by_level,
            hash_merkle_root: wire.hash_merkle_root,
            accepted_id_merkle_root: wire.accepted_id_merkle_root,
            utxo_commitment: wire.utxo_commitment,
            timestamp: wire.timestamp,
            bits: wire.bits,
            nonce: wire.nonce,
            pow_algo_id: wire.pow_algo_id,
            daa_score: wire.daa_score,
            blue_work: wire.blue_work,
            blue_score: wire.blue_score,
            pruning_point: wire.pruning_point,
            evm_payload_hash: wire.evm_payload_hash,
            evm_commitment_root: wire.evm_commitment_root,
            overlay_commitment_root: wire.overlay_commitment_root,
            palw_state_root: wire.palw_state_root,
            palw_commitment: wire.palw_commitment,
            gc2_extension: wire.gc2_extension,
        }
    }
}

struct HeaderSequence;
impl<'de> Visitor<'de> for HeaderSequence {
    type Value = Header;
    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a versioned block header")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let hash: BlockHash = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(0, &self))?;
        let version: u16 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(1, &self))?;
        Gc2HeaderExtension::encoded_len_for_version(version).map_err(de::Error::custom)?;
        let parents_by_level: CompressedParents = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(2, &self))?;
        let hash_merkle_root: crate::MerkleRoot = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(3, &self))?;
        let accepted_id_merkle_root: crate::AcceptedIdMerkleRoot =
            seq.next_element()?.ok_or_else(|| de::Error::invalid_length(4, &self))?;
        let utxo_commitment: Hash64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(5, &self))?;
        let timestamp: u64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(6, &self))?;
        let bits: u32 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(7, &self))?;
        let nonce: u64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(8, &self))?;
        let pow_algo_id: u8 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(9, &self))?;
        let daa_score: u64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(10, &self))?;
        let blue_work: BlueWorkType = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(11, &self))?;
        let blue_score: u64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(12, &self))?;
        let pruning_point: PruningPoint = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(13, &self))?;
        let evm_payload_hash: Hash64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(14, &self))?;
        let evm_commitment_root: Hash64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(15, &self))?;
        let overlay_commitment_root: Hash64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(16, &self))?;
        let palw_state_root: Hash64 = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(17, &self))?;
        let palw_commitment: Vec<u8> = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(18, &self))?;
        // No EOF fallback and no read of the next element for a legacy header.
        // Its next bytes may be block_level or the following Header in a vector.
        let gc2_extension = if version == GC2_HEADER_VERSION {
            seq.next_element()?.ok_or_else(|| de::Error::invalid_length(19, &self))?
        } else {
            Gc2HeaderExtension::default()
        };
        let header = Header {
            hash,
            version,
            parents_by_level,
            hash_merkle_root,
            accepted_id_merkle_root,
            utxo_commitment,
            timestamp,
            bits,
            nonce,
            pow_algo_id,
            daa_score,
            blue_work,
            blue_score,
            pruning_point,
            evm_payload_hash,
            evm_commitment_root,
            overlay_commitment_root,
            palw_state_root,
            palw_commitment,
            gc2_extension,
        };
        header.check_gc2_extension_shape().map_err(de::Error::custom)?;
        Ok(header)
    }
}

impl<'de> Deserialize<'de> for Header {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            let header: Header = HumanHeader::deserialize(deserializer)?.into();
            header.check_gc2_extension_shape().map_err(de::Error::custom)?;
            Ok(header)
        } else {
            // Bincode structs have no field-count prefix. The visitor consumes
            // exactly 19 legacy fields or 20 v3 fields according to version.
            deserializer.deserialize_struct(
                "Header",
                &[
                    "hash",
                    "version",
                    "parentsByLevel",
                    "hashMerkleRoot",
                    "acceptedIdMerkleRoot",
                    "utxoCommitment",
                    "timestamp",
                    "bits",
                    "nonce",
                    "powAlgoId",
                    "daaScore",
                    "blueWork",
                    "blueScore",
                    "pruningPoint",
                    "evmPayloadHash",
                    "evmCommitmentRoot",
                    "overlayCommitmentRoot",
                    "palwStateRoot",
                    "palwCommitment",
                    "gc2Extension",
                ],
                HeaderSequence,
            )
        }
    }
}
