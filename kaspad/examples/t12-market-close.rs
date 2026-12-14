//! Offline only. Open the management-selected generation of a stopped archive read-only.
//! The independent checkpoint and state root must describe this exact tip. No rollback,
//! service startup, network access, profile fallback or adoption of the result.
use kaspa_consensus::{
    consensus::{Consensus, factory::MultiConsensusManagementStore},
    model::stores::palw_state_v2::DbPalwStateV2Store,
    pipeline::ProcessingCounters,
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{
        ConfigBuilder,
        params::{OverrideParams, Params},
    },
    mining_rules::MiningRules,
    network::{NetworkId, NetworkType},
    palw_gc2::capacity_v1::CapacityAnchorV1,
};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_consensusmanager::SessionLock;
use kaspa_database::prelude::{CachePolicy::Empty, DB};
use kaspa_txscript::caches::TxScriptCacheCounters;
use serde::Deserialize;
use serde_json::json;
use std::{env, error::Error, fs, path::Path, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pin {
    genesis: Hash64,
    params: String,
    schedule: String,
    block: Hash64,
    parent: Hash64,
    daa: u64,
    blue: u64,
    utxo_commitment: Hash64,
    parent_state_root: Hash64,
    vesting_state_root: Hash64,
}

fn read_only(path: &Path) -> Result<Arc<DB>> {
    let guard = kaspa_utils::fd_budget::acquire_guard(64)?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(64);
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, path, false)?;
    Ok(Arc::new(DB::new(inner, guard)))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [root, overrides, checkpoint] = args.as_slice() else {
        return Err("expected STOPPED_DATADIR T12_OVERRIDE_JSON INDEPENDENT_PIN_JSON".into());
    };
    let pin: Pin = serde_json::from_slice(&fs::read(checkpoint)?)?;
    let overrides: OverrideParams = serde_json::from_slice(&fs::read(overrides)?)?;
    let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)).override_params(overrides)?;
    if params.genesis.hash != kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash
        || params.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
        || params.genesis.hash != pin.genesis
        || params.consensus_params_id().to_string() != pin.params
        || params.consensus_schedule_id().to_string() != pin.schedule
        || params.evm_pq_launch.is_some()
        || params.t12_pq_rules.is_some()
    {
        return Err("expected the pinned pre-cut T12 profile".into());
    }
    let root = Path::new(root);
    let management = MultiConsensusManagementStore::open_existing(read_only(&root.join("meta"))?);
    let directory = management.active_consensus_dir_name()?.ok_or("missing active consensus generation")?;
    let base = root.join("consensus").canonicalize()?;
    let active = base.join(&directory).canonicalize()?;
    if active.parent() != Some(base.as_path()) || active.file_name() != Some(directory.as_ref()) {
        return Err("unexpected consensus generation path".into());
    }
    let db = read_only(&active)?;
    let tip = DbPalwStateV2Store::new(db.clone(), Empty).tip_record()?.ok_or("missing retained tip")?;
    if (tip.block, tip.state_root) != (pin.block, pin.vesting_state_root) {
        return Err("independent post-state pin differs from the archive tip".into());
    }
    drop(tip);
    let config = ConfigBuilder::new(params).skip_adding_genesis().set_archival().build();
    let (tx, _rx) = async_channel::unbounded();
    let consensus = Consensus::new(
        db,
        Arc::new(config),
        SessionLock::new(),
        Arc::new(ConsensusNotificationRoot::new(tx)),
        Arc::new(ProcessingCounters::default()),
        Arc::new(TxScriptCacheCounters::default()),
        0,
        Arc::new(MiningRules::default()),
    )
    .map_err(|e| format!("archive cold start: {e:?}"))?;
    let block = consensus.get_block(pin.block)?;
    if consensus.get_checked_sink_v1()? != pin.block
        || consensus.get_selected_parent_hash(pin.block)? != pin.parent
        || block.header.utxo_commitment != pin.utxo_commitment
        || kaspa_consensus_core::hashing::header::committed_palw_parent_root(&block.header) != Some(pin.parent_state_root)
    {
        return Err("archive selected path or commitment differs from pin".into());
    }
    let anchor = CapacityAnchorV1 { block: pin.block, daa_score: pin.daa, blue_score: pin.blue, palw_state: pin.vesting_state_root };
    let result = consensus.t12_pq_market_close_at_tip_v1(anchor)?;
    if management.active_consensus_dir_name()?.as_ref() != Some(&directory) || consensus.get_checked_sink_v1()? != pin.block {
        return Err("archive changed during audit".into());
    }
    // Only the recorded obligations in the old validated fold. An independent
    // order-by-order audit and public approval are separate requirements.
    println!(
        "{}",
        json!({"scope":"recorded_market_liabilities_only","activationAllowed":false,
        "genesis":pin.genesis,"params":pin.params,"schedule":pin.schedule,"block":pin.block,"daa":pin.daa,"blue":pin.blue,
        "vestingStateRoot":pin.vesting_state_root,"reconciliation":result.reconciliation,
        "openOrders":result.open_orders,"unpaidRefunds":result.unpaid_refunds,
        "unpaidSales":result.unpaid_sales,"unsettledLegs":result.unsettled_legs})
    );
    Ok(())
}
