//! The key holder's local node independently rechecks the current selected branch before signing.
mod candidate;
pub mod readiness;
pub use candidate::RecoveryCandidate;

use kaspa_consensus_core::Hash64;
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi};
use kaspa_wrpc_client::{
    KaspaRpcClient, WrpcEncoding,
    client::{ConnectOptions, ConnectStrategy},
};
use serde_json::Value;
use std::{error::Error, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

async fn view(rpc: &KaspaRpcClient, name: &str, key: String, daa: u64) -> Result<Value> {
    let response = rpc.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: name.into(), key }).await?;
    if !response.available || !response.found || response.now_daa != daa {
        return Err(format!("unavailable {name} review at selected DAA").into());
    }
    Ok(serde_json::from_str(&response.view_json)?)
}

async fn connect_local(port: u16) -> Result<KaspaRpcClient> {
    let endpoint = format!("ws://127.0.0.1:{port}");
    let rpc = KaspaRpcClient::new(WrpcEncoding::SerdeJson, Some(&endpoint), None, None, None)?;
    rpc.connect(Some(ConnectOptions {
        block_async_connect: true,
        connect_timeout: Some(Duration::from_secs(10)),
        strategy: ConnectStrategy::Fallback,
        ..Default::default()
    }))
    .await
    .map_err(|e| e.to_string())?;
    Ok(rpc)
}

async fn selected_review_header(
    rpc: &KaspaRpcClient,
    params: &kaspa_consensus_core::config::params::Params,
) -> Result<(kaspa_rpc_core::RpcHeader, kaspa_rpc_core::GetBlockDagInfoResponse)> {
    let dag = rpc.get_block_dag_info().await?;
    let status = rpc.get_palw_node_status().await?;
    if dag.network != params.net
        || status.genesis_hash != params.genesis.hash.to_string()
        || status.consensus_params_id != params.consensus_params_id().to_string()
        || status.consensus_schedule_id != params.consensus_schedule_id().to_string()
    {
        return Err("recovery review network or consensus profile differs".into());
    }
    if !rpc.get_server_info().await?.is_synced {
        return Err("recovery review requires a synchronized node".into());
    }
    let head = rpc.get_block(dag.sink, false).await?.header;
    if head.hash != dag.sink {
        return Err("wrong review header".into());
    }
    Ok((head, dag))
}

pub fn checked_recovery_template(
    head: &kaspa_rpc_core::RpcHeader,
    dag: &kaspa_rpc_core::GetBlockDagInfoResponse,
    template: &kaspa_rpc_core::GetBlockTemplateResponse,
) -> Result<RecoveryCandidate> {
    if !template.is_synced {
        return Err("recovery requires a synchronized template".into());
    }
    if !candidate::recovery_slot(template.block.transactions.iter().map(|tx| &tx.subnetwork_id)) {
        return Err("invalid coinbase or competing lifecycle in the recovery template; reacquire before signing".into());
    }
    let h = &template.block.header;
    Ok(RecoveryCandidate::checked(
        (head.hash, head.daa_score, head.blue_score),
        (dag.sink, dag.virtual_daa_score, &dag.virtual_parent_hashes),
        h.parents_by_level.first().ok_or("missing recovery template parents")?,
        h.daa_score,
        h.blue_score,
        h.palw_state_root,
    )?)
}

fn check_preview(
    response: &Value,
    tip: Hash64,
    assignment: Hash64,
    ruleset: kaspa_consensus_core::Hash,
    root: Hash64,
    daa: u64,
    blue: u64,
) -> Result<()> {
    if response["point"] != tip.to_string()
        || response["assignment"] != assignment.to_string()
        || response["commonRecoveryRuleset"] != ruleset.to_string()
        || response["committedRoot"] != root.to_string()
        || response["candidateClock"] != serde_json::json!([daa, blue])
    {
        return Err("recovery preview differs from the selected state, clock or approved assignment".into());
    }
    Ok(())
}

pub(super) async fn confirm_common(
    port: u16,
    packet: &[u8],
    assignment: Hash64,
    params: &kaspa_consensus_core::config::params::Params,
    ruleset: kaspa_consensus_core::Hash,
    payout_script: &kaspa_consensus_core::tx::ScriptPublicKey,
    valid_from_daa: u64,
    fleet: Option<(Hash64, RecoveryCandidate, &str, String)>,
) -> Result<Hash64> {
    let address = kaspa_txscript::extract_script_pub_key_address(payout_script, params.prefix())?;
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let (head, dag) = selected_review_header(&rpc, params).await?;
        let tip = head.hash;
        let template = rpc.get_block_template(address.clone(), Vec::new()).await?;
        let reviewed = checked_recovery_template(&head, &dag, &template)?;
        let candidate = &template.block.header;
        // Before the signed window opens this is a feasibility check. Funding
        // rechecks the actual inclusion clock just before spending.
        let daa = candidate.daa_score.max(valid_from_daa);
        let blue = candidate.blue_score;
        let mut key = format!("{tip}/{}/{daa}/{blue}", faster_hex::hex_string(packet));
        if let Some((_, _, _, checked)) = &fleet {
            key.push('/');
            key.push_str(checked);
        }
        let response = view(&rpc, "tb1-common-recovery-preview", key, head.daa_score).await?;
        check_preview(&response, tip, assignment, ruleset, candidate.palw_state_root, daa, blue)?;
        if let Some((parent, ref observed, revision, ref checked)) = fleet {
            if tip != parent || observed != &reviewed || response["checkedFunding"].as_str() != Some(checked.as_str())
                || response["sourceCommit"].as_str() != Some(revision) {
                return Err("signing node differs from reviewed deployment or activation window".into());
            }
        }
        let fresh = rpc.get_block_template(address, Vec::new()).await?;
        let latest = rpc.get_block_dag_info().await?;
        if latest.network != params.net || checked_recovery_template(&head, &latest, &fresh)? != reviewed {
            return Err("recovery parent, state or inclusion clock changed during review".into());
        }
        Ok(tip)
    })
    .await;
    let _ = rpc.disconnect().await;
    result?
}

/// Validate the actual unspent fee entry against the local index before funding this carrier.
#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub async fn review_common_recovery_funding(
    port: u16,
    params: &kaspa_consensus_core::config::params::Params,
    tip: Hash64,
    daa: u64,
    blue: u64,
    carrier: &[u8],
    approved: Hash64,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
    script: &kaspa_consensus_core::tx::ScriptPublicKey,
    amount: u64,
    accepting_daa: u64,
) -> Result<()> {
    reviewed_recovery_funding(port, params, tip, daa, blue, carrier, approved, point, script, amount, accepting_daa).await?;
    Ok(())
}

/// Return the exact inclusion view for the payer to recheck on its own connection.
#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub async fn reviewed_recovery_funding(
    port: u16,
    params: &kaspa_consensus_core::config::params::Params,
    tip: Hash64,
    daa: u64,
    blue: u64,
    carrier: &[u8],
    approved: Hash64,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
    script: &kaspa_consensus_core::tx::ScriptPublicKey,
    amount: u64,
    accepting_daa: u64,
) -> Result<RecoveryCandidate> {
    use kaspa_consensus_core::palw_tb1::common_rebootstrap;
    let address = kaspa_txscript::extract_script_pub_key_address(script, params.prefix())?;
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let (head, dag) = selected_review_header(&rpc, params).await?;
        if (head.hash, head.daa_score, head.blue_score) != (tip, daa, blue) {
            return Err("funding tip or header clock changed".into());
        }
        let template = rpc.get_block_template(address.clone(), Vec::new()).await?;
        let reviewed = checked_recovery_template(&head, &dag, &template)?;
        let candidate = &template.block.header;
        let candidate_daa = candidate.daa_score;
        let candidate_blue = candidate.blue_score;
        let packet = common_rebootstrap::signed_preview(carrier, params, candidate_daa, candidate_blue, approved)?;
        common_rebootstrap::calendar::check_signed_parent(params, &packet, head.daa_score)?;
        let ruleset = common_rebootstrap::authorized_ruleset(params).ok_or("common recovery ruleset unavailable")?;
        let key = format!("{tip}/{}/{candidate_daa}/{candidate_blue}", faster_hex::hex_string(&packet));
        let response = view(&rpc, "tb1-common-recovery-preview", key, daa).await?;
        check_preview(&response, tip, approved, ruleset, candidate.palw_state_root, candidate_daa, candidate_blue)?;
        let mut cursor = String::new();
        loop {
            let page = rpc.get_utxos_by_address_page(address.clone(), cursor.clone(), 256).await?;
            if let Some(entry) =
                page.entries.iter().find(|e| e.outpoint.transaction_id == point.transaction_id && e.outpoint.index == point.index)
            {
                let u = &entry.utxo_entry;
                if u.amount != amount
                    || &u.script_public_key != script
                    || u.block_daa_score != accepting_daa
                    || u.is_coinbase && accepting_daa.checked_add(params.coinbase_maturity()).is_none_or(|m| m > daa)
                {
                    return Err("fee amount, script, DAA or coinbase maturity differs".into());
                }
                break;
            }
            if page.next_cursor.is_empty() || page.next_cursor == cursor {
                return Err("unspent fee outpoint unavailable".into());
            }
            cursor = page.next_cursor;
        }
        let fresh = rpc.get_block_template(address, Vec::new()).await?;
        let latest = rpc.get_block_dag_info().await?;
        if latest.network != params.net || checked_recovery_template(&head, &latest, &fresh)? != reviewed {
            return Err("recovery parent, state or inclusion clock changed during review".into());
        }
        Ok(reviewed)
    })
    .await;
    let _ = rpc.disconnect().await;
    result?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signer_and_funder_require_the_reviewed_parent_root_and_both_clock_values() {
        let tip = Hash64::from_bytes([1; 64]);
        let assignment = Hash64::from_bytes([2; 64]);
        let ruleset = kaspa_consensus_core::Hash::from_bytes([3; 32]);
        let root = Hash64::from_bytes([4; 64]);
        let valid = serde_json::json!({"point":tip, "assignment":assignment, "commonRecoveryRuleset":ruleset,
            "committedRoot":root, "candidateClock":[401, 815]});
        assert!(check_preview(&valid, tip, assignment, ruleset, root, 401, 815).is_ok());
        for (field, replacement) in [
            ("committedRoot", serde_json::json!(tip)),
            ("candidateClock", serde_json::json!([401, 814])),
            ("candidateClock", serde_json::json!([400, 815])),
            ("candidateClock", Value::Null),
        ] {
            let mut changed = valid.clone();
            changed[field] = replacement;
            assert!(check_preview(&changed, tip, assignment, ruleset, root, 401, 815).is_err());
        }
    }
}
