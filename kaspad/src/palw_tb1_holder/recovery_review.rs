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

pub(super) async fn confirm(
    port: u16,
    reviewed: Hash64,
    statement: &RecoveryStatement,
    plan: &RecoveryPlan,
    roster: &[RecoveryHolder; 4],
) -> Result<()> {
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
    if inclusion >= statement.deadline_exclusive_daa
        || plan.rounds.iter().any(|r| r.release_from_daa <= inclusion || r.vss_and_freeze_blue[0].saturating_sub(head.blue_score) < 2)
        || rpc.get_block_dag_info().await?.sink != tip
    {
        return Err("recovery interval, exchange cut or selected tip changed".into());
    }
    Ok(())
}
