//! Delayed execution: a transaction in a block's own payload cannot be
//! accepted by that block. Scope the location hints to the accepting
//! mergeset and match the original bytes under the source header.
use super::*;
use kaspa_consensus_core::{
    constants::EVM_HEADER_VERSION,
    evm::{EvmExecutionPayload, MAX_TX_LOCATION_INCLUSIONS, payload_hash_of_bytes},
};

fn candidates(
    locations: &[String],
    accepting: Hash64,
    parent: Hash64,
    blues: &[Hash64],
    reds: &[Hash64],
) -> Result<Vec<Hash64>, CliError> {
    let wrong = || error("invalid EVM payload locations");
    if locations.len() > MAX_TX_LOCATION_INCLUSIONS {
        return Err(wrong());
    }
    let mut seen = Vec::new();
    for location in locations {
        let id = location.parse::<Hash64>().map_err(error)?;
        if id == Hash64::default() || id.to_string() != *location || seen.contains(&id) {
            return Err(wrong());
        }
        seen.push(id);
    }
    seen.retain(|id| *id != accepting && (*id == parent || blues.contains(id) || reds.contains(id)));
    if seen.is_empty() {
        return Err(error("no retained EVM payload location in the accepting mergeset; keep the original receipt"));
    }
    Ok(seen)
}

fn locate(commitment: Hash64, bytes: &[u8], original: &[u8]) -> Result<usize, CliError> {
    if bytes.is_empty()
        || bytes.len() > MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK
        || original.is_empty()
        || payload_hash_of_bytes(bytes) != commitment
    {
        return Err(error("EVM payload missing or different from its header"));
    }
    let payload: EvmExecutionPayload = borsh::from_slice(bytes).map_err(error)?;
    if payload.payload_bytes() != bytes {
        return Err(error("noncanonical EVM source payload"));
    }
    payload
        .transactions
        .iter()
        .position(|tx| tx.as_slice() == original)
        .ok_or_else(|| error("EVM source lacks the original signed transaction"))
}

pub(super) async fn verify(
    review: &account::Review<'_>,
    accepting: Hash64,
    locations: &[String],
    original: &[u8],
) -> Result<Value, CliError> {
    let node = review.node;
    let block = checked_block(node, accepting).await?;
    let details = block.verbose_data.ok_or_else(|| error("missing EVM acceptance membership"))?;
    if !details.is_chain_block
        || block.header.version < EVM_HEADER_VERSION
        || block.header.evm_commitment_root == Hash64::default()
    {
        return Err(error("EVM receipt is not selected or lacks an execution commitment"));
    }
    let parent = details.selected_parent_hash;
    let sources = if block.header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
        use kaspa_consensus_core::{header::Header, palw_gc2::header::PinnedGc2Header};
        let header = Header::try_from(&block.header).map_err(error)?;
        let profile =
            node.params.isolated_gc2_profile_at(header.daa_score).ok_or_else(|| error("inactive GC2 receipt profile"))?;
        let pinned = PinnedGc2Header::read(profile, &header, accepting).map_err(|_| error("invalid GC2 receipt header"))?;
        if parent != pinned.declared_security_parent() {
            return Err(error("EVM receipt parent differs from the selected header"));
        }
        // The parent is already committed by the header. For any other
        // source reopen the same ordered groups as the native EVM lane.
        let groups = if locations.iter().any(|id| id == &parent.to_string()) {
            vec![]
        } else {
            kaspa_rpc_core::market_action::sources::read_verified_sources(
                &node.client,
                &review.window.sample,
                &node.params,
                &header,
            )
            .await
            .map_err(error)?
        };
        candidates(locations, accepting, parent, &groups, &[])?
    } else {
        candidates(locations, accepting, parent, &details.merge_set_blues_hashes, &details.merge_set_reds_hashes)?
    };
    for source in sources {
        let block = checked_block(node, source).await?;
        if block.header.version < EVM_HEADER_VERSION {
            return Err(error("ineligible EVM payload version"));
        }
        // A different retained source may still supply a duplicate copy.
        if block.evm_payload.is_empty() && block.verbose_data.is_some_and(|v| v.is_header_only) {
            continue;
        }
        let index = locate(block.header.evm_payload_hash, &block.evm_payload, original)?;
        // A duplicate in the mergeset does not identify execution rank.
        // The execution index still comes solely from the canonical receipt.
        return Ok(json!({"block":source,"payloadHash":block.header.evm_payload_hash,"matchingIndex":index}));
    }
    Err(error("EVM payload history unavailable; retain the original receipt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falcon_execution_requires_committed_bytes_from_a_distinct_payload_block() {
        let h = Hash64::from_u64_word;
        let sources = vec![h(3).to_string(), h(1).to_string(), h(2).to_string()];
        assert_eq!(candidates(&sources, h(1), h(2), &[], &[]).unwrap(), vec![h(2)]);
        assert_eq!(candidates(&sources, h(1), h(4), &[], &[h(3)]).unwrap(), vec![h(3)]);
        assert!(candidates(&sources[1..2], h(1), h(2), &[h(1)], &[]).is_err());
        assert!(candidates(&[], h(1), h(2), &[], &[]).is_err());
        assert!(candidates(&[h(2).to_string(), h(2).to_string()], h(1), h(2), &[], &[]).is_err());
        let payload = EvmExecutionPayload { transactions: vec![vec![3], vec![4, 5]], ..Default::default() };
        let bytes = payload.payload_bytes();
        let commitment = payload.payload_hash();
        assert_eq!(locate(commitment, &bytes, &[4, 5]).unwrap(), 1);
        assert!(locate(commitment, &bytes, &[4, 6]).is_err());
        assert!(locate(h(7), &bytes, &[4, 5]).is_err());
        assert!(locate(commitment, &[], &[4, 5]).is_err());
    }
}
