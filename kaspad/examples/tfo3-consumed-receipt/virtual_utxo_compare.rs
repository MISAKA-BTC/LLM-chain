//! Read a settled archival source or compare complete virtual UTXO sets across three stopped peers.
use kaspa_consensus::model::stores::{utxo_set::DbUtxoSetStore, virtual_state::VirtualState};
use kaspa_consensus_core::{Hash64, muhash::MuHashExtensions};
use kaspa_database::{
    prelude::{CachePolicy::Empty, CachedDbItem, DB},
    registry::DatabaseStorePrefixes,
};
use kaspa_muhash::MuHash;
use serde_json::json;
use std::{collections::HashSet, error::Error, ffi::OsString, fs, path::Path, sync::Arc};

pub(super) fn open_read_only(path: &Path) -> Result<Arc<DB>, Box<dyn Error>> {
    let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(32);
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, path, false)?;
    Ok(Arc::new(DB::new(inner, guard)))
}

fn active_database(datadir: &Path) -> Result<std::path::PathBuf, Box<dyn Error>> {
    use kaspa_consensus::consensus::factory::MultiConsensusManagementStore;
    let meta = open_read_only(&datadir.join("meta"))?;
    let directory = MultiConsensusManagementStore::open_existing(meta)
        .active_consensus_dir_name()?
        .ok_or("stopped peer has no active consensus generation")?;
    let root = datadir.join("consensus").canonicalize()?;
    let path = root.join(&directory).canonicalize()?;
    if path.parent() != Some(root.as_path()) || path.file_name() != Some(std::ffi::OsStr::new(&directory)) {
        return Err("active generation is outside its consensus directory".into());
    }
    Ok(path)
}

pub(super) fn compare(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    use kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store;
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
    let (args, fee_split) = match args {
        [flag, split, rest @ ..] if flag == "--fee-split" => {
            (rest, Some(split.to_str().ok_or("invalid fee split")?.parse::<Hash64>()?))
        }
        _ => (args, None),
    };
    let archive_only = args.first().is_some_and(|flag| flag == "--paid-archive-handoff");
    let datadirs = args.first().is_some_and(|flag| flag == "--paid-handoff-datadirs");
    let (args, paid) = match args {
        [flag, config, salt, claim, award, rest @ ..] if archive_only || datadirs || flag == "--paid-handoff" => {
            let config = fs::canonicalize(config)?;
            let salt = salt.to_str().ok_or("invalid salt")?;
            let params = kaspad_lib::private_integration::private_paid_qf1_config_params(&salt.parse()?, &config)?;
            let claim: Hash64 = claim.to_str().ok_or("invalid claim")?.parse()?;
            let award: Hash64 = award.to_str().ok_or("invalid award")?.parse()?;
            (rest, Some((config, salt, params, claim, award)))
        }
        _ => (args, None),
    };
    let (tip, paths) = args.split_first().ok_or("missing selected tip")?;
    if archive_only && (paid.is_none() || paths.len() != 1) {
        return Err("expected --paid-archive-handoff CONFIG SALT CLAIM AWARD SELECTED_TIP STOPPED_ARCHIVAL_DB".into());
    }
    if !archive_only && paths.len() != 3 {
        return Err("expected SELECTED_TIP STOPPED_DB1 STOPPED_DB2 STOPPED_DB3".into());
    }
    let tip: Hash64 = tip.to_str().ok_or("invalid tip")?.parse()?;
    let mut seen = HashSet::new();
    let mut stores = Vec::new();
    let mut expected = None;
    let mut applied_root = None;
    let mut settlement_parent = None;
    let paths = paths
        .iter()
        .map(|path| if datadirs { active_database(Path::new(path)) } else { Ok(fs::canonicalize(path)?) })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    for path in &paths {
        if !seen.insert(path.clone()) {
            return Err("expected three distinct databases".into());
        }
        let db = open_read_only(path)?;
        if let Some((_, _, params, claim, award)) = &paid {
            let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                return Err("missing paid state rules".into());
            };
            use kaspa_consensus::model::stores::ghostdag::{DbGhostdagStore, GhostdagStoreReader};
            let store = DbPalwStateV2Store::new(db.clone(), Empty);
            let (_, anchor) = store.load_tip(&bundle.state)?.ok_or("missing applied tip")?;
            let (state, _) = crate::award_settlement::at_selected(db.clone(), &store, &bundle.state, anchor, None)?;
            let parent = DbGhostdagStore::new(db.clone(), 0, Empty, Empty).get_selected_parent(tip)?;
            let point = (parent, store.state_root_of(parent)?);
            if settlement_parent.replace(point).is_some_and(|previous| previous != point) {
                return Err("settlement carriage parent or its state root differs across stopped peers".into());
            }
            let receipt = state.moe3_award_receipt(*claim).ok_or("missing paid award")?;
            receipt.check_conservation()?;
            if receipt.block != *award
                || receipt.market_terminal.is_none()
                || receipt.lp_atoms == 0
                || receipt.miner_atoms == 0
                || !state.moe3_work_consumed(receipt.work)
            {
                return Err("peer has another applied tip or paid award".into());
            }
            let root = state.state_root();
            if applied_root.replace(root).is_some_and(|previous| previous != root) {
                return Err("applied PALW roots differ".into());
            }
        }
        let view = CachedDbItem::<Arc<VirtualState>>::new(db.clone(), DatabaseStorePrefixes::VirtualState.into()).read()?;
        if view.ghostdag_data.selected_parent != tip {
            return Err("stopped peer is at another selected tip".into());
        }
        let mut parents = view.parents.clone();
        parents.sort_unstable();
        let identity = (parents, view.daa_score, view.multiset.clone().finalize());
        if expected.as_ref().is_some_and(|other| other != &identity) {
            return Err("virtual parents, DAA or multiset differ".into());
        }
        expected = Some(identity);
        stores.push(DbUtxoSetStore::new(db, Empty, DatabaseStorePrefixes::VirtualUtxoset.into()));
    }
    let (parents, daa, multiset) = expected.ok_or("no virtual state")?;
    let mut streams = stores.iter().map(DbUtxoSetStore::iterator);
    let mut reference = streams.next().ok_or("missing reference peer")?;
    let mut replicas: Vec<_> = streams.collect();
    let mut count = 0u64;
    let mut unspent_split = Vec::new();
    let mut sum = MuHash::new();
    for row in &mut reference {
        let (outpoint, value) = row?;
        for stream in &mut replicas {
            let next = stream.next().transpose()?.ok_or("peer is missing a virtual UTXO")?;
            if next.0 != outpoint || next.1 != value {
                return Err(format!("peer differs at virtual UTXO {outpoint}").into());
            }
        }
        sum.add_utxo(&outpoint, &value);
        if Some(outpoint.transaction_id) == fee_split {
            unspent_split.push(json!({"index":outpoint.index,"amount":value.amount,"blockDaaScore":value.block_daa_score,
                "scriptPublicKey":value.script_public_key,"isCoinbase":value.is_coinbase}));
        }
        count += 1;
    }
    for stream in &mut replicas {
        if stream.next().transpose()?.is_some() {
            return Err("peer has extra virtual UTXOs".into());
        }
    }
    if count == 0 || sum.finalize() != multiset {
        return Err("empty UTXO set or stored multiset mismatch".into());
    }
    let mut report = json!({"selectedTip":tip,"virtualParents":parents,"virtualDaa":daa,"utxoRows":count,"multiset":multiset,"matchingPeers":paths.len()});
    if let Some(id) = fee_split {
        report["feeSplit"] = json!({"transactionId":id,"unspentOutputs":unspent_split});
    }
    if let Some((config, salt, params, claim, award)) = paid {
        let profile = if params.private_paid_qf1_fast() { "fow1-paid-qf1-fast-v1" } else { "fow1-paid-qf1-v1" };
        let handoff = json!({"version":1,"profile":profile,"salt":salt,"tb1Directory":config,
            "archiveDb":fs::canonicalize(&paths[0])?,"genesis":params.genesis.hash,"consensusParamsId":params.consensus_params_id().to_string(),
            "tip":tip,"stateRoot":applied_root.ok_or("missing applied root")?,"claim":claim,"awardBlock":award});
        if archive_only {
            // The restore harness independently authenticates this cut. Only the
            // three-DB form can produce a matchingPeers or multi-peer evidence envelope.
            println!("{handoff}");
            return Ok(());
        }
        let (parent, parent_root) = settlement_parent.ok_or("missing settlement carriage parent")?;
        report["settlementParent"] = json!({"parent":parent,"root":parent_root});
        report["handoff"] = handoff;
    }
    println!("{report}");
    Ok(())
}
