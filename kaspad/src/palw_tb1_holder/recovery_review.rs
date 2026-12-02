//! The key holder's local node independently rechecks the current selected branch before signing.
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_tb1::rebootstrap::{HolderLease, RecoveryHolder, RecoveryPlan, RecoveryStatement},
};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi};
use kaspa_wrpc_client::{
    KaspaRpcClient, WrpcEncoding,
    client::{ConnectOptions, ConnectStrategy},
};
use serde_json::Value;
use std::{collections::BTreeSet, error::Error, time::Duration};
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

pub(super) async fn confirm_common(
    port: u16,
    packet: &[u8],
    assignment: Hash64,
    params: &kaspa_consensus_core::config::params::Params,
    ruleset: kaspa_consensus_core::Hash,
) -> Result<Hash64> {
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let dag = rpc.get_block_dag_info().await?;
        let status = rpc.get_palw_node_status().await?;
        if dag.network.to_string() != "testnet-12"
            || status.genesis_hash != params.genesis.hash.to_string()
            || status.consensus_params_id != params.consensus_params_id().to_string()
        {
            return Err("wrong review network".into());
        }
        let tip = dag.sink;
        let head = rpc.get_block(tip, false).await?.header;
        if head.hash != tip {
            return Err("wrong review header".into());
        }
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

pub(super) async fn confirm(
    port: u16,
    reviewed: Hash64,
    statement: &RecoveryStatement,
    plan: &RecoveryPlan,
    roster: &[RecoveryHolder; 4],
) -> Result<()> {
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), confirm_at_sink(&rpc, reviewed, statement, plan, roster)).await;
    let _ = rpc.disconnect().await;
    result?
}

async fn confirm_at_sink(
    rpc: &KaspaRpcClient,
    reviewed: Hash64,
    statement: &RecoveryStatement,
    plan: &RecoveryPlan,
    roster: &[RecoveryHolder; 4],
) -> Result<()> {
    let status = rpc.get_palw_node_status().await?;
    if status.genesis_hash != statement.genesis.to_string() || status.consensus_params_id != statement.ruleset.to_string() {
        return Err("signer's node genesis or consensus ruleset differs from the proposal".into());
    }
    let dag = rpc.get_block_dag_info().await?;
    let tip = dag.sink;
    if dag.network.to_string() != "testnet-12" {
        return Err("expected local testnet-12 node".into());
    }
    let block = rpc.get_block(reviewed, false).await?;
    if block.header.hash != reviewed || !block.verbose_data.is_some_and(|v| v.hash == reviewed && v.is_chain_block) {
        return Err("packet review block left the selected chain".into());
    }
    let head = rpc.get_block(tip, false).await?.header;
    let daa = head.daa_score;
    if head.hash != tip || !palw_t12_shipped_params().palw_t12_initial_recovery_active_at(daa) {
        return Err("initial recovery is inactive at this tip".into());
    }
    let committee = view(rpc, "tb1-committee", String::new(), daa).await?;
    if committee["network"] != "testnet-12"
        || committee["selectedTip"] != tip.to_string()
        || committee["selectedTipBlueScore"] != head.blue_score
        || committee["nowDaa"] != daa
        || committee["tb1BootstrapPlanId"] != statement.predecessor.to_string()
        || committee["bootstrapPreparation"]["state"] != "absent"
        || committee["initialRecovery"]["state"] != "absent"
    {
        return Err("old plan, selected tip or initial generation differs".into());
    }
    let anchor = view(rpc, "tb1-recovery-anchor", format!("{tip}/{}", statement.stable_anchor), daa).await?;
    if anchor["point"] != tip.to_string()
        || anchor["anchor"] != statement.stable_anchor.to_string()
        || anchor["stable"] != true
        || anchor["parentFinalityPoint"].as_str().and_then(|v| v.parse::<Hash64>().ok()).is_none_or(|v| v == Hash64::default())
    {
        return Err("signed anchor is not stable at the local selected parent".into());
    }
    let mut reservations = BTreeSet::new();
    let mut lots = BTreeSet::new();
    let mut inclusion = daa.max(statement.valid_from_daa);
    for holder in roster {
        let row = view(rpc, "tb1-holder-lease", format!("{tip}/{}", holder.lease), daa).await?;
        let data = &row["lease"];
        if row["point"] != tip.to_string() || data["id"] != holder.lease.to_string() || data["collateralBacked"] != true {
            return Err("registered lease or UTXO backing differs".into());
        }
        let wire = data["leaseTermsHex"].as_str().ok_or("missing public lease terms")?;
        let mut bytes = [0; 2500];
        if wire.len() != bytes.len() * 2 {
            return Err("incorrect lease width".into());
        }
        faster_hex::hex_decode(wire.as_bytes(), &mut bytes)?;
        let lease: HolderLease = borsh::from_slice(&bytes)?;
        if lease.id() != holder.lease
            || lease.holder_key != holder.key
            || lease.amount_sompi == 0
            || !lots.insert((lease.funding, lease.lot_index))
            || lease.communication_keys.contains(&Hash64::default())
            || lease.communication_keys.iter().collect::<BTreeSet<_>>().len() != 3
            || lease.control_reservations.iter().any(|&id| id == Hash64::default() || !reservations.insert(id))
            || plan.rounds.iter().any(|r| r.deadline_exclusive_daa > lease.until_exclusive_daa)
        {
            return Err("lease terms or purpose reservations cannot serve the plan".into());
        }
        inclusion = inclusion.max(lease.from_daa);
    }
    if palw_t12_shipped_params().palw_tb1_common_roles_active_at(inclusion) {
        return Err("dedicated-lease recovery is closed at the earliest inclusion DAA".into());
    }
    if inclusion >= statement.deadline_exclusive_daa
        || plan.rounds.iter().any(|r| r.release_from_daa <= inclusion || r.vss_and_freeze_blue[0].saturating_sub(head.blue_score) < 2)
        || rpc.get_block_dag_info().await?.sink != tip
    {
        return Err("recovery interval, exchange cut or selected tip changed".into());
    }
    Ok(())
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
    let packet = kaspa_consensus_core::palw_tb1::common_rebootstrap::signed_preview(
        carrier,
        params,
        daa,
        blue,
        approved,
    )?;
    let ruleset = kaspa_consensus_core::palw_tb1::common_rebootstrap::authorized_ruleset(params).ok_or("common recovery ruleset unavailable")?;
    if confirm_common(port, &packet, approved, params, ruleset).await? != tip {
        return Err("funding state no longer matches selected approval tip".into());
    }
    let address = kaspa_txscript::extract_script_pub_key_address(script, params.prefix())?;
    let rpc = connect_local(port).await?;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        if rpc.get_block_dag_info().await?.sink != tip {
            return Err("funding tip changed".into());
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
