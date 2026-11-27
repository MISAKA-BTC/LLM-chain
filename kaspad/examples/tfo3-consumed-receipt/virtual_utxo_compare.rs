//! Compare complete virtual UTXO sets from three stopped local peer databases.
use kaspa_consensus::model::stores::{utxo_set::DbUtxoSetStore, virtual_state::VirtualState};
use kaspa_consensus_core::{Hash64, muhash::MuHashExtensions};
use kaspa_database::{
    prelude::{CachePolicy::Empty, CachedDbItem, DB},
    registry::DatabaseStorePrefixes,
};
use kaspa_muhash::MuHash;
use serde_json::json;
use std::{collections::HashSet, error::Error, ffi::OsString, fs, path::Path, sync::Arc};

pub(super) fn compare(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let [tip, first, second, third] = args else { return Err("expected SELECTED_TIP STOPPED_DB1 STOPPED_DB2 STOPPED_DB3".into()) };
    let tip: Hash64 = tip.to_str().ok_or("invalid tip")?.parse()?;
    let mut seen = HashSet::new();
    let mut stores = Vec::new();
    let mut expected = None;
    for path in [first, second, third] {
        let path = fs::canonicalize(Path::new(path))?;
        if !seen.insert(path.clone()) {
            return Err("expected three distinct databases".into());
        }
        let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
        let mut options = rocksdb::Options::default();
        options.set_max_open_files(32);
        let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, path, false)?;
        let db = Arc::new(DB::new(inner, guard));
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
    println!(
        "{}",
        json!({"selectedTip":tip,"virtualParents":parents,"virtualDaa":daa,"utxoRows":count,"multiset":multiset,"matchingPeers":3})
    );
    Ok(())
}
