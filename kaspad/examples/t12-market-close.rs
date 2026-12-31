//! Offline only. Use a fresh Linux overlay above a read-only stopped archive.
//! The independent checkpoint and state root must describe this exact tip. No rollback,
//! service startup, network access, profile fallback or adoption of the result.
#[path = "t12-market-close/lead_history.rs"]
mod lead_history;

use kaspa_consensus::{
    consensus::{Consensus, factory::MultiConsensusManagementStore},
    model::stores::{
        block_transactions::DbBlockTransactionsStore,
        palw_state_v2::DbPalwStateV2Store,
        statuses::{DbStatusesStore, StatusesStoreReader},
    },
    pipeline::ProcessingCounters,
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    blockstatus::BlockStatus,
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

#[derive(Clone, Deserialize, serde::Serialize)]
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

// Match the full audit's ancestry and availability requirements before decoding
// block bodies and PALW deltas or reverting state.
fn preflight_history(
    anchor: CapacityAnchorV1,
    genesis: Hash64,
    mut scores: impl FnMut(Hash64) -> Result<(u64, u64)>,
    mut parent_of: impl FnMut(Hash64) -> Result<Hash64>,
    mut check_rows: impl FnMut(Hash64, bool) -> Result<()>,
) -> Result<u64> {
    if anchor.block == genesis {
        return Err("market archive pin must follow genesis".into());
    }
    let mut id = anchor.block;
    let (mut daa, mut blue) = scores(id).map_err(|e| format!("read pinned header {id}: {e}"))?;
    if (daa, blue) != (anchor.daa_score, anchor.blue_score) {
        return Err("market archive header scores differ from pin".into());
    }
    let mut checked = 0;
    loop {
        check_rows(id, id == genesis).map_err(|e| format!("at {id} DAA {daa} Blue {blue}: {e}"))?;
        if id == genesis {
            return Ok(checked);
        }
        let parent = parent_of(id).map_err(|e| format!("read selected parent at {id} DAA {daa}: {e}"))?;
        let (parent_daa, parent_blue) = scores(parent).map_err(|e| format!("read parent header {parent} of {id} DAA {daa}: {e}"))?;
        if parent_blue >= blue || parent_daa > daa {
            return Err(
                format!("parent {parent} DAA {parent_daa} Blue {parent_blue} is out of order at {id} DAA {daa} Blue {blue}").into()
            );
        }
        checked += 1;
        (id, daa, blue) = (parent, parent_daa, parent_blue);
    }
}

fn check_history_rows(
    status: BlockStatus,
    genesis: bool,
    has_body: impl FnOnce() -> Result<bool>,
    has_delta: impl FnOnce() -> Result<bool>,
) -> Result<()> {
    if !status.has_block_body() {
        return Err(format!("block body unavailable according to status {status:?}").into());
    }
    if !genesis && status != BlockStatus::StatusUTXOValid {
        return Err(format!("selected block has status {status:?}, expected UTXO-valid").into());
    }
    if !has_body().map_err(|e| format!("read block body key: {e}"))? {
        return Err("missing block body row".into());
    }
    if !genesis && !has_delta().map_err(|e| format!("read PALW delta key: {e}"))? {
        return Err("missing PALW delta row".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    // The offline receipt checks the actual reader image, not the node or
    // checkout beside it. Keep the full build ID reachable even after LTO.
    if matches!(args.as_slice(), [flag] if flag == "--source-commit") {
        let id = kaspad_lib::revision::hash_str().ok_or("missing archive reader build revision")?;
        if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid archive reader build revision".into());
        }
        println!("{id}");
        return Ok(());
    }
    let (native_only, history_from, through, paths) = match args.as_slice() {
        [flag, paths @ ..] if flag == "--native-scope" => (true, None, None, paths),
        [flag, from, option, block, paths @ ..] if flag == "--lead-history" && option == "--through" => {
            let daa = from.to_str().ok_or("invalid first DAA")?.parse::<u64>()?;
            let id = block.to_str().ok_or("invalid common block")?.parse::<Hash64>()?;
            (false, Some(daa), Some(id), paths)
        }
        [flag, from, paths @ ..] if flag == "--lead-history" => {
            let daa = from.to_str().ok_or("invalid first DAA")?.parse::<u64>()?;
            (false, Some(daa), None, paths)
        }
        paths => (false, None, None, paths),
    };
    let [root, overrides, checkpoint] = paths else {
        return Err(
            "expected [--native-scope | --lead-history FIRST_DAA [--through SELECTED_BLOCK]] FRESH_OVERLAY_DATADIR T12_OVERRIDE_JSON INDEPENDENT_PIN_JSON".into(),
        );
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
    // Keep the authenticated tip for the offline walk only.
    let history = history_from.map(|first| (first, state, params.clone()));
    let config = ConfigBuilder::new(params).skip_adding_genesis().set_archival().build();
    let (tx, _rx) = async_channel::unbounded();
    audit_log(format_args!("T12 market archive retained tip matched; checking cold startup"));
    let consensus = Consensus::new(
        db.clone(),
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
    if let Some((first, state, profile)) = history {
        let statuses = DbStatusesStore::new(db, Empty);
        let report = lead_history::scan(&consensus, &store, &statuses, &profile, &pin, state, first, through)?;
        if management.active_consensus_dir_name()?.as_ref() != Some(&directory) || consensus.get_checked_sink_v1()? != pin.block {
            return Err("archive changed during Lead history scan".into());
        }
        println!("{report}");
        return Ok(());
    }
    if native_only {
        let totals = consensus.t12_pq_native_scope_at_tip_v1(anchor, None)?.totals();
        if management.active_consensus_dir_name()?.as_ref() != Some(&directory) || consensus.get_checked_sink_v1()? != pin.block {
            return Err("archive changed during native scope scan".into());
        }
        println!(
            "{}",
            json!({"scope":"precut_native_utxo_measurement_only","activationAllowed":false,
            "genesis":pin.genesis,"params":pin.params,"schedule":pin.schedule,"block":pin.block,"daa":pin.daa,"blue":pin.blue,
            "vestingStateRoot":pin.vesting_state_root,"utxoCommitment":pin.utxo_commitment,
            "nativeCount":totals.native_count,"nativeSompi":totals.native_sompi.to_string(),
            "otherCount":totals.other_count,"otherSompi":totals.other_sompi.to_string()})
        );
        return Ok(());
    }
    audit_log(format_args!("T12 market archive selected point matched; checking history row availability"));
    let bodies = DbBlockTransactionsStore::new(db.clone(), Empty);
    let statuses = DbStatusesStore::new(db, Empty);
    let checked = preflight_history(
        anchor,
        pin.genesis,
        |id| {
            let header = consensus.get_header(id)?;
            Ok((header.daa_score, header.blue_score))
        },
        |id| Ok(consensus.get_selected_parent_hash(id)?),
        |id, genesis| {
            check_history_rows(
                statuses.get(id).map_err(|e| format!("read status: {e}"))?,
                genesis,
                || Ok(bodies.has(id)?),
                || Ok(store.has_delta(id)?),
            )
        },
    )
    .map_err(|e| format!("T12 market archive history preflight: {e}"))?;
    if management.active_consensus_dir_name()?.as_ref() != Some(&directory) || consensus.get_checked_sink_v1()? != pin.block {
        return Err("archive changed during history preflight".into());
    }
    audit_log(format_args!("T12 market archive found required rows for {checked} blocks and genesis; starting full history walk"));
    let result = consensus
        .t12_pq_market_close_with_progress_v1(anchor, |checked, block, daa| {
            audit_log(format_args!("T12 market archive checked {checked} blocks; cursor {block} DAA {daa}"))
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_accepts_equal_daa_and_stops_at_genesis() {
        let genesis = Hash64::from_bytes([1; 64]);
        let parent = Hash64::from_bytes([2; 64]);
        let tip = Hash64::from_bytes([3; 64]);
        let anchor = CapacityAnchorV1 { block: tip, daa_score: 5, blue_score: 2, palw_state: tip };
        let mut rows = Vec::new();
        let checked = preflight_history(
            anchor,
            genesis,
            |id| {
                Ok(if id == tip {
                    (5, 2)
                } else if id == parent {
                    (5, 1)
                } else {
                    (0, 0)
                })
            },
            |id| {
                if id == tip {
                    Ok(parent)
                } else {
                    assert_eq!(id, parent);
                    Ok(genesis)
                }
            },
            |id, is_genesis| {
                rows.push((id, is_genesis));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(checked, 2);
        assert_eq!(rows, [(tip, false), (parent, false), (genesis, true)]);
    }

    #[test]
    fn preflight_rejects_mixed_pin_or_out_of_order_parent() {
        let genesis = Hash64::from_bytes([1; 64]);
        let tip = Hash64::from_bytes([2; 64]);
        let anchor = CapacityAnchorV1 { block: tip, daa_score: 5, blue_score: 2, palw_state: tip };
        let bad_pin = preflight_history(anchor, genesis, |_| Ok((4, 2)), |_| panic!(), |_, _| panic!()).unwrap_err();
        assert!(bad_pin.to_string().contains("scores differ from pin"));
        for parent_scores in [(5, 2), (6, 1)] {
            let error = preflight_history(
                anchor,
                genesis,
                |id| Ok(if id == tip { (5, 2) } else { parent_scores }),
                |_| Ok(genesis),
                |id, _| {
                    assert_eq!(id, tip);
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains("is out of order"));
        }
    }

    #[test]
    fn preflight_requires_body_and_delta_with_genesis_delta_exception() {
        let valid = BlockStatus::StatusUTXOValid;
        assert!(check_history_rows(valid, true, || Ok(true), || panic!()).is_ok());
        let body = check_history_rows(valid, true, || Ok(false), || panic!()).unwrap_err();
        assert_eq!(body.to_string(), "missing block body row");
        let delta = check_history_rows(valid, false, || Ok(true), || Ok(false)).unwrap_err();
        assert_eq!(delta.to_string(), "missing PALW delta row");
        let status = check_history_rows(BlockStatus::StatusHeaderOnly, false, || panic!(), || panic!()).unwrap_err();
        assert!(status.to_string().contains("StatusHeaderOnly"));
    }
}
