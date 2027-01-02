//! Version-aware RPC codecs. The pre-GC2 Borsh field order is unchanged;
//! workflow wire 6 remains the canonical full-header encoding for v0/v1/v2.
use super::{RpcHeader, RpcRawHeader};
use crate::{RpcCompressedParents, RpcOptionalHeader};
use kaspa_consensus_core::{
    BlockHash, BlueWorkType,
    header::{GC2_HEADER_VERSION, Gc2HeaderExtension},
};
use kaspa_hashes::Hash64;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

pub(super) fn check_workflow_version(wire: u16, header: u16) -> io::Result<()> {
    Gc2HeaderExtension::encoded_len_for_version(header)?;
    if !(1..=7).contains(&wire) || ((wire == 7) != (header == GC2_HEADER_VERSION)) {
        return Err(invalid("RPC header wire version does not match its GC2 header version"));
    }
    Ok(())
}

pub(super) fn read_extension<R: Read>(version: u16, reader: &mut R) -> io::Result<Gc2HeaderExtension> {
    let length = Gc2HeaderExtension::encoded_len_for_version(version)?;
    let mut bytes = [0u8; 192];
    reader.read_exact(&mut bytes[..length])?;
    Gc2HeaderExtension::decode_for_version(version, &bytes[..length])
}

fn is_zero(extension: &Gc2HeaderExtension) -> bool {
    *extension == Gc2HeaderExtension::default()
}

macro_rules! full_header_codec {
    ($type:ident, $json:ident, { $( $(#[$attr:meta])* $field:ident : $ty:ty ),* $(,)? }) => {
        #[derive(Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct $json {
            $( $(#[$attr])* $field: $ty, )*
            #[serde(default, skip_serializing_if = "is_zero")]
            gc2_extension: Gc2HeaderExtension,
        }

        impl Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.gc2_extension.check_for_version(self.version).map_err(serde::ser::Error::custom)?;
                let wire = $json {
                    $( $field: self.$field.clone(), )*
                    gc2_extension: self.gc2_extension,
                };
                Serialize::serialize(&wire, serializer)
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let wire = <$json as Deserialize>::deserialize(deserializer)?;
                wire.gc2_extension.check_for_version(wire.version).map_err(serde::de::Error::custom)?;
                Ok(Self { $( $field: wire.$field, )* gc2_extension: wire.gc2_extension })
            }
        }

        impl borsh::BorshSerialize for $type {
            fn serialize<W: Write>(&self, writer: &mut W) -> io::Result<()> {
                self.gc2_extension.check_for_version(self.version)?;
                $( borsh::BorshSerialize::serialize(&self.$field, writer)?; )*
                writer.write_all(&self.gc2_extension.encode_for_version(self.version)?)
            }
        }

        impl borsh::BorshDeserialize for $type {
            fn deserialize_reader<R: Read>(reader: &mut R) -> io::Result<Self> {
                $( let $field = <$ty as borsh::BorshDeserialize>::deserialize_reader(reader)?; )*
                let mut header = Self { $( $field, )* gc2_extension: Gc2HeaderExtension::default() };
                header.gc2_extension = read_extension(header.version, reader)?;
                Ok(header)
            }
        }
    };
}

// These lists are the former derived Borsh field order, including PALW state
// before the commitment. Workflow serialization has its separate historical order.
full_header_codec!(RpcRawHeader, RawHeaderJson, {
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
    palw_state_root: Hash64,
    #[serde(default)]
    palw_commitment: Vec<u8>,
});

full_header_codec!(RpcHeader, HeaderJson, {
    hash: BlockHash,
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
    palw_state_root: Hash64,
    #[serde(default)]
    palw_commitment: Vec<u8>,
});

macro_rules! optional_header_codec {
    ({ $( $field:ident : $ty:ty ),* $(,)? }) => {
        #[derive(Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct OptionalHeaderJson {
            $( $field: $ty, )*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            gc2_extension: Option<Gc2HeaderExtension>,
        }

        impl Serialize for RpcOptionalHeader {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.check_gc2_extension_shape().map_err(serde::ser::Error::custom)?;
                let wire = OptionalHeaderJson {
                    $( $field: self.$field.clone(), )*
                    gc2_extension: self.gc2_extension,
                };
                Serialize::serialize(&wire, serializer)
            }
        }

        impl<'de> Deserialize<'de> for RpcOptionalHeader {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let wire = <OptionalHeaderJson as Deserialize>::deserialize(deserializer)?;
                let header = Self { $( $field: wire.$field, )* gc2_extension: wire.gc2_extension };
                header.check_gc2_extension_shape().map_err(serde::de::Error::custom)?;
                Ok(header)
            }
        }

        impl borsh::BorshSerialize for RpcOptionalHeader {
            fn serialize<W: Write>(&self, writer: &mut W) -> io::Result<()> {
                self.check_gc2_extension_shape()?;
                $( borsh::BorshSerialize::serialize(&self.$field, writer)?; )*
                if let Some(extension) = self.gc2_extension {
                    writer.write_all(&extension.to_bytes())?;
                }
                Ok(())
            }
        }

        impl borsh::BorshDeserialize for RpcOptionalHeader {
            fn deserialize_reader<R: Read>(reader: &mut R) -> io::Result<Self> {
                $( let $field = <$ty as borsh::BorshDeserialize>::deserialize_reader(reader)?; )*
                let mut header = Self { $( $field, )* gc2_extension: None };
                header.gc2_extension = match header.version {
                    Some(GC2_HEADER_VERSION) => Some(read_extension(GC2_HEADER_VERSION, reader)?),
                    _ => None,
                };
                header.check_gc2_extension_shape()?;
                Ok(header)
            }
        }
    };
}

optional_header_codec!({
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
});

#[cfg(test)]
#[path = "header_gc2_codec_tests.rs"]
mod tests;
