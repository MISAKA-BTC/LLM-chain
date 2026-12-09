use crate::protowire;
use crate::{from, try_from};
use kaspa_rpc_core::{FromRpcHex, RpcError, RpcHash, RpcResult, ToRpcHex};
use std::{convert::TryFrom, str::FromStr};
use kaspa_consensus_core::header::{Gc2HeaderExtension, GC2_HEADER_VERSION};

fn compressed_parents_to_protowire(parents: &kaspa_rpc_core::RpcCompressedParents) -> Vec<protowire::RpcBlockLevelRun> {
    parents
        .raw()
        .iter()
        .map(|(cumulative_level, hashes)| protowire::RpcBlockLevelRun {
            cumulative_level: *cumulative_level as u32,
            parent_hashes: hashes.iter().map(|h| h.to_string()).collect(),
        })
        .collect()
}

fn compressed_parents_from_protowire(runs: &[protowire::RpcBlockLevelRun]) -> RpcResult<kaspa_rpc_core::RpcCompressedParents> {
    let mut tuples = Vec::with_capacity(runs.len());
    for run in runs.iter() {
        let cumulative_level = u8::try_from(run.cumulative_level)?;
        let parents = run.parent_hashes.iter().map(|h| RpcHash::from_str(h).map_err(RpcError::from)).collect::<RpcResult<Vec<_>>>()?;
        tuples.push((cumulative_level, parents));
    }
    Ok(tuples.try_into()?)
}

// ----------------------------------------------------------------------------
// rpc_core to protowire
// ----------------------------------------------------------------------------

from!(item: &kaspa_rpc_core::RpcOptionalHeader, protowire::RpcOptionalHeader, {
    item.check_gc2_extension_shape().expect("validated outgoing optional header GC2 shape");
    Self {
        version: item.version.map(|x| x.into()),
        hash: item.hash.map(|x| x.to_string()),
        parents_by_level: item.parents_by_level.as_ref().map(compressed_parents_to_protowire).unwrap_or_default(),
        hash_merkle_root: item.hash_merkle_root.map(|x| x.to_string()),
        accepted_id_merkle_root: item.accepted_id_merkle_root.map(|x| x.to_string()),
        utxo_commitment: item.utxo_commitment.map(|x| x.to_string()),
        timestamp: item.timestamp.map(|x| x as i64),
        bits: item.bits,
        nonce: item.nonce,
        daa_score: item.daa_score,
        blue_work: item.blue_work.map(|x| x.to_rpc_hex()),
        blue_score: item.blue_score,
        pruning_point: item.pruning_point.map(|x| x.to_string()),
        gc2_extension: item.gc2_extension.map(|extension| extension.to_bytes().to_vec()),
    }
});

// ----------------------------------------------------------------------------
// protowire to rpc_core
// ----------------------------------------------------------------------------

try_from!(item: &protowire::RpcOptionalHeader, kaspa_rpc_core::RpcOptionalHeader, {
    let version = item.version.map(u16::try_from).transpose()?;
    let gc2_extension = match (version, item.gc2_extension.as_deref()) {
        (Some(GC2_HEADER_VERSION), Some(bytes)) => Some(Gc2HeaderExtension::from_bytes(bytes)
            .map_err(|why| RpcError::General(why.to_string()))?),
        (None | Some(0..=2), None) => None,
        _ => return Err(RpcError::General("optional header version and GC2 extension differ".into())),
    };
    let header = Self {
        version,
        hash: item.hash.as_ref().map(|x| RpcHash::from_str(x)).transpose()?,
        parents_by_level: Some(compressed_parents_from_protowire(&item.parents_by_level)?),
        // PR-9.5c/f: merkle roots widened to Hash64; utxo_commitment stays 32-byte.
        hash_merkle_root: item.hash_merkle_root.as_ref().map(|x| kaspa_consensus_core::Hash64::from_str(x)).transpose()?,
        accepted_id_merkle_root: item.accepted_id_merkle_root.as_ref().map(|x| kaspa_consensus_core::Hash64::from_str(x)).transpose()?,
        // kaspa-pq (ADR-0004 / design §12): utxo_commitment is 64-byte Hash64.
        utxo_commitment: item.utxo_commitment.as_ref().map(|x| kaspa_consensus_core::Hash64::from_str(x)).transpose()?,
        timestamp: item.timestamp.map(|x| x as u64),
        bits: item.bits,
        nonce: item.nonce,
        daa_score: item.daa_score,
        blue_work: item.blue_work.as_ref().map(|x| kaspa_rpc_core::RpcBlueWorkType::from_rpc_hex(x)).transpose()?,
        blue_score: item.blue_score,
        pruning_point: item.pruning_point.as_ref().map(|x| RpcHash::from_str(x)).transpose()?,
        gc2_extension,
    };
    header.check_gc2_extension_shape().map_err(|why| RpcError::General(why.to_string()))?;
    header
});
