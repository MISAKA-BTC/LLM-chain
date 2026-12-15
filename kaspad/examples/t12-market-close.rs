//! Offline only. Use a fresh Linux overlay above a read-only stopped archive.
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
use std::{
    env,
    error::Error,
    fmt, fs,
    io::{self, Write},
    path::Path,
    sync::Arc,
};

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

// Consensus::new writes transition flags even when genesis is skipped. Require
// the fresh private overlay created by testnet12_offline_db_migration.overlay_copy.
// Reject direct DB paths, stacked lower trees and nested mount points.
fn scratch_overlay(root: &Path) -> Result<()> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
    let mut stopped = None;
    for mount in mountinfo.lines() {
        let (left, right) = mount.split_once(" - ").ok_or("missing mount separator")?;
        let target = Path::new(left.split_whitespace().nth(4).ok_or("missing mountpoint")?);
        if target != root {
            if target.starts_with(root) {
                return Err("nested archive mount".into());
            }
            continue;
        }
        let opts = right.strip_prefix("overlay overlay ").ok_or("expected private scratch overlay")?;
        let option = |key: &str| opts.split(',').find_map(|s| s.strip_prefix(key)).ok_or("missing overlay option");
        let lower = option("lowerdir=")?;
        if lower.contains(':') || stopped.is_some() || fs::read_dir(option("upperdir=")?)?.next().is_some() {
            return Err("expected a single archive and unused upper layer".into());
        }
        stopped = Some(Path::new(lower).parent().ok_or("missing backup mount")?);
    }
    let backup = stopped.ok_or("not a scratch overlay")?;
    if !mountinfo.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.nth(4).is_some_and(|p| Path::new(p) == backup)
            && fields.next().is_some_and(|opts| opts.split(',').any(|flag| flag == "ro"))
    }) {
        return Err("expected read-only archive backup mount".into());
    }
    Ok(())
}

fn open_db(path: &Path, metadata: bool) -> Result<Arc<DB>> {
    let guard = kaspa_utils::fd_budget::acquire_guard(64)?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(64);
    options.create_if_missing(false);
    options.set_disable_auto_compactions(true);
    type Rocks = rocksdb::DBWithThreadMode<rocksdb::MultiThreaded>;
    let inner = if metadata { Rocks::open_for_read_only(&options, path, false)? } else { Rocks::open(&options, path)? };
    Ok(Arc::new(DB::new(inner, guard)))
}

fn audit_log(message: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [root, overrides, checkpoint] = args.as_slice() else {
        return Err("expected FRESH_OVERLAY_DATADIR T12_OVERRIDE_JSON INDEPENDENT_PIN_JSON".into());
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
    audit_log(format_args!("T12 market archive opening pinned block {} DAA {} Blue {}", pin.block, pin.daa, pin.blue));
    let root = Path::new(root).canonicalize()?;
    scratch_overlay(&root)?;
    let management = MultiConsensusManagementStore::open_existing(open_db(&root.join("meta"), true)?);
    let directory = management.active_consensus_dir_name()?.ok_or("missing active consensus generation")?;
    let base = root.join("consensus").canonicalize()?;
    let active = base.join(&directory).canonicalize()?;
    if base != root.join("consensus") || active.parent() != Some(base.as_path()) || active.file_name() != Some(directory.as_ref()) {
        return Err("unexpected consensus generation path".into());
    }
    let db = open_db(&active, false)?;
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing T12 state parameters".into());
    };
    let store = DbPalwStateV2Store::new(db.clone(), Empty);
    let (block, state) = store.load_tip_retained_v1(&bundle.state)?.ok_or("missing retained tip")?;
    if (block, state.state_root()) != (pin.block, pin.vesting_state_root) {
        return Err("independent post-state pin differs from the archive tip".into());
    }
    drop(state);
    drop(store);
    let config = ConfigBuilder::new(params).skip_adding_genesis().set_archival().build();
    let (tx, _rx) = async_channel::unbounded();
    audit_log(format_args!("T12 market archive retained tip matched; checking cold startup"));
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
    audit_log(format_args!("T12 market archive cold startup complete; checking selected point"));
    let block = consensus.get_block(pin.block).map_err(|e| format!("archive selected block {}: {e}", pin.block))?;
    if consensus.get_checked_sink_v1()? != pin.block
        || consensus.get_selected_parent_hash(pin.block)? != pin.parent
        || block.header.utxo_commitment != pin.utxo_commitment
        || kaspa_consensus_core::palw_state_proof_v1::state_root_of_pinned_header_v1(&block.header, pin.block).ok()
            != Some(pin.parent_state_root)
    {
        return Err("archive selected path or commitment differs from pin".into());
    }
    let anchor = CapacityAnchorV1 { block: pin.block, daa_score: pin.daa, blue_score: pin.blue, palw_state: pin.vesting_state_root };
    audit_log(format_args!("T12 market archive selected point matched; starting history walk"));
    let result = consensus.t12_pq_market_close_with_progress_v1(
        anchor,
        |checked, block, daa| audit_log(format_args!("T12 market archive checked {checked} blocks; cursor {block} DAA {daa}")),
    )
    .map_err(|e| format!("T12 market archive history walk: {e}"))?;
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
