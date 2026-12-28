//! Local restart guard. Consensus authorization still comes from the
//! validated release and the selected activation anchors, never this row.
use super::*;
use crate::model::stores::{
    headers::{DbHeadersStore, HeaderStoreReader},
    headers_selected_tip::{DbHeadersSelectedTipStore, HeadersSelectedTipStoreReader},
};
use kaspa_consensus_core::{
    Hash64,
    config::params::mainnet_activation::{self, HistoryEntry},
};
use std::path::Path;

const KEY: &[u8] = b"mainnet/activation-history/1";

fn invalid(reason: impl ToString) -> StoreError {
    StoreError::DataInconsistency(format!(
        "Mainnet startup history: {}. Restore the matching release and activation file",
        reason.to_string()
    ))
}

// Compare canonical bytes without decoding an untrusted length. A prefix
// includes its own row count so that a torn write cannot look like a rollback.
fn encode(genesis: Hash64, rows: &[HistoryEntry]) -> Vec<u8> {
    let mut bytes = genesis.as_byte_slice().to_vec();
    bytes.extend_from_slice(&(rows.len() as u64).to_le_bytes());
    for (at, params, schedule) in rows {
        bytes.extend_from_slice(&at.to_le_bytes());
        bytes.extend_from_slice(&params.as_bytes());
        bytes.extend_from_slice(&schedule.as_bytes());
    }
    bytes
}

fn reconcile(
    genesis: Hash64,
    rows: &[HistoryEntry],
    old: Option<&[u8]>,
    occupied: bool,
    tip: impl FnOnce() -> StoreResult<u64>,
) -> StoreResult<Option<Vec<u8>>> {
    if rows.first().is_none_or(|row| row.0 != 0) || rows.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return Err(invalid("unordered contract history"));
    }
    if let Some(old) = old {
        let prefix = (1..=rows.len())
            .find(|&n| encode(genesis, &rows[..n]) == old)
            .ok_or_else(|| invalid("Genesis, parameters or schedule changed, or a previous activation was removed"))?;
        let Some(next) = rows.get(prefix) else { return Ok(None) };
        if occupied && next.0 <= tip()? {
            return Err(invalid("an added rule would reinterpret a previously selected header"));
        }
    } else if occupied {
        return Err(invalid("funded generation has no original activation history"));
    }
    Ok(Some(encode(genesis, rows)))
}

pub(super) fn pending(metadata: &MultiConsensusMetadata, config: &Config, active: Option<&Arc<DB>>) -> StoreResult<Option<Vec<u8>>> {
    let old = metadata.props.get(KEY).map(Vec::as_slice);
    if !config.net.is_mainnet() || config.mainnet_paid_tb1_profile().is_none() {
        return if old.is_some() { Err(invalid("cannot reopen a funded chain under a different profile")) } else { Ok(None) };
    }
    let rows = mainnet_activation::history(&config.params).map_err(invalid)?;
    reconcile(config.genesis.hash, &rows, old, metadata.current_consensus_key.is_some() || metadata.recovery_owns_generation(), || {
        let active = active.ok_or_else(|| invalid("finish generation recovery before adding another activation"))?;
        let tip = DbHeadersSelectedTipStore::new(active.clone()).get()?.hash;
        let header = DbHeadersStore::new(active.clone(), CachePolicy::Empty, CachePolicy::Empty).get_header(tip)?;
        if header.hash != tip || kaspa_consensus_core::hashing::header::hash(&header) != tip {
            return Err(invalid("selected header does not match its key"));
        }
        Ok(header.daa_score)
    })
}

impl MultiConsensusManagementStore {
    /// Inspect an existing public directory before any holder, resync or
    /// writer. Repeated under the management lock by direct Factory callers.
    pub fn preflight_mainnet(meta: &Path, root: &Path, config: &Config, wal: Option<&Path>) -> StoreResult<()> {
        if !config.net.is_mainnet() {
            return Ok(());
        }
        let unavailable = |e: std::io::Error| StoreError::LocalResourceUnavailable(e.to_string());
        match fs::symlink_metadata(meta) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::check_empty_root(root),
            Err(err) => return Err(unavailable(err)),
            Ok(stat) if !stat.is_dir() => return Err(invalid("expected a local management directory")),
            // A crash after mkdir but before RocksDB initialization.
            Ok(_) if fs::read_dir(meta).map_err(unavailable)?.next().is_none() => return Self::check_empty_root(root),
            Ok(_) => {}
        }
        let db = gc2_recovery::read_local_with_wal(meta, wal).map_err(unavailable)?;
        let store = Self::open_existing(db);
        if store.disk_metadata()?.is_none() && store.entries.iterator().next().is_none() {
            return Self::check_empty_root(root);
        }
        let metadata = store.readable_metadata()?;
        store.validate_inventory_for_open(&metadata, metadata.version == LATEST_DB_VERSION)?;
        store.check_registered_directories(root)?;
        let active = metadata
            .current_consensus_key
            .map(|key| {
                let name = store.checked_entry(key)?.directory_name;
                super::startup::inspect_genesis(&root.join(name), wal, config)
            })
            .transpose()?;
        if active.is_none() && !metadata.recovery_owns_generation() {
            if metadata.staging_consensus_key.is_some() {
                return Err(invalid("no active generation for staging inventory"));
            }
            Self::check_empty_root(root)?;
        }
        pending(&metadata, config, active.as_ref())?;
        Ok(())
    }

    pub(super) fn record_mainnet_history(&self, history: Vec<u8>) -> StoreResult<()> {
        let mut metadata = self.writer_metadata()?;
        metadata.props.insert(KEY.to_vec(), history);
        self.persist_metadata(&metadata)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::Hash;

    fn row(at: u64) -> HistoryEntry {
        (at, Hash::from_u64_word(at + 1), Hash::from_u64_word(at + 2))
    }

    #[test]
    fn empty_management_directory_is_retryable_but_an_orphan_generation_is_not() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let meta = temp.path().join("meta");
        let root = temp.path().join("consensus");
        let config = Config::new(kaspa_consensus_core::config::params::mainnet_shipped_params());
        let inspect = || MultiConsensusManagementStore::preflight_mainnet(&meta, &root, &config, None);
        inspect().unwrap();
        assert!(!meta.exists());
        fs::create_dir(&meta).unwrap();
        inspect().unwrap();
        fs::create_dir_all(root.join("consensus-001")).unwrap();
        assert!(inspect().is_err());
        assert!(fs::read_dir(&meta).unwrap().next().is_none());
    }

    #[test]
    fn management_cold_reopen_preserves_the_original_history_and_archival_mode() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
            MultiConsensusManagementStore::new(db)
        };
        let genesis = Hash64::from_u64_word(7);
        let rows = [row(0), row(20)];
        let mut store = open();
        store.set_is_archival_node(true).unwrap();
        {
            let _generation = store.generation_guard();
            store.record_mainnet_history(encode(genesis, &rows)).unwrap();
        }
        drop(store);
        let store = open();
        let meta = store.readable_metadata().unwrap();
        assert!(meta.is_archival_node);
        let saved = meta.props.get(KEY).unwrap().as_slice();
        assert_eq!(reconcile(genesis, &rows, Some(saved), true, || unreachable!()).unwrap(), None);
        assert!(reconcile(genesis, &rows[..1], Some(saved), true, || unreachable!()).is_err());
    }

    #[test]
    fn restart_retains_each_prior_cut_and_rejects_retroactive_extensions() {
        let g = Hash64::from_u64_word(7);
        let rows = [row(0), row(20), row(40)];
        let fresh = reconcile(g, &rows[..2], None, false, || unreachable!()).unwrap().unwrap();
        let check = |list: &[HistoryEntry], tip| reconcile(g, list, Some(&fresh), true, || Ok(tip));
        assert_eq!(check(&rows[..2], 41).unwrap(), None);
        assert_eq!(check(&rows, 39).unwrap(), Some(encode(g, &rows)));
        assert!(check(&rows, 40).is_err());
        assert!(check(&rows, 41).is_err());
        assert!(check(&rows[..1], 10).is_err());
        assert!(check(&[row(0), row(19), row(20)], 10).is_err());
        for index in 0..2 {
            let mut changed = rows;
            changed[index].1 = Hash::default();
            assert!(check(&changed, 0).is_err());
            changed = rows;
            changed[index].2 = Hash::default();
            assert!(check(&changed, 0).is_err());
        }
        assert!(reconcile(Hash64::default(), &rows, Some(&fresh), true, || Ok(0)).is_err());
        assert!(reconcile(g, &rows, None, true, || Ok(0)).is_err());
        for len in 0..fresh.len() {
            assert!(reconcile(g, &rows, Some(&fresh[..len]), true, || Ok(0)).is_err());
        }
    }
}
