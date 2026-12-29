//! The gateway and its submitting rail use the same bounded, literal
//! original and answer. An absent price never becomes a zero-cost claim.
use kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3;
use kaspa_hashes::Hash64;
use kaspa_rpc_core::GetPalwFreePromptPriceResponse;

pub(crate) async fn read(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    commitment: &PalwFreePromptCommitmentV3,
    prompt_token_ids: &[u32],
    answer_token_ids: &[u32],
) -> Result<GetPalwFreePromptPriceResponse, String> {
    if answer_token_ids.len() != commitment.decode_tokens_executed as usize
        || answer_token_ids.len() > 1 << 21
        || prompt_token_ids.len() > 1 << 21
    {
        return Err("inconsistent answer-aware Job dimensions".into());
    }
    use kaspa_rpc_core::api::rpc::RpcApi;
    let bond = commitment.job.executor_bond;
    // Bound the new quote workspace before cloning/serializing the literal input and answer.
    let _lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_requests_v1(
        (kaspa_consensus_core::palw_freeprompt_v3::PALW_FP_COMMITMENT_TX_MAX_BYTES * 3 + answer_token_ids.len().saturating_mul(4))
            as u64,
    )
    .map_err(|why| format!("native quote capacity: {why:?}"))?;
    let carried = kaspa_consensus_core::palw_freeprompt_v3::palw_fp_carried_prompt_ids_v1(&commitment.job, prompt_token_ids);
    let accounting_payload = borsh::to_vec(&kaspa_consensus_core::palw_freeprompt_v3::PalwFpCommitmentTxPayloadV3 {
        version: kaspa_consensus_core::palw_freeprompt_v3::PALW_FP_V3_VERSION,
        commitment: commitment.clone(),
        prompt_token_ids: carried.clone(),
        signature: vec![],
    })
    .map_err(|why| why.to_string())?;
    let answer = client
        .get_palw_free_prompt_price(kaspa_rpc_core::GetPalwFreePromptPriceRequest {
            accounting_payload,
            answer_token_ids: answer_token_ids.to_vec(),
            class_id: commitment.job.class_id.to_string(),
            prompt_token_ids: carried,
            prompt_tokens: commitment.job.prompt_tokens,
            decode_tokens_executed: commitment.decode_tokens_executed,
            work_leaves: commitment.work_leaves,
            bond: format!("{}:{}", bond.transaction_id, bond.index),
        })
        .await;
    let quote = answer.map_err(|why| why.to_string())?;
    verify(&quote, commitment.job.network_domain)?;
    Ok(quote)
}

fn amount(text: &str) -> Result<u128, String> {
    let n = text.parse::<u128>().map_err(|e| e.to_string())?;
    if n.to_string() != text {
        return Err("noncanonical native amount".into());
    }
    Ok(n)
}

pub(crate) fn verify(quote: &GetPalwFreePromptPriceResponse, network: Hash64) -> Result<(), String> {
    if !quote.available
        || quote.accounting_quote_version != 1
        || quote.network_domain != network.to_string()
        || quote.chain_point.parse::<Hash64>().ok().is_none_or(|h| h == Hash64::default() || h.to_string() != quote.chain_point)
    {
        return Err("missing native answer-aware quote or inconsistent chain point".into());
    }
    if quote.priced {
        let reserved = amount(&quote.reserved_sompi)?;
        let room = amount(&quote.bond_room_sompi)?;
        if !quote.refusal.is_empty() || reserved == 0 || reserved > room {
            return Err("the original Job has no live bond room for its entire reservation".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_answer_cannot_spend_malformed_or_insufficient_native_room() {
        let network = Hash64::from_u64_word(1);
        let mut q = GetPalwFreePromptPriceResponse {
            available: true,
            priced: true,
            accounting_quote_version: 1,
            network_domain: network.to_string(),
            chain_point: Hash64::from_u64_word(2).to_string(),
            reserved_sompi: "17".into(),
            bond_room_sompi: "17".into(),
            ..Default::default()
        };
        verify(&q, network).unwrap();
        for text in ["0", "18", "017", "invalid", ""] {
            q.reserved_sompi = text.into();
            assert!(verify(&q, network).is_err());
        }
        q.reserved_sompi = "17".into();
        q.bond_room_sompi.clear();
        assert!(verify(&q, network).is_err());
        q.priced = false;
        q.refusal = "policy".into();
        verify(&q, network).unwrap();
    }
}
