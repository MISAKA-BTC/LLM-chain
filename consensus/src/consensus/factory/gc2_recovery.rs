//! Startup-only import into a distinct managed generation. Persist intent,
//! verify the reopened native state, then commit VERIFIED and the pointer
//! together. Nothing here writes a holder journal or accepts a peer proof.
use super::*;
use crate::model::stores::{
    gc2_bootstrap::{
        freshness,
        recovery::progress::{Recorder, Stage},
        recovery::{Generation, configured},
    },
    gc2_certificates::DbGc2CertificateArchive,
    gc2_ledger::DbGc2LedgerStore,
};
use kaspa_consensus_core::{BlockHash, palw_gc2::profile::Gc2Profile, palw_native_resource_v1::NativeCoverageV1};
use kaspa_utils::storage_budget::{self, StorageCategory, StorageReservation};
use std::io;

pub(super) const PENDING: &[u8] = b"gc2/recovery/pending/v1";
pub(super) const CHECKING: &[u8] = b"gc2/recovery/checking/v1";
pub(super) const DISCARD: &[u8] = b"gc2/recovery/discard/v1";
pub(super) const VERIFIED: &[u8] = b"gc2/recovery/verified/v1";
pub(super) const RETIRING: &[u8] = b"gc2/recovery/retiring/v1";
fn hold(why: impl std::fmt::Display) -> NativeCoverageV1 {
    NativeCoverageV1::unsupported::<Generation>("GC2 checkpoint recovery", &why.to_string())
}

pub(super) struct Import {
    generation: Arc<Generation>,
    checking: bool,
    profile: Gc2Profile,
    pub entry: ConsensusEntry,
    prior: Option<ConsensusEntry>,
    reservation: Option<StorageReservation>,
    envelope: u64,
    path: PathBuf,
}

impl Drop for Import {
    fn drop(&mut self) {
        if let Some(budget) = storage_budget::global() {
            budget.unassign_path(&self.path);
            // On success the generation is now ActiveDb. On failure it
            // remains an actual on-disk cost until resumed or superseded.
            drop(self.reservation.take());
            budget.refresh_measurement();
        }
    }
}

fn mark(key: u64, pin: &str) -> Vec<u8> {
    let mut value = key.to_le_bytes().to_vec();
    value.extend_from_slice(pin.as_bytes());
    value
}

// The pin authenticates the inventory. RocksDB identity only distinguishes
// the local unpublished copy from an unrelated database at the same path.
// Before its first open an intent has only the 72-byte key and digest.
fn valid_pin(key: u64, token: &[u8]) -> bool {
    token.len() == 72 && token[..8] == key.to_le_bytes() && token[8..].iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}
fn valid_intent(key: u64, token: &[u8]) -> bool {
    (72..=200).contains(&token.len()) && valid_pin(key, &token[..72])
}
fn bind(db: &DB, token: &[u8]) -> ConsensusCreationResult<Vec<u8>> {
    let id = db.get_db_identity().map_err(hold)?;
    if id.is_empty() || id.len() > 128 || !(72..=200).contains(&token.len()) {
        return Err(hold("invalid GC2 transfer database identity"));
    }
    let mut bound = token[..72].to_vec();
    bound.extend_from_slice(&id);
    if token.len() == 72 {
        let mut iter = db.raw_iterator();
        iter.seek_to_first();
        iter.status().map_err(hold)?;
        if iter.valid() {
            return Err(hold("GC2 unbound staging database is not empty"));
        }
    } else if token != bound.as_slice() {
        return Err(hold("GC2 transfer database identity changed"));
    }
    Ok(bound)
}

// Only the closed, fully re-read generation may have been normalized by
// Consensus::new. Never use a peer-supplied flag to repair a partial import.
fn checking(meta: &MultiConsensusMetadata) -> StoreResult<bool> {
    let Some(token) = meta.props.get(CHECKING) else { return Ok(false) };
    let key = meta.max_key_used;
    if meta.staging_consensus_key != Some(key)
        || meta.current_consensus_key.is_some_and(|active| active >= key)
        || meta.props.contains_key(RETIRING)
        || meta.props.get(PENDING) != Some(token)
        || !valid_intent(key, token)
        || token.len() == 72
    {
        return Err(StoreError::DataInconsistency("invalid GC2 recovery checking owner".into()));
    }
    Ok(true)
}

// Bind the single retired owner to the *published* key and digest. An
// arbitrary lower-numbered directory or a staging slot is not a GC permit.
fn retirement(key: u64, verified: &[u8], prior_id: &[u8]) -> Vec<u8> {
    let mut out = key.to_le_bytes().to_vec();
    out.extend_from_slice(verified);
    out.extend_from_slice(prior_id);
    out
}

pub(super) fn retired_owner(meta: &MultiConsensusMetadata) -> StoreResult<Option<u64>> {
    let Some(record) = meta.props.get(RETIRING) else { return Ok(None) };
    let bad = || StoreError::DataInconsistency("invalid GC2 generation retirement".into());
    let key = u64::from_le_bytes(record.get(..8).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
    let active = meta.current_consensus_key.ok_or_else(bad)?;
    let verified = meta.props.get(VERIFIED).ok_or_else(bad)?;
    if key >= active
        || active != meta.max_key_used
        || meta.staging_consensus_key.is_some()
        || meta.props.contains_key(PENDING)
        || meta.props.contains_key(CHECKING)
        || !valid_intent(active, verified)
        || verified.len() <= 72
        || !record[8..].starts_with(verified)
        || !(1..=128).contains(&(record.len() - 8 - verified.len()))
        || record[8 + verified.len()..] == verified[72..]
    {
        return Err(bad());
    }
    Ok(Some(key))
}

fn read_incumbent(dir: &std::path::Path) -> ConsensusCreationResult<Arc<DB>> {
    let db = read_local(dir)?;
    if db.get_pinned([DatabaseStorePrefixes::Gc2MarketSafetyStopV1 as u8]).map_err(hold)?.is_some() {
        return Err(hold("prior market safety stop remains in force"));
    }
    Ok(db)
}

fn read_local(dir: &std::path::Path) -> ConsensusCreationResult<Arc<DB>> {
    if !fs::symlink_metadata(dir).map_err(hold)?.is_dir() {
        return Err(hold("prior GC2 directory unavailable"));
    }
    let guard = kaspa_utils::fd_budget::acquire_guard(32).map_err(hold)?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(32);
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, dir, false).map_err(hold)?;
    Ok(Arc::new(DB::new(inner, guard)))
}

// PENDING and DISCARD remain durable until directory removal and fsync.
// Validate the intact DB before renaming. If a crash tears down half its
// files, the next attempt only needs to finish the already detached copy.
fn discard_copy(
    root: &std::path::Path,
    entry: &ConsensusEntry,
    token: &[u8],
    detached: bool,
    mut authorize: impl FnMut() -> ConsensusCreationResult<()>,
) -> ConsensusCreationResult<()> {
    use sha2::{Digest, Sha256};
    let original = root.join(&entry.directory_name);
    let trash = root.join(format!(".gc2-discard-{}", faster_hex::hex_string(&Sha256::digest(token))));
    let dir = |p: &std::path::Path| match fs::symlink_metadata(p) {
        Ok(info) if info.is_dir() => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(hold("invalid GC2 discard path")),
    };
    let live = dir(&original)?;
    let pending = dir(&trash)?;
    if pending && (!detached || live) {
        return Err(hold("GC2 discard path collision"));
    }
    if live {
        if token.len() == 72 && fs::read_dir(&original).map_err(hold)?.next().is_none() {
            authorize()?;
            fs::remove_dir(&original).map_err(hold)?;
            return fs::File::open(root).and_then(|dir| dir.sync_all()).map_err(hold);
        }
        let staged = read_incumbent(&original)?;
        bind(&staged, token)?;
        drop(staged);
        authorize()?;
        fs::rename(&original, &trash).map_err(hold)?;
        fs::File::open(root).and_then(|dir| dir.sync_all()).map_err(hold)?;
    }
    if live || pending {
        fs::remove_dir_all(&trash).map_err(hold)?;
    }
    fs::File::open(root).and_then(|dir| dir.sync_all()).map_err(hold)
}

// Retire exactly the DB whose heads and certificate archive were opened
// before the switch. Reuse the same durable rename protocol as DISCARD.
// The full active identity is part of RETIRING, not a directory-name hint.
fn retire_copy(
    root: &std::path::Path,
    active: &DB,
    prior: &ConsensusEntry,
    meta: &MultiConsensusMetadata,
) -> ConsensusCreationResult<()> {
    if retired_owner(meta).map_err(hold)? != Some(prior.key)
        || prior.directory_name != ConsensusEntry::from_key(prior.key).directory_name
    {
        return Err(hold("GC2 prior generation owner differs"));
    }
    let verified = meta.props.get(VERIFIED).ok_or_else(|| hold("GC2 retirement lost publication"))?;
    bind(active, verified)?;
    let record = meta.props.get(RETIRING).ok_or_else(|| hold("GC2 retirement owner missing"))?;
    let mut prior_token = prior.key.to_le_bytes().to_vec();
    prior_token.extend_from_slice(&verified[8..72]);
    prior_token.extend_from_slice(&record[8 + verified.len()..]);
    discard_copy(root, prior, &prior_token, true, || Ok(()))
}

impl MultiConsensusManagementStore {
    fn recovery_batch(&mut self, metadata: &MultiConsensusMetadata, entry: Option<&ConsensusEntry>) -> StoreResult<()> {
        let mut batch = WriteBatch::default();
        if let Some(entry) = entry {
            self.entries
                .write_many_without_cache(BatchDbWriter::new(&mut batch), &mut std::iter::once((entry.key.into(), entry.clone())))?;
        }
        let key: Vec<u8> = DatabaseStorePrefixes::MultiConsensusMetadata.into();
        batch.put(key, bincode::serialize(metadata)?);
        self.write_generation_batch(batch)
    }

    fn named(&self, key: u64) -> ConsensusCreationResult<ConsensusEntry> {
        let entry = self.entries.read(key.into()).map_err(hold)?;
        if entry.key != key || entry.directory_name != ConsensusEntry::from_key(key).directory_name {
            return Err(hold("GC2 generation directory identity changed"));
        }
        Ok(entry)
    }
}

impl Factory {
    pub(super) fn recheck_verified_owner(&self, key: u64, db: &DB) -> ConsensusCreationResult<()> {
        let meta = self.management_store.read().metadata.read().map_err(hold)?;
        let token = meta.props.get(VERIFIED).ok_or_else(|| hold("missing GC2 published owner"))?;
        if meta.current_consensus_key != Some(key) || !valid_intent(key, token) || token.len() <= 72 {
            return Err(hold("GC2 published owner changed during open"));
        }
        bind(db, token)?;
        Ok(())
    }

    pub(super) fn recovery_import(&self) -> ConsensusCreationResult<Option<Import>> {
        let mut store = self.management_store.write();
        let mut meta = store.metadata.read().map_err(hold)?;
        checking(&meta).map_err(hold)?;
        if let Some(discard) = meta.props.get(DISCARD)
            && (meta.props.get(PENDING) != Some(discard) || meta.props.contains_key(RETIRING))
        {
            return Err(hold("invalid GC2 discard intent"));
        }
        let params = &self.config.params;
        let Some((profile, generation)) = params.isolated_gc2_profile().and_then(|p| configured(p).map(|g| (p, g))) else {
            if meta.props.contains_key(PENDING) || meta.props.contains_key(VERIFIED) || meta.props.contains_key(RETIRING) {
                return Err(hold("reopen with the independently adopted GC2 generation"));
            }
            return Ok(None);
        };
        generation.check_config(params, profile).map_err(hold)?;
        generation.check_destination(&self.db_root_dir).map_err(hold)?;
        freshness::ready(params, true).map_err(hold)?;
        if self.config.is_archival || self.wal_dir.is_some() {
            return Err(hold("GC2 portable import requires pruning and generation-local WAL"));
        }
        // A fresh independently pinned adoption can supersede only an
        // unverified, unopened local transfer. Never reuse its rows.
        if let Some(active) = meta.current_consensus_key
            && self.open_generations.lock().get(&active).is_some_and(|r| r.strong_count() != 0)
        {
            return Err(hold("GC2 active generation still has live owners"));
        }
        if let Some(token) = meta.props.get(VERIFIED) {
            let key = meta.current_consensus_key.ok_or_else(|| hold("GC2 VERIFIED without active generation"))?;
            if !valid_intent(key, token) || token.len() <= 72 {
                return Err(hold("GC2 VERIFIED record lacks the active database identity"));
            }
            let active = store.named(key)?;
            let current = read_local(&self.db_root_dir.join(&active.directory_name))?;
            bind(&current, token)?;
        }
        // A power loss after VERIFIED but before retirement may outlive
        // the old adoption. Require a fresh independent adoption above, but
        // do not require *starting* the node under the expired one first.
        if let Some(key) = retired_owner(&meta).map_err(hold)? {
            let active = meta.current_consensus_key.ok_or_else(|| hold("lost GC2 active generation"))?;
            let active_entry = store.named(active)?;
            let retired = store.named(key)?;
            if self.open_generations.lock().get(&key).is_some_and(|r| r.strong_count() != 0) {
                return Err(hold("retired GC2 generation still has live owners"));
            }
            let mut count = 0;
            for row in store.entries.iterator() {
                let (k, entry) = row.map_err(hold)?;
                if k.as_ref() != entry.key.to_le_bytes() || (entry.key != key && entry.key != active) {
                    return Err(hold("unrelated generation in GC2 retirement inventory"));
                }
                count += 1;
            }
            if count != 2 {
                return Err(hold("incomplete GC2 retirement inventory"));
            }
            let current = read_incumbent(&self.db_root_dir.join(&active_entry.directory_name))?;
            let publication = DbGc2LedgerStore::new(current.clone())
                .virtual_record()
                .map_err(hold)?
                .ok_or_else(|| hold("missing GC2 publication during retirement"))?;
            let state = CachedDbItem::<Arc<crate::model::stores::virtual_state::VirtualState>>::new(
                current.clone(),
                DatabaseStorePrefixes::VirtualState.into(),
            )
            .read()
            .map_err(hold)?;
            publication.check_view(profile, &state).map_err(hold)?;
            generation.check_destination(&self.db_root_dir).map_err(hold)?;
            freshness::ready(params, true).map_err(hold)?;
            retire_copy(&self.db_root_dir, &current, &retired, &meta)?;
            drop(current);
            store.finish_generation_removal(key, meta).map_err(hold)?;
            meta = store.metadata.read().map_err(hold)?;
        }
        if let Some(token) = meta.props.get(PENDING) {
            let key = meta.staging_consensus_key.ok_or_else(|| hold("recovery intent without staging owner"))?;
            if key != meta.max_key_used
                || meta.current_consensus_key.is_some_and(|active| active >= key)
                || !valid_intent(key, token)
                || self.open_generations.lock().get(&key).is_some_and(|r| r.strong_count() != 0)
            {
                return Err(hold("inconsistent or live GC2 recovery intent"));
            }
            let detached = meta.props.contains_key(DISCARD);
            if detached || !token.starts_with(&mark(key, &generation.pin)) {
                let abandoned = store.named(key)?;
                let token = token.clone();
                discard_copy(&self.db_root_dir, &abandoned, &token, detached, || {
                    generation.check_destination(&self.db_root_dir).map_err(hold)?;
                    freshness::ready(params, true).map_err(hold)?;
                    if !detached {
                        meta.props.insert(DISCARD.to_vec(), token.clone());
                        store.recovery_batch(&meta, None).map_err(hold)?;
                    }
                    Ok(())
                })?;
                meta.props.remove(DISCARD);
                meta.props.remove(CHECKING);
                meta.props.remove(PENDING);
                store.finish_generation_removal(key, meta).map_err(hold)?;
                meta = store.metadata.read().map_err(hold)?;
            }
        }
        let prior = meta.current_consensus_key.map(|key| store.named(key)).transpose()?;
        if let Some(active) = &prior
            && meta.props.get(VERIFIED).is_some_and(|token| token.starts_with(&mark(active.key, &generation.pin)))
        {
            if meta.props.contains_key(PENDING) {
                return Err(hold("another recovery is pending"));
            }
            return Ok(None);
        }
        for item in store.entries.iterator() {
            let (key, row) = item.map_err(hold)?;
            if key.as_ref() != row.key.to_le_bytes()
                || (Some(row.key) != meta.current_consensus_key && Some(row.key) != meta.staging_consensus_key)
            {
                return Err(hold("reopen the current generation before staging a third GC2 copy"));
            }
        }
        let (entry, new) = match meta.staging_consensus_key {
            Some(key)
                if key == meta.max_key_used
                    && Some(key) != meta.current_consensus_key
                    && meta.props.get(PENDING).is_some_and(|v| v.starts_with(&mark(key, &generation.pin))) =>
            {
                (store.named(key)?, false)
            }
            None if !meta.props.contains_key(PENDING) => {
                let key = meta.max_key_used.checked_add(1).ok_or_else(|| hold("GC2 generation counter overflow"))?;
                (ConsensusEntry::from_key(key), true)
            }
            _ => return Err(hold("another staged generation exists, refusing to reuse or reset it")),
        };
        let path = self.db_root_dir.join(&entry.directory_name);
        match fs::symlink_metadata(&path) {
            Ok(info) if !new && info.is_dir() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound && (new || meta.props.get(PENDING).is_some_and(|v| v.len() == 72)) => (),
            _ => return Err(hold("GC2 staging path collision or missing bound transfer database")),
        }
        // Charge a full generation plus WAL and table-compaction space.
        let needed =
            generation.bytes.checked_mul(3).and_then(|n| n.checked_add(256 << 20)).ok_or_else(|| hold("GC2 size overflow"))?;
        let mut import = Import {
            generation,
            checking: checking(&meta).map_err(hold)?,
            profile,
            entry,
            prior,
            reservation: None,
            envelope: needed,
            path,
        };
        // An interrupted generation was discovered during startup under
        // ActiveDb. Reclassify it before taking the staging envelope. The
        // storage manager charges max(actual, reserved) in this category.
        if let Some(budget) = storage_budget::global() {
            budget.assign_path(import.path.clone(), StorageCategory::StagingDb);
            budget.refresh_measurement();
            import.reservation = Some(budget.reserve(StorageCategory::StagingDb, needed).map_err(hold)?);
        }
        let allocated = if new { 0 } else { storage_budget::disk_usage(&import.path) };
        if allocated > needed {
            return Err(hold("partial GC2 generation exceeds its reserved envelope"));
        }
        let remaining = staging_headroom(needed, allocated);
        if storage_budget::volume_free_bytes(&self.db_root_dir).is_none_or(|free| free.saturating_sub(12u64 << 30) < remaining) {
            return Err(hold("GC2 disk reserve unavailable"));
        }
        if new {
            meta.max_key_used = import.entry.key;
            meta.staging_consensus_key = Some(import.entry.key);
            meta.props.insert(PENDING.to_vec(), mark(import.entry.key, &import.generation.pin));
            store.recovery_batch(&meta, Some(&import.entry)).map_err(hold)?;
        }
        Ok(Some(import))
    }
}

fn staging_headroom(needed: u64, allocated: u64) -> u64 {
    // Even a fully copied generation needs WAL and recovery workspace.
    needed.saturating_sub(allocated).max(256 << 20)
}

impl Import {
    // The live usage monitor need not be running yet during startup. Scan
    // before crossing a durable boundary, never via a reclaim callback
    // under the generation-management lock.
    fn measured(&self, factory: &Factory) -> io::Result<()> {
        if let Some(budget) = storage_budget::global() {
            budget.refresh_measurement();
            let view = budget.snapshot();
            if !view.usage_known
                || view.physical_free.is_none()
                || view.headroom < budget.config().safety_margin_bytes
                || view.scanned[StorageCategory::StagingDb.index()] > self.envelope
            {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 generation exceeds available storage budget"));
            }
        } else if storage_budget::disk_usage(&self.path) > self.envelope {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 generation exceeds staging envelope"));
        }
        self.check(factory)
    }
    fn check(&self, factory: &Factory) -> io::Result<()> {
        freshness::ready(&factory.config.params, true)?;
        if storage_budget::global().is_some_and(|b| b.is_paused())
            || storage_budget::volume_free_bytes(&self.path).is_none_or(|free| free < (12u64 << 30))
        {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 staging disk pressure"));
        }
        Ok(())
    }

    pub(super) fn read(&self, factory: &Factory, db: &Arc<DB>, progress: &mut Recorder<'_>) -> ConsensusCreationResult<()> {
        {
            let mut store = factory.management_store.write();
            let mut meta = store.metadata.read().map_err(hold)?;
            let token = meta.props.get(PENDING).ok_or_else(|| hold("lost GC2 recovery intent"))?;
            if meta.props.contains_key(DISCARD)
                || !token.starts_with(&mark(self.entry.key, &self.generation.pin))
                || meta.staging_consensus_key != Some(self.entry.key)
                || meta.max_key_used != self.entry.key
                || meta.current_consensus_key != self.prior.as_ref().map(|p| p.key)
                || self.checking != checking(&meta).map_err(hold)?
            {
                return Err(hold("GC2 staging owner changed before transfer"));
            }
            let bound = bind(db, token)?;
            if token.len() == 72 {
                db.flush_wal(true).map_err(hold)?;
                fs::File::open(&self.path).and_then(|dir| dir.sync_all()).map_err(hold)?;
                fs::File::open(&factory.db_root_dir).and_then(|dir| dir.sync_all()).map_err(hold)?;
                meta.props.insert(PENDING.to_vec(), bound);
                self.check(factory).map_err(hold)?;
                store.recovery_batch(&meta, None).map_err(hold)?;
            }
        }
        let mut last = std::time::Instant::now();
        self.generation
            .restore(db, self.checking, progress, || {
                if last.elapsed() >= std::time::Duration::from_secs(30) {
                    self.measured(factory)?;
                    last = std::time::Instant::now();
                }
                self.check(factory)
            })
            .map_err(hold)?;
        db.flush_wal(true).map_err(hold)
    }

    pub(super) fn reopened(&self, factory: &Factory, db: &Arc<DB>) -> ConsensusCreationResult<()> {
        self.measured(factory).map_err(hold)?;
        self.generation.verify_inventory(db, self.profile, || self.check(factory)).map_err(hold)?;
        self.generation.verify(db, &factory.config.params, self.profile).map_err(hold)?;
        let mut store = factory.management_store.write();
        let mut meta = store.metadata.read().map_err(hold)?;
        if meta.props.contains_key(DISCARD)
            || checking(&meta).map_err(hold)? != self.checking
            || meta.current_consensus_key != self.prior.as_ref().map(|p| p.key)
        {
            return Err(hold("GC2 generation changed during transfer"));
        }
        let intent = meta.props.get(PENDING).ok_or_else(|| hold("missing GC2 staging owner"))?;
        if !intent.starts_with(&mark(self.entry.key, &self.generation.pin)) || intent.len() == 72 {
            return Err(hold("GC2 staging owner changed after reopen"));
        }
        let bound = bind(db, intent)?;
        meta.props.insert(CHECKING.to_vec(), bound);
        checking(&meta).map_err(hold)?;
        self.check(factory).map_err(hold)?;
        store.recovery_batch(&meta, None).map_err(hold)
    }

    fn prior_heads(&self, factory: &Factory, db: &Arc<DB>) -> ConsensusCreationResult<Option<((BlockHash, BlockHash), Vec<u8>)>> {
        let Some(entry) = &self.prior else { return Ok(None) };
        let dir = factory.db_root_dir.join(&entry.directory_name);
        let old = read_incumbent(&dir)?;
        let prior_id = old.get_db_identity().map_err(hold)?;
        if prior_id.is_empty() || prior_id.len() > 128 || prior_id == db.get_db_identity().map_err(hold)? {
            return Err(hold("missing or duplicate GC2 generation identity"));
        }
        if let Some(token) = factory.management_store.read().metadata.read().map_err(hold)?.props.get(VERIFIED) {
            bind(&old, token)?;
        }
        let previous = DbGc2LedgerStore::new(old.clone()).virtual_record().map_err(hold)?;
        let prior_virtual = CachedDbItem::<Arc<crate::model::stores::virtual_state::VirtualState>>::new(
            old.clone(),
            DatabaseStorePrefixes::VirtualState.into(),
        )
        .read()
        .map_err(hold)?;
        let meta = crate::model::stores::pruning_meta::PruningMetaStores::new(old.clone(), CachePolicy::Empty);
        let prior_session = meta.import_session().map_err(hold)?;
        if prior_session.active.is_some()
            || prior_session.utxos_started
            || prior_session.utxos_imported
            || !meta.try_pruning_utxoset_stable_flag().map_err(hold)?
            || !meta.try_is_anticone_fully_synced().map_err(hold)?
        {
            return Err(hold("prior generation has an unfinished import"));
        }
        let heads = if let Some(previous) = previous {
            previous.check_view(self.profile, &prior_virtual).map_err(hold)?;
            (previous.ledger_tip, previous.confirmed_head().ok_or_else(|| hold("prior confirmed head missing"))?)
        } else {
            if factory.management_store.read().metadata.read().map_err(hold)?.props.contains_key(VERIFIED) {
                return Err(hold("a previously published GC2 recovery lost its ledger sidecar"));
            }
            let origin = crate::model::stores::gc2_bootstrap::recovery::previous_import(
                &old,
                &factory.config.params,
                self.profile,
                &prior_virtual,
                &meta,
            )
            .map_err(hold)?;
            (origin, origin)
        };
        let next = DbGc2CertificateArchive::new(db.clone());
        DbGc2CertificateArchive::new(old)
            .for_each(self.profile, |id, source, frame| {
                if next.get(self.profile, id)?.is_none_or(|new| new.original_block() != source || new.bytes() != frame) {
                    return Err(StoreError::DataInconsistency("GC2 recovery loses a local certificate".into()));
                }
                Ok(())
            })
            .map_err(hold)?;
        Ok(Some((heads, prior_id)))
    }

    pub(super) fn commit(&self, factory: &Factory, db: &Arc<DB>, consensus: &Consensus, progress: &mut Recorder<'_>) -> ConsensusCreationResult<()> {
        progress.stage(Stage::CheckingHistory);
        let previous = self.prior_heads(factory, db)?;
        if !consensus.db_has_history {
            return Err(hold("GC2 recovery has no history"));
        }
        // Imported generations cannot borrow materials from the incumbent.
        // A later local reopen can instead replenish through ordinary IBD.
        let (version, _, _) = consensus.checked_sink_generation_v1().map_err(hold)?;
        progress.stage(Stage::CheckingMaterials);
        consensus.require_materials(version).map_err(hold)?;
        progress.stage(Stage::CheckingExecution);
        super::gc2_execution::check(consensus).map_err(hold)?;
        consensus.virtual_processor.verify_recovery_v1(self.profile, self.generation.block(), previous.as_ref().map(|v|v.0), None).map_err(hold)?;
        // Initialization and migrations must not have replaced the observed
        // roots between the physical scan and the checked publication.
        self.generation.verify(db, &factory.config.params, self.profile).map_err(hold)?;
        db.flush_wal(true).map_err(hold)?;
        fs::File::open(&self.path).and_then(|dir| dir.sync_all()).map_err(hold)?;
        fs::File::open(&factory.db_root_dir).and_then(|dir| dir.sync_all()).map_err(hold)?;
        self.measured(factory).map_err(hold)?;
        progress.stage(Stage::Switching);
        let mut store = factory.management_store.write();
        let mut meta = store.metadata.read().map_err(hold)?;
        let token = mark(self.entry.key, &self.generation.pin);
        if meta.props.contains_key(DISCARD)
            || !checking(&meta).map_err(hold)?
            || meta.staging_consensus_key != Some(self.entry.key)
            || !meta.props.get(PENDING).is_some_and(|intent| intent.starts_with(&token))
            || meta.current_consensus_key != self.prior.as_ref().map(|p| p.key)
        {
            return Err(hold("GC2 generation changed before VERIFIED publication"));
        }
        let bound = bind(db, meta.props.get(PENDING).ok_or_else(|| hold("GC2 publication lost its staging owner"))?)?;
        meta.props.remove(CHECKING);
        meta.props.remove(PENDING);
        if let Some(prior) = &self.prior {
            let (_, id) = previous.ok_or_else(|| hold("GC2 prior identity missing"))?;
            meta.props.insert(RETIRING.to_vec(), retirement(prior.key, &bound, &id));
        }
        meta.props.insert(VERIFIED.to_vec(), bound);
        meta.current_consensus_key = meta.staging_consensus_key.take();
        retired_owner(&meta).map_err(hold)?;
        self.check(factory).map_err(hold)?;
        store.recovery_batch(&meta, None).map_err(hold)?;
        if let Some(prior) = &self.prior {
            progress.stage(Stage::Retiring);
            self.generation.check_destination(&factory.db_root_dir).map_err(hold)?;
            freshness::ready(&factory.config.params, true).map_err(hold)?;
            if factory.open_generations.lock().get(&prior.key).is_some_and(|r| r.strong_count() != 0) {
                return Err(hold("GC2 retired generation is still owned"));
            }
            retire_copy(&factory.db_root_dir, db, prior, &meta)?;
            store.finish_generation_removal(prior.key, meta).map_err(hold)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abandoned_generation_requires_a_durable_owner_even_after_partial_removal() {
        use sha2::{Digest, Sha256};
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let staged = ConsensusEntry::from_key(12);
        let dir = root.path().join(&staged.directory_name);
        let db = kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(dir.clone()).build().unwrap();
        let token = bind(&db, &mark(12, &"ab".repeat(32))).unwrap();
        db.put([1], [1]).unwrap();
        drop(db);
        assert!(discard_copy(root.path(), &staged, &token, false, || Err(hold("sync failure"))).is_err());
        assert!(dir.is_dir());
        let trash = root.path().join(format!(".gc2-discard-{}", faster_hex::hex_string(&Sha256::digest(&token))));
        fs::create_dir(&trash).unwrap();
        assert!(discard_copy(root.path(), &staged, &token, true, || Ok(())).is_err());
        fs::remove_dir(&trash).unwrap();
        fs::rename(&dir, &trash).unwrap();
        fs::remove_file(trash.join("CURRENT")).unwrap();
        assert!(discard_copy(root.path(), &staged, &token, false, || Ok(())).is_err());
        assert!(trash.is_dir());
        discard_copy(root.path(), &staged, &token, true, || panic!("already detached")).unwrap();
        assert!(!trash.exists());
        discard_copy(root.path(), &staged, &token, true, || panic!("already removed")).unwrap();
    }

    #[test]
    fn recovery_binds_only_an_empty_copy_and_rechecks_database_identity() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let open = |name: &str| {
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(root.path().join(name)).build().unwrap()
        };
        let pin = mark(4, &"ac".repeat(32));
        let staging = open("stage");
        let bound = bind(&staging, &pin).unwrap();
        assert!(valid_intent(4, &bound));
        assert!(!valid_intent(5, &bound));
        assert!(!valid_intent(4, &bound[..71]));
        assert!(!valid_pin(4, &bound));
        staging.put([1], [2]).unwrap();
        assert!(bind(&staging, &pin).is_err());
        drop(staging);
        let reopened = open("stage");
        assert_eq!(bind(&reopened, &bound).unwrap(), bound);
        assert!(bind(&open("replacement"), &bound).is_err());
    }
    #[test]
    fn switched_generation_never_retires_a_replacement_or_uses_a_foreign_active_db() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let root = tmp.path();
        let open = |name: &str| {
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(root.join(name)).build().unwrap()
        };
        let prior = ConsensusEntry::from_key(6);
        let dir = root.join(&prior.directory_name);
        let old = open(&prior.directory_name);
        let id = old.get_db_identity().unwrap();
        drop(old);
        let active = open("consensus-007");
        let token = bind(&active, &mark(7, &"ab".repeat(32))).unwrap();
        let mut meta = MultiConsensusMetadata::default();
        meta.max_key_used = 7;
        meta.current_consensus_key = Some(7);
        meta.props.insert(RETIRING.to_vec(), retirement(6, &token, &id));
        meta.props.insert(VERIFIED.to_vec(), token);
        let saved = root.join("saved");
        fs::rename(&dir, &saved).unwrap();
        drop(open(&prior.directory_name));
        assert!(retire_copy(root, &active, &prior, &meta).is_err());
        assert!(dir.join("CURRENT").exists());
        fs::rename(&dir, root.join("replacement")).unwrap();
        fs::rename(&saved, &dir).unwrap();
        assert!(retire_copy(root, &open("other"), &prior, &meta).is_err());
        assert!(dir.join("CURRENT").exists());
        retire_copy(root, &active, &prior, &meta).unwrap();
        assert!(!dir.exists());
        retire_copy(root, &active, &prior, &meta).unwrap();
        assert!(root.join("replacement/CURRENT").exists());
    }

    #[test]
    fn retirement_requires_the_previous_key_and_exact_verified_publication() {
        let mut meta = MultiConsensusMetadata::default();
        meta.max_key_used = 9;
        meta.current_consensus_key = Some(9);
        let mut token = mark(9, &"ab".repeat(32));
        token.extend_from_slice(b"active");
        meta.props.insert(RETIRING.to_vec(), retirement(8, &token, b"prior"));
        assert!(retired_owner(&meta).is_err());
        meta.props.insert(VERIFIED.to_vec(), token.clone());
        assert_eq!(retired_owner(&meta).unwrap(), Some(8));
        meta.staging_consensus_key = Some(10);
        assert!(retired_owner(&meta).is_err());
        meta.staging_consensus_key = None;
        for record in [retirement(9, &token, b"prior"), retirement(8, &mark(9, &"cd".repeat(32)), b"prior"),
            retirement(8, &token, b""), retirement(8, &token, b"active"), retirement(8, &token, &[1;129]), vec![0; 4]] {
            meta.props.insert(RETIRING.to_vec(), record);
            assert!(retired_owner(&meta).is_err());
        }
    }

    #[test]
    fn resumed_pages_are_charged_once_and_keep_reopen_space() {
        let target = 3u64 << 30;
        assert_eq!(staging_headroom(target, 0), target);
        assert_eq!(staging_headroom(target, 1 << 30), 2 << 30);
        assert_eq!(staging_headroom(target, target), 256 << 20);
        assert_eq!(staging_headroom(target, u64::MAX), 256 << 20);
    }
    #[test]
    fn recovery_intent_survives_restart_and_cannot_use_ordinary_commit() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            let db = kaspa_database::prelude::ConnBuilder::default()
                .with_files_limit(16)
                .with_db_path(root.path().join("management"))
                .build()
                .unwrap();
            MultiConsensusManagementStore::new(db)
        };
        let mut store = open();
        let ConsensusEntryType::New(active) = store.active_consensus_entry().unwrap() else { panic!() };
        store.save_new_active_consensus(active.clone()).unwrap();
        let staged = ConsensusEntry::from_key(active.key + 1);
        let token = mark(staged.key, &"ab".repeat(32));
        let mut meta = store.metadata.read().unwrap();
        meta.max_key_used = staged.key;
        meta.staging_consensus_key = Some(staged.key);
        meta.props.insert(PENDING.to_vec(), token.clone());
        store.recovery_batch(&meta, Some(&staged)).unwrap();
        drop(store);
        let mut store = open();
        assert!(store.commit_staging_consensus().is_err());
        assert!(store.cancel_staging_consensus().is_err());
        assert_eq!(store.active_consensus_dir_name().unwrap(), Some(active.directory_name));
        let mut meta = store.metadata.read().unwrap();
        assert!(!checking(&meta).unwrap());
        meta.props.insert(CHECKING.to_vec(), mark(active.key, &"ab".repeat(32)));
        assert!(checking(&meta).is_err());
        meta.props.insert(CHECKING.to_vec(), token.clone());
        assert!(checking(&meta).is_err());
        let mut bound = token.clone();
        bound.extend_from_slice(b"db-identity");
        meta.props.insert(PENDING.to_vec(), bound.clone());
        meta.props.insert(CHECKING.to_vec(), bound.clone());
        store.recovery_batch(&meta, None).unwrap();
        drop(store);
        let mut store = open();
        let mut meta = store.metadata.read().unwrap();
        assert!(checking(&meta).unwrap());
        assert!(store.cancel_staging_consensus().is_err());
        assert_eq!(meta.props.remove(PENDING), Some(bound.clone()));
        assert!(checking(&meta).is_err());
        meta.props.remove(CHECKING);
        assert_ne!(token, mark(active.key, &"ab".repeat(32)));
        assert_ne!(token, mark(staged.key, &"ac".repeat(32)));
        let token = bound;
        meta.props.insert(VERIFIED.to_vec(), token.clone());
        meta.props.insert(RETIRING.to_vec(), retirement(active.key, &token, b"prior"));
        meta.current_consensus_key = meta.staging_consensus_key.take();
        store.recovery_batch(&meta, None).unwrap();
        drop(store);
        let mut store = open();
        assert!(store.new_staging_consensus_entry().is_err());
        assert!(store.save_new_active_consensus(ConsensusEntry::from_key(staged.key + 1)).is_err());
        let meta = store.metadata.read().unwrap();
        assert_eq!(store.active_consensus_dir_name().unwrap(), Some(staged.directory_name));
        assert_eq!(meta.props.get(VERIFIED), Some(&token));
        assert!(!meta.props.contains_key(PENDING));
        assert!(!checking(&meta).unwrap());
        assert_eq!(retired_owner(&meta).unwrap(), Some(active.key));
        assert!(store.finish_generation_removal(staged.key, meta.clone()).is_err());
        store.finish_generation_removal(active.key, meta).unwrap();
        drop(store);
        let store = open();
        let meta = store.metadata.read().unwrap();
        assert_eq!(retired_owner(&meta).unwrap(), None);
        assert_eq!(meta.current_consensus_key, Some(staged.key));
        assert!(store.named(active.key).is_err());
        assert_eq!(meta.staging_consensus_key, None);
    }
}
