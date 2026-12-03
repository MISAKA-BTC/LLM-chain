//! The key holder's local node independently rechecks the current selected branch before signing.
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
) -> Result<kaspa_rpc_core::RpcHeader> {
    let dag = rpc.get_block_dag_info().await?;
    let status = rpc.get_palw_node_status().await?;
    if dag.network.to_string() != "testnet-12"
        || status.genesis_hash != params.genesis.hash.to_string()
        || status.consensus_params_id != params.consensus_params_id().to_string()
    {
        return Err("wrong review network".into());
    }
    if !rpc.get_server_info().await?.is_synced {
        return Err("recovery review requires a synchronized node".into());
    }
    let head = rpc.get_block(dag.sink, false).await?.header;
    if head.hash != dag.sink {
        return Err("wrong review header".into());
    }
    Ok(head)
}

pub(super) async fn confirm_common(
    port: u16,
    packet: &[u8],
    assignment: Hash64,
    params: &kaspa_consensus_core::config::params::Params,
    ruleset: kaspa_consensus_core::Hash,
) -> Result<Hash64> {
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let head = selected_review_header(&rpc, params).await?;
        let tip = head.hash;
        let response =
            view(&rpc, "tb1-common-recovery-preview", format!("{tip}/{}", faster_hex::hex_string(packet)), head.daa_score).await?;
        if response["point"] != tip.to_string()
            || response["assignment"] != assignment.to_string()
            || response["commonRecoveryRuleset"] != ruleset.to_string()
            || rpc.get_block_dag_info().await?.sink != tip
        {
            return Err("selected common-duty authorization changed during review".into());
        }
        Ok(tip)
    })
    .await;
    let _ = rpc.disconnect().await;
    result?
}

/// Validate the actual unspent fee entry against the local index before funding this carrier.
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
    use kaspa_consensus_core::palw_tb1::common_rebootstrap;
    let address = kaspa_txscript::extract_script_pub_key_address(script, params.prefix())?;
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let head = selected_review_header(&rpc, params).await?;
        if (head.hash, head.daa_score, head.blue_score) != (tip, daa, blue) {
            return Err("funding tip or header clock changed".into());
        }
        let template = rpc.get_block_template(address.clone(), Vec::new()).await?;
        let candidate = &template.block.header;
        if !template.is_synced || !candidate.parents_by_level.first().is_some_and(|parents| parents.contains(&tip)) {
            return Err("recovery funding requires a synchronized template extending the reviewed tip".into());
        }
        let candidate_daa = candidate.daa_score;
        let candidate_blue = candidate.blue_score;
        let packet = common_rebootstrap::signed_preview(carrier, params, candidate_daa, candidate_blue, approved)?;
        let ruleset = common_rebootstrap::authorized_ruleset(params).ok_or("common recovery ruleset unavailable")?;
        let key = format!("{tip}/{}/{candidate_daa}/{candidate_blue}", faster_hex::hex_string(&packet));
        let response = view(&rpc, "tb1-common-recovery-preview", key, daa).await?;
        if response["point"] != tip.to_string() || response["assignment"] != approved.to_string()
            || response["commonRecoveryRuleset"] != ruleset.to_string()
            || response["committedRoot"] != candidate.palw_state_root.to_string()
            || response["candidateClock"] != serde_json::json!([candidate_daa, candidate_blue])
        {
            return Err("funding template differs from the authorized recovery preview".into());
        }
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
        if rpc.get_block_dag_info().await?.sink != tip {
            return Err("selected tip changed during fee review".into());
        }
        Ok(())
    })
    .await;
    let _ = rpc.disconnect().await;
    result?
}
