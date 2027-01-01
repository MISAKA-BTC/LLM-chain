//! Portable import stages a distinct generation. A pinned local archive
//! must instead verify its existing owner in place. Both recheck native
//! history before committing VERIFIED and publishing any writer.
use super::*;
use crate::model::stores::{
    gc2_bootstrap::{
        freshness, trust,
        recovery::progress::{Recorder, Stage},
        recovery::availability::{self, Wait},
        recovery::{Generation, configured},
    },
    gc2_certificates::DbGc2CertificateArchive,
    gc2_ledger::DbGc2LedgerStore,
};
use kaspa_consensus_core::{BlockHash, palw_gc2::profile::Gc2Profile, palw_native_resource_v1::NativeCoverageV1};
use kaspa_utils::storage_budget::{self, LocalVolumeHold, StorageCategory, StorageReservation, VolumeMargin};
use std::io;

mod archive;
mod inspection;
pub(crate) use inspection::inspecting_stopped_gc2_owner;
pub(super) use inspection::Reopen;
pub(super) const ARCHIVE: &[u8] = b"gc2/recovery/local-archive/v1";
pub(super) const PENDING: &[u8] = b"gc2/recovery/pending/v1";
pub(super) const CHECKING: &[u8] = b"gc2/recovery/checking/v1";
pub(super) const DISCARD: &[u8] = b"gc2/recovery/discard/v1";
pub(super) const VERIFIED: &[u8] = b"gc2/recovery/verified/v1";
pub(super) const RETIRING: &[u8] = b"gc2/recovery/retiring/v1";
fn hold(why: impl std::fmt::Display) -> NativeCoverageV1 {
    NativeCoverageV1::unsupported::<Generation>("GC2 checkpoint recovery", &why.to_string())
}

pub(super) struct Import {
    archive: Option<archive::Archive>,
    generation: Arc<Generation>,
    checking: bool,
    pub(super) allow_create: bool,
    profile: Gc2Profile,
    pub entry: ConsensusEntry,
    prior: Option<ConsensusEntry>,
    reservation: Option<StorageReservation>,
    local: Option<LocalVolumeHold>,
    envelope: u64,
    path: PathBuf,
}

impl Drop for Import {
    fn drop(&mut self) {
        if self.archive.is_some() { return; } // Never charged to StagingDb.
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
fn bind_checked(db: &DB, token: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = |why: &'static str| io::Error::new(io::ErrorKind::InvalidData, why);
    let id = db.get_db_identity().map_err(availability::database)?;
    if id.is_empty() || id.len() > 128 || !(72..=200).contains(&token.len()) {
        return Err(invalid("invalid GC2 transfer database identity"));
    }
    let mut bound = token[..72].to_vec();
    bound.extend_from_slice(&id);
    if token.len() == 72 {
        let mut iter = db.raw_iterator();
        iter.seek_to_first();
        iter.status().map_err(availability::database)?;
        if iter.valid() {
            return Err(invalid("GC2 unbound staging database is not empty"));
        }
    } else if token != bound.as_slice() {
        return Err(invalid("GC2 transfer database identity changed"));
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

// Before upgrading an interrupted transfer, require its original owners
// and a usable local adoption. Do not resume or discard any pages here.
pub(super) fn preflight_upgrade(
    meta: &MultiConsensusMetadata, active: Option<&DB>, config: &Config,
    root: &std::path::Path, external_wal: bool,
) -> io::Result<()> {
    checking(meta).map_err(availability::completed)?;
    retired_owner(meta).map_err(availability::completed)?;
    if meta.props.get(DISCARD).is_some_and(|record| {
        meta.props.get(PENDING) != Some(record) || meta.props.contains_key(RETIRING)
    }) {
        return Err(invalid("invalid GC2 discard intent"));
    }
    if let Some(token) = meta.props.get(PENDING) {
        let key = meta.staging_consensus_key.ok_or_else(|| invalid("recovery intent without staging owner"))?;
        if key != meta.max_key_used || meta.current_consensus_key.is_some_and(|prior| prior >= key)
            || !valid_intent(key, token) {
            return Err(invalid("invalid GC2 pending generation"));
        }
    }
    if let Some(token) = meta.props.get(VERIFIED) {
        let key = meta.current_consensus_key.ok_or_else(|| invalid("missing verified GC2 owner"))?;
        if !valid_intent(key, token) || token.len() <= 72 {
            return Err(invalid("invalid verified GC2 generation"));
        }
        bind_checked(active.ok_or_else(|| invalid("missing active GC2 database"))?, token)?;
    }
    let (profile, generation) = config.params.isolated_gc2_profile()
        .and_then(|p| configured(p).map(|g| (p, g)))
        .ok_or_else(|| invalid("GC2 recovery requires independently adopted generation before upgrade"))?;
    if config.is_archival || external_wal || meta.props.contains_key(ARCHIVE) {
        return Err(invalid("GC2 portable import requires pruning and generation-local WAL"));
    }
    generation.check_config(&config.params, profile)?;
    generation.check_destination(root)?;
    freshness::ready(&config.params, true)
}

// The management writer rereads durable metadata and syncs the WAL
// before returning it. A failed sync can have committed either image.
// No change to another property, owner or version may be overwritten.
fn must_publish(
    observed: &MultiConsensusMetadata, before: &MultiConsensusMetadata, after: &MultiConsensusMetadata,
) -> io::Result<bool> {
    if observed == after {
        return Ok(false);
    }
    if observed == before {
        return Ok(true);
    }
    Err(availability::generation_changed("GC2 management owner changed during publication"))
}

// The synced VERIFIED image is necessary but not sufficient to open a
// writer. No prior owner may still be pending removal at the lease boundary.
fn require_writer_image(observed: &MultiConsensusMetadata, expected: &MultiConsensusMetadata) -> io::Result<()> {
    let identity = observed.current_consensus_key.zip(observed.props.get(VERIFIED));
    if observed != expected
        || !identity.is_some_and(|(key, token)| token.len() > 72 && valid_intent(key, token))
        || observed.staging_consensus_key.is_some()
        || [PENDING, RETIRING, CHECKING, DISCARD].iter().any(|name| observed.props.contains_key(*name))
    {
        return Err(availability::generation_changed("GC2 owner changed or unfinished before writer publication"));
    }
    Ok(())
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn read_incumbent(dir: &std::path::Path) -> io::Result<Arc<DB>> {
    check_incumbent(read_local(dir)?)
}

fn check_incumbent(db: Arc<DB>) -> io::Result<Arc<DB>> {
    if db.get_pinned([DatabaseStorePrefixes::Gc2MarketSafetyStopV1 as u8]).map_err(availability::database)?.is_some() {
        return Err(io::Error::other("prior market safety stop remains in force"));
    }
    Ok(db)
}

fn read_local(dir: &std::path::Path) -> io::Result<Arc<DB>> {
    read_local_with_wal(dir, None)
}

pub(super) fn read_local_with_wal(dir: &std::path::Path, wal: Option<&std::path::Path>) -> io::Result<Arc<DB>> {
    match fs::symlink_metadata(dir) {
        Ok(info) if info.is_dir() => (),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => return Err(invalid("prior GC2 directory unavailable")),
    }
    let guard = kaspa_utils::fd_budget::acquire_guard(32).map_err(|e| Wait::Storage.error(e))?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(32);
    options.create_if_missing(false);
    if let Some(base) = wal {
        // Match ConnBuilder's per-generation WAL path without creating it.
        let path = base.join(dir.file_name().ok_or_else(|| invalid("missing generation name"))?);
        if !fs::symlink_metadata(&path)?.is_dir() {
            return Err(invalid("invalid generation WAL directory"));
        }
        options.set_wal_dir(path);
    }
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, dir, false).map_err(availability::database)?;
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
    authorize: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    discard_bound(root, entry, token, detached, token.len() == 72, authorize, |path| {
        let staged = read_incumbent(path)?;
        bind_checked(&staged, token).map(|_| ())
    })
}

// Ordinary IBD has no recovery pin. The switch recorded the old DB's
// identity while its live handle was still held by ConsensusManager.
pub(super) fn discard_retired(
    root: &std::path::Path, entry: &ConsensusEntry, id: &[u8], wal: Option<&std::path::Path>,
) -> io::Result<()> {
    let mut record = super::retirement_key(entry.key);
    record.extend_from_slice(&entry.creation_timestamp.to_le_bytes());
    record.extend_from_slice(id);
    discard_bound(root, entry, &record, true, false, || Ok(()), |path| {
        let db = check_incumbent(read_local_with_wal(path, wal)?)?;
        if db.get_db_identity().map_err(availability::database)?.as_slice() != id {
            return Err(invalid("retired consensus directory was replaced"));
        }
        Ok(())
    })
}

fn discard_bound(
    root: &std::path::Path, entry: &ConsensusEntry, token: &[u8], detached: bool, allow_empty: bool,
    mut authorize: impl FnMut() -> io::Result<()>, check: impl FnOnce(&std::path::Path) -> io::Result<()>,
) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    let original = root.join(&entry.directory_name);
    let trash = root.join(format!(".gc2-discard-{}", faster_hex::hex_string(&Sha256::digest(token))));
    let dir = |p: &std::path::Path| match fs::symlink_metadata(p) {
        Ok(info) if info.is_dir() => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        _ => Err(invalid("invalid GC2 discard path")),
    };
    let live = dir(&original)?;
    let pending = dir(&trash)?;
    if pending && (!detached || live) {
        return Err(invalid("GC2 discard path collision"));
    }
    if live {
        if allow_empty && fs::read_dir(&original)?.next().transpose()?.is_none() {
            authorize()?;
            fs::remove_dir(&original)?;
            return fs::File::open(root).and_then(|dir| dir.sync_all());
        }
        check(&original)?;
        authorize()?;
        fs::rename(&original, &trash)?;
        fs::File::open(root).and_then(|dir| dir.sync_all())?;
    }
    if live || pending {
        fs::remove_dir_all(&trash)?;
    }
    fs::File::open(root).and_then(|dir| dir.sync_all())
}

// Retire exactly the DB whose heads and certificate archive were opened
// before the switch. Reuse the same durable rename protocol as DISCARD.
// The full active identity is part of RETIRING, not a directory-name hint.
fn retire_copy(
    root: &std::path::Path,
    active: &DB,
    prior: &ConsensusEntry,
    meta: &MultiConsensusMetadata,
) -> io::Result<()> {
    if retired_owner(meta).map_err(availability::completed)? != Some(prior.key)
        || prior.directory_name != ConsensusEntry::from_key(prior.key).directory_name
    {
        return Err(invalid("GC2 prior generation owner differs"));
    }
    let verified = meta.props.get(VERIFIED).ok_or_else(|| invalid("GC2 retirement lost publication"))?;
    bind_checked(active, verified)?;
    let record = meta.props.get(RETIRING).ok_or_else(|| invalid("GC2 retirement owner missing"))?;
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

    fn named(&self, key: u64) -> io::Result<ConsensusEntry> {
        self.checked_entry(key).map_err(availability::completed)
    }
}

impl Factory {
    pub(super) fn recheck_verified_owner(
        &self, key: u64, db: &Arc<DB>, progress: &mut Recorder<'_>,
    ) -> ConsensusCreationResult<Reopen> {
        progress.retry(|_| {
            let meta = self.management_store.read().writer_metadata().map_err(availability::completed)?;
            Reopen::begin(&self.config, db, key, meta)
        }).map_err(hold)
    }

    // The native replay runs without a management lock. The only mutation
    // allowed here is the checked trust head of this exact reopened owner.
    pub(super) fn finish_recovery_handoff(
        &self, key: u64, db: &Arc<DB>, consensus: &Consensus, generation: &Generation,
        reopen: &Reopen, progress: &mut Recorder<'_>,
    ) -> ConsensusCreationResult<()> {
        let params = &self.config.params;
        if trust::candidate(params).map_err(hold)?.is_none() { return Ok(()); }
        let before = self.management_store.read().writer_metadata().map_err(hold)?;
        reopen.confirm(&before, db).map_err(hold)?;
        let token = &before.props[VERIFIED];
        if before.current_consensus_key != Some(key) || !token.starts_with(&mark(key, &generation.pin))
            || archive::reopen(&before, db, &self.config).map_err(hold)? != reopen.archive_heads
            || reopen.archive_heads.is_some_and(|(tip, _)| tip != generation.block())
        {
            return Err(hold("GC2 owner or archived history changed during cold replay"));
        }
        let checked = trust::check_recovered_cut(params, consensus, progress).map_err(hold)?;
        let recheck_owner = || {
            let store = self.management_store.read();
            let _generation = store.generation_guard();
            let current = store.writer_metadata().map_err(availability::completed)?;
            reopen.confirm(&current, db)
        };
        let changed = trust::adopt(params, consensus, &before.props, progress, recheck_owner, |stage| {
            let mut store = self.management_store.write();
            let _generation = store.generation_guard();
            if store.writer_metadata().map_err(availability::completed)? != before {
                return Err(availability::generation_changed("owner changed during recovery review"));
            }
            bind_checked(db, token)?;
            let mut after = before.clone();
            stage(&mut after.props)?;
            if after == before {
                // A previously synced handoff needs only the remaining
                // filesystem steps. Do not renew its clock or rewrite HEAD.
                return Ok(());
            }
            store.recovery_batch(&after, None).map_err(availability::completed)?;
            if store.writer_metadata().map_err(availability::completed)? != after {
                return Err(availability::generation_changed("recovery handoff was not durably observed"));
            }
            Ok(())
        }).map_err(hold)?;
        if changed {
            return Err(hold("recovery committed, reopen the corrected issuer with the same operator pins"));
        }
        // Never repeat adoption or take a new selected cut after a wait.
        // A held reader may only reopen for inspection. Its original clock
        // cannot authorize a retry through the active writer path.
        self.publish_verified_writer(db, &before, progress, |props| {
            trust::stage(params, props, true, |_, _| Err(invalid("cannot advance a recovered origin")))?;
            checked.publish()
        }).map_err(hold)
    }

    // Both import and cold reopen must re-read the exact durable image on
    // each attempt. Drop both locks before the recorder waits for resources.
    fn publish_verified_writer(
        &self, db: &DB, expected: &MultiConsensusMetadata, progress: &mut Recorder<'_>,
        mut finish: impl FnMut(&mut HashMap<Vec<u8>, Vec<u8>>) -> io::Result<()>,
    ) -> io::Result<()> {
        progress.retry(|_| {
            let store = self.management_store.read();
            let _generation = store.generation_guard();
            let mut observed = store.writer_metadata().map_err(availability::completed)?;
            require_writer_image(&observed, expected)?;
            bind_checked(db, &observed.props[VERIFIED])?;
            finish(&mut observed.props)
        })
    }

    pub(super) fn recovery_import(&self, progress: &mut Recorder<'_>) -> ConsensusCreationResult<Option<Import>> {
        // Re-read the durable intent on every attempt. Neither a management
        // lock nor the previous staging reservation may cross a wait.
        progress.retry(|_| self.prepare_import()).map_err(hold)
    }

    fn prepare_import(&self) -> io::Result<Option<Import>> {
        let mut store = self.management_store.write();
        let _generation = store.generation_guard();
        let mut meta = store.writer_metadata().map_err(availability::completed)?;
        checking(&meta).map_err(availability::completed)?;
        if let Some(discard) = meta.props.get(DISCARD)
            && (meta.props.get(PENDING) != Some(discard) || meta.props.contains_key(RETIRING))
        {
            return Err(invalid("invalid GC2 discard intent"));
        }
        let params = &self.config.params;
        let Some((profile, generation)) = params.isolated_gc2_profile().and_then(|p| configured(p).map(|g| (p, g))) else {
            if meta.recovery_owns_generation() {
                return Err(io::Error::other("reopen with the independently adopted GC2 generation"));
            }
            return Ok(None);
        };
        generation.check_config(params, profile)?;
        // Check before opening a local owner and again before any mutation.
        if !trust::held_reader(params, &meta.props)? { freshness::ready(params, true)?; }
        generation.check_destination(&self.db_root_dir)?;
        if self.wal_dir.is_some() || (!self.config.is_archival && meta.props.contains_key(ARCHIVE)) {
            return Err(io::Error::other("GC2 recovery requires the original retention mode and generation-local WAL"));
        }
        // A fresh independently pinned adoption can supersede only an
        // unverified, unopened local transfer. Never reuse its rows.
        if let Some(active) = meta.current_consensus_key
            && self.generations.live.lock().get(&active).is_some_and(|r| r.strong_count() != 0)
        {
            return Err(io::Error::other("GC2 active generation still has live owners"));
        }
        if self.config.is_archival {
            return archive::prepare(self, &store, meta, profile, generation);
        }
        if let Some(token) = meta.props.get(VERIFIED) {
            let key = meta.current_consensus_key.ok_or_else(|| invalid("GC2 VERIFIED without active generation"))?;
            if !valid_intent(key, token) || token.len() <= 72 {
                return Err(invalid("GC2 VERIFIED record lacks the active database identity"));
            }
            let active = store.named(key)?;
            let current = read_local(&self.db_root_dir.join(&active.directory_name))?;
            bind_checked(&current, token)?;
            // Under a protection stop, only an already checked, unchanged
            // owner may reopen. No copy, discard, promotion or retirement.
            if meta.staging_consensus_key.is_none()
                && !meta.props.contains_key(PENDING)
                && !meta.props.contains_key(RETIRING)
                && !meta.props.contains_key(DISCARD)
                && !meta.props.contains_key(CHECKING)
                && token.starts_with(&mark(key, &generation.pin))
                && (trust::held_reader(params, &meta.props)? || trust::recovering(params)?)
            {
                return Ok(None);
            }
        }
        if trust::recovering(params)? {
            let finish = meta.props.contains_key(RETIRING) && meta.current_consensus_key.is_some_and(|key|
                meta.props.get(VERIFIED).is_some_and(|token| token.starts_with(&mark(key, &generation.pin))));
            if !trust::permit_successor(params, &meta.props, finish)? {
                return Err(invalid("cold recovery approval cannot import, discard or retire a generation"));
            }
        }
        freshness::ready(params, true)?;
        // A power loss after VERIFIED but before retirement may outlive
        // the old adoption. Require a fresh independent adoption above, but
        // do not require *starting* the node under the expired one first.
        if let Some(key) = retired_owner(&meta).map_err(availability::completed)? {
            let active = meta.current_consensus_key.ok_or_else(|| invalid("lost GC2 active generation"))?;
            let active_entry = store.named(active)?;
            let retired = store.named(key)?;
            if self.generations.live.lock().get(&key).is_some_and(|r| r.strong_count() != 0) {
                return Err(io::Error::other("retired GC2 generation still has live owners"));
            }
            let mut count = 0;
            for row in store.entries.iterator() {
                let (k, entry) = row.map_err(availability::iterator)?;
                if k.as_ref() != entry.key.to_le_bytes() || (entry.key != key && entry.key != active) {
                    return Err(invalid("unrelated generation in GC2 retirement inventory"));
                }
                count += 1;
            }
            if count != 2 {
                return Err(invalid("incomplete GC2 retirement inventory"));
            }
            let current = read_incumbent(&self.db_root_dir.join(&active_entry.directory_name))?;
            let publication = DbGc2LedgerStore::new(current.clone())
                .virtual_record()
                .map_err(availability::completed)?
                .ok_or_else(|| invalid("missing GC2 publication during retirement"))?;
            let state = CachedDbItem::<Arc<crate::model::stores::virtual_state::VirtualState>>::new(
                current.clone(),
                DatabaseStorePrefixes::VirtualState.into(),
            )
            .read()
            .map_err(availability::completed)?;
            publication.check_view(profile, &state).map_err(availability::completed)?;
            generation.check_destination(&self.db_root_dir)?;
            freshness::ready(params, true)?;
            trust::confirm_retirement(params, &meta.props)?;
            retire_copy(&self.db_root_dir, &current, &retired, &meta)?;
            drop(current);
            store.finish_generation_removal(key, meta).map_err(availability::completed)?;
            meta = store.writer_metadata().map_err(availability::completed)?;
        }
        if let Some(token) = meta.props.get(PENDING) {
            let key = meta.staging_consensus_key.ok_or_else(|| invalid("recovery intent without staging owner"))?;
            if key != meta.max_key_used
                || meta.current_consensus_key.is_some_and(|active| active >= key)
                || !valid_intent(key, token)
                || self.generations.live.lock().get(&key).is_some_and(|r| r.strong_count() != 0)
            {
                return Err(io::Error::other("inconsistent or live GC2 recovery intent"));
            }
            let detached = meta.props.contains_key(DISCARD);
            if detached || !token.starts_with(&mark(key, &generation.pin)) {
                let abandoned = store.named(key)?;
                let token = token.clone();
                discard_copy(&self.db_root_dir, &abandoned, &token, detached, || {
                    generation.check_destination(&self.db_root_dir)?;
                    freshness::ready(params, true)?;
                    if !detached {
                        meta.props.insert(DISCARD.to_vec(), token.clone());
                        store.recovery_batch(&meta, None).map_err(availability::completed)?;
                    }
                    Ok(())
                })?;
                meta.props.remove(DISCARD);
                meta.props.remove(CHECKING);
                meta.props.remove(PENDING);
                store.finish_generation_removal(key, meta).map_err(availability::completed)?;
                meta = store.writer_metadata().map_err(availability::completed)?;
            }
        }
        let prior = meta.current_consensus_key.map(|key| store.named(key)).transpose()?;
        if let Some(active) = &prior
            && meta.props.get(VERIFIED).is_some_and(|token| token.starts_with(&mark(active.key, &generation.pin)))
        {
            if meta.props.contains_key(PENDING) {
                return Err(io::Error::other("another recovery is pending"));
            }
            return Ok(None);
        }
        for item in store.entries.iterator() {
            let (key, row) = item.map_err(availability::iterator)?;
            if key.as_ref() != row.key.to_le_bytes()
                || (Some(row.key) != meta.current_consensus_key && Some(row.key) != meta.staging_consensus_key)
            {
                return Err(io::Error::other("reopen the current generation before staging a third GC2 copy"));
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
                let key = meta.max_key_used.checked_add(1).ok_or_else(|| invalid("GC2 generation counter overflow"))?;
                (ConsensusEntry::from_key(key), true)
            }
            _ => return Err(io::Error::other("another staged generation exists, refusing to reuse or reset it")),
        };
        let path = self.db_root_dir.join(&entry.directory_name);
        let exists = match fs::symlink_metadata(&path) {
            Ok(info) if !new && info.is_dir() => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound && (new || meta.props.get(PENDING).is_some_and(|v| v.len() == 72)) => false,
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => return Err(invalid("GC2 staging path collision or missing bound transfer database")),
        };
        // Charge a full generation plus WAL and table-compaction space.
        let needed =
            generation.bytes.checked_mul(3).and_then(|n| n.checked_add(256 << 20)).ok_or_else(|| invalid("GC2 size overflow"))?;
        let mut import = Import {
            archive: None,
            generation,
            checking: checking(&meta).map_err(availability::completed)?,
            allow_create: new || meta.props.get(PENDING).is_some_and(|v| v.len() == 72),
            profile,
            entry,
            prior,
            reservation: None,
            local: None,
            envelope: needed,
            path,
        };
        // An interrupted generation was discovered during startup under
        // ActiveDb. Reclassify it before taking the staging envelope. The
        // storage manager charges max(actual, reserved) in this category.
        if let Some(budget) = storage_budget::global() {
            budget.assign_path(import.path.clone(), StorageCategory::StagingDb);
            budget.refresh_measurement();
            let Ok(reservation) = budget.reserve(StorageCategory::StagingDb, needed) else {
                return Err(Wait::Storage.error("GC2 staging capacity unavailable"));
            };
            import.reservation = Some(reservation);
        }
        let allocated = if exists { staging_allocation(&import.path)? } else { 0 };
        if allocated > needed {
            return Err(Wait::Storage.error("partial GC2 generation exceeds its reserved envelope"));
        }
        let remaining = staging_headroom(needed, allocated);
        let directory = if exists { &import.path } else { &self.db_root_dir };
        if import.reservation.is_none() {
            import.local = Some(LocalVolumeHold::acquire(directory, remaining, STAGING_FLOOR).map_err(|e| Wait::Storage.error(e))?);
        } else if storage_budget::volume_free_bytes(directory).is_none_or(|free| !STAGING_FLOOR.fits(free, 0, remaining)) {
            return Err(Wait::Storage.error("GC2 staging capacity unavailable"));
        }
        if new {
            meta.max_key_used = import.entry.key;
            meta.staging_consensus_key = Some(import.entry.key);
            meta.props.insert(PENDING.to_vec(), mark(import.entry.key, &import.generation.pin));
            store.recovery_batch(&meta, Some(&import.entry)).map_err(availability::completed)?;
        }
        Ok(Some(import))
    }
}

const STAGING_FLOOR: VolumeMargin = VolumeMargin { minimum: 12u64 << 30, permille: 0 };

// A missing or partially scanned DB cannot stand in for a zero-byte prefix.
fn staging_allocation(path: &std::path::Path) -> io::Result<u64> {
    if !fs::symlink_metadata(path).map_err(|e| Wait::Storage.error(e))?.is_dir() {
        return Err(Wait::Storage.error("GC2 staging directory unavailable"));
    }
    let scan = storage_budget::StorageUsage::new(path.to_owned(), [], None);
    scan.refresh().map_err(|e| Wait::Storage.error(e))?;
    scan.measured_bytes().ok_or_else(|| Wait::Storage.error("incomplete GC2 staging scan"))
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
                || (self.archive.is_none() && view.scanned[StorageCategory::StagingDb.index()] > self.envelope)
            {
                return Err(Wait::Storage.error("GC2 generation exceeds available storage budget"));
            }
        } else if self.archive.is_none() {
            let allocated = staging_allocation(&self.path)?;
            if allocated > self.envelope {
                return Err(Wait::Storage.error("GC2 generation exceeds staging envelope"));
            }
            let hold = self.local.as_ref().ok_or_else(|| Wait::Storage.error("missing GC2 staging reservation"))?;
            hold.reconcile(&self.path, staging_headroom(self.envelope, allocated)).map_err(|e| Wait::Storage.error(e))?;
        }
        self.check(factory)
    }
    fn check(&self, factory: &Factory) -> io::Result<()> {
        freshness::ready(&factory.config.params, true)?;
        if storage_budget::global().is_some_and(|b| b.is_paused())
            || storage_budget::volume_free_bytes(&self.path).is_none_or(|free| free < STAGING_FLOOR.minimum)
        {
            return Err(Wait::Storage.error("GC2 staging disk pressure"));
        }
        Ok(())
    }

    // Retry never treats the same key alone as proof of ownership.
    fn confirm_owner(&self, factory: &Factory, db: &DB, _progress: &mut Recorder<'_>) -> io::Result<()> {
        let meta = factory.management_store.read().writer_metadata().map_err(availability::completed)?;
        if let Some(archive) = &self.archive {
            archive.confirm(&meta, db)?;
            return self.measured(factory);
        }
        let owned = !meta.props.contains_key(DISCARD)
            && meta.staging_consensus_key == Some(self.entry.key)
            && meta.max_key_used == self.entry.key
            && meta.current_consensus_key == self.prior.as_ref().map(|p| p.key)
            && checking(&meta).map_err(availability::completed)? == self.checking
            && meta.props.get(PENDING).is_some_and(|token| token.len() > 72
                && token.starts_with(&mark(self.entry.key, &self.generation.pin)));
        if !owned {
            return Err(availability::generation_changed("GC2 staging owner changed"));
        }
        bind_checked(db, &meta.props[PENDING])?;
        self.measured(factory)
    }

    pub(super) fn read(&self, factory: &Factory, db: &Arc<DB>, progress: &mut Recorder<'_>) -> ConsensusCreationResult<()> {
        if self.archive.is_some() {
            return progress.retry(|p| self.confirm_owner(factory, db, p)).map_err(hold);
        }
        progress.retry(|_| {
            let mut store = factory.management_store.write();
            let _generation = store.generation_guard();
            let mut meta = store.writer_metadata().map_err(availability::completed)?;
            let token = meta.props.get(PENDING).ok_or_else(|| availability::generation_changed("lost GC2 recovery intent"))?;
            if meta.props.contains_key(DISCARD)
                || !token.starts_with(&mark(self.entry.key, &self.generation.pin))
                || meta.staging_consensus_key != Some(self.entry.key)
                || meta.max_key_used != self.entry.key
                || meta.current_consensus_key != self.prior.as_ref().map(|p| p.key)
                || self.checking != checking(&meta).map_err(availability::completed)?
            {
                return Err(availability::generation_changed("GC2 staging owner changed before transfer"));
            }
            let bound = bind_checked(db, token)?;
            if token.len() == 72 {
                db.flush_wal(true).map_err(availability::database)?;
                fs::File::open(&self.path).and_then(|dir| dir.sync_all())?;
                fs::File::open(&factory.db_root_dir).and_then(|dir| dir.sync_all())?;
                meta.props.insert(PENDING.to_vec(), bound);
                self.check(factory)?;
                store.recovery_batch(&meta, None).map_err(availability::completed)?;
            }
            Ok(())
        }).map_err(hold)?;
        progress.retry(|progress| {
            self.confirm_owner(factory, db, progress)?;
            let mut last = std::time::Instant::now();
            self.generation.restore(db, self.checking, progress, |p| self.confirm_owner(factory, db, p), || {
                if last.elapsed() >= std::time::Duration::from_secs(30) {
                    self.measured(factory)?;
                    last = std::time::Instant::now();
                }
                self.check(factory)
            })?;
            db.flush_wal(true).map_err(availability::database)
        }).map_err(hold)
    }

    pub(super) fn reopened(&self, factory: &Factory, db: &Arc<DB>, progress: &mut Recorder<'_>) -> ConsensusCreationResult<()> {
        let mut prefix = Default::default();
        progress.retry(|progress| {
            self.confirm_owner(factory, db, progress)?;
            self.generation.verify_inventory(db, self.profile, &mut prefix, || self.check(factory))
        }).map_err(hold)?;
        progress.retry(|progress| {
            self.confirm_owner(factory, db, progress)?;
            self.generation.verify(db, &factory.config.params, self.profile)
        }).map_err(hold)?;
        if self.archive.is_some() {
            // No staging intent or journal normalization on the live archive.
            return progress.retry(|p| self.confirm_owner(factory, db, p)).map_err(hold);
        }
        // An ambiguous CHECKING write is idempotent only after the same
        // key, pin and physical DB identity have all been re-read.
        let mut wrote = false;
        progress.retry(|_| {
            let mut store = factory.management_store.write();
            let _generation = store.generation_guard();
            let mut meta = store.writer_metadata().map_err(availability::completed)?;
            let is_checking = checking(&meta).map_err(availability::completed)?;
            if meta.props.contains_key(DISCARD)
                || (is_checking != self.checking && !(wrote && is_checking))
                || meta.current_consensus_key != self.prior.as_ref().map(|p| p.key)
                || meta.staging_consensus_key != Some(self.entry.key)
                || meta.max_key_used != self.entry.key
                || !meta.props.get(PENDING).is_some_and(|intent| intent.len() > 72
                    && intent.starts_with(&mark(self.entry.key, &self.generation.pin)))
            {
                return Err(availability::generation_changed("GC2 generation changed during transfer"));
            }
            let bound = bind_checked(db, &meta.props[PENDING])?;
            self.check(factory)?;
            if !is_checking {
                meta.props.insert(CHECKING.to_vec(), bound);
                checking(&meta).map_err(availability::completed)?;
                wrote = true;
                store.recovery_batch(&meta, None).map_err(availability::completed)?;
            }
            Ok(())
        }).map_err(hold)
    }

    fn prior_heads(&self, factory: &Factory, db: &Arc<DB>) -> io::Result<Option<((BlockHash, BlockHash), Vec<u8>)>> {
        let Some(entry) = &self.prior else { return Ok(None) };
        let dir = factory.db_root_dir.join(&entry.directory_name);
        let old = read_incumbent(&dir)?;
        let invalid = |message: &'static str| io::Error::new(io::ErrorKind::InvalidData, message);
        let prior_id = old.get_db_identity().map_err(availability::database)?;
        if prior_id.is_empty() || prior_id.len() > 128 || prior_id == db.get_db_identity().map_err(availability::database)? {
            return Err(invalid("missing or duplicate GC2 generation identity"));
        }
        if let Some(token) = factory.management_store.read().writer_metadata().map_err(availability::completed)?.props.get(VERIFIED) {
            bind_checked(&old, token)?;
        }
        let previous = DbGc2LedgerStore::new(old.clone()).virtual_record().map_err(availability::completed)?;
        let prior_virtual = CachedDbItem::<Arc<crate::model::stores::virtual_state::VirtualState>>::new(
            old.clone(),
            DatabaseStorePrefixes::VirtualState.into(),
        )
        .read()
        .map_err(availability::completed)?;
        let meta = crate::model::stores::pruning_meta::PruningMetaStores::new(old.clone(), CachePolicy::Empty);
        let prior_session = meta.import_session().map_err(availability::completed)?;
        if prior_session.active.is_some()
            || prior_session.utxos_started
            || prior_session.utxos_imported
            || !meta.try_pruning_utxoset_stable_flag().map_err(availability::completed)?
            || !meta.try_is_anticone_fully_synced().map_err(availability::completed)?
        {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "prior generation has an unfinished import"));
        }
        let heads = if let Some(previous) = previous {
            previous.check_view(self.profile, &prior_virtual).map_err(availability::completed)?;
            (previous.ledger_tip, previous.confirmed_head().ok_or_else(|| invalid("prior confirmed head missing"))?)
        } else {
            if factory.management_store.read().writer_metadata().map_err(availability::completed)?.props.contains_key(VERIFIED) {
                return Err(invalid("a previously published GC2 recovery lost its ledger sidecar"));
            }
            let origin = crate::model::stores::gc2_bootstrap::recovery::previous_import(
                &old,
                &factory.config.params,
                self.profile,
                &prior_virtual,
                &meta,
            )?;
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
            .map_err(availability::completed)?;
        Ok(Some((heads, prior_id)))
    }

    pub(super) fn commit(&self, factory: &Factory, db: &Arc<DB>, consensus: &Consensus, progress: &mut Recorder<'_>) -> ConsensusCreationResult<()> {
        progress.stage(Stage::CheckingHistory);
        let previous = progress.retry(|_| self.prior_heads(factory, db)).map_err(hold)?;
        if !consensus.db_has_history {
            let error = invalid("GC2 recovery has no history");
            progress.note_error(&error);
            return Err(hold(error));
        }
        // Imported generations cannot borrow materials from the incumbent.
        // A later local reopen can instead replenish through ordinary IBD.
        let anchor = trust::candidate(&factory.config.params).map_err(hold)?;
        let import_epoch = anchor.map(|_| progress.retry(|_| {
            consensus.gc2_import_observation_v1().map(|(session, _, _)| session.epoch)
        })).transpose().map_err(hold)?;
        let (version, material_tip, _) = progress.retry(|_| consensus.checked_sink_io_v1()).map_err(hold)?;
        progress.stage(Stage::CheckingMaterials);
        progress.retry(|_| consensus.require_recovery_materials(version).map_err(availability::completed_io)).map_err(hold)?;
        progress.stage(Stage::CheckingExecution);
        progress.retry(|_| super::gc2_execution::check(consensus)).map_err(hold)?;
        progress.stage(Stage::CheckingHistory);
        let heads = previous.as_ref().map(|v| v.0).or_else(|| self.archive.as_ref().and_then(|a| a.previous));
        progress.retry(|_| consensus.virtual_processor.verify_recovery_v1(
            self.profile, self.generation.block(), heads, None,
        ).map_err(availability::completed_io)).map_err(hold)?;
        progress.stage(Stage::CheckingRoots);
        // Initialization and migrations must not have replaced the observed
        // roots between the physical scan and the checked publication.
        progress.retry(|_| self.generation.verify(db, &factory.config.params, self.profile)).map_err(hold)?;
        progress.retry(|_| {
            db.flush_wal(true).map_err(availability::database)?;
            fs::File::open(&self.path)?.sync_all()?;
            fs::File::open(&factory.db_root_dir)?.sync_all()?;
            self.measured(factory)
        }).map_err(hold)?;
        if let Some(anchor) = anchor {
            let row = DbGc2LedgerStore::new(db.clone()).virtual_record().map_err(hold)?
                .ok_or_else(||hold("missing verified confirmation index"))?;
            let confirmed = row.confirmed_head().ok_or_else(||hold("unconfirmed protection point"))?;
            if !consensus.virtual_processor.gc2_recovery_ancestor_v3(anchor.block, confirmed).map_err(hold)? {
                return Err(hold("bootstrap origin outside confirmed history"));
            }
        }
        let checked = trust::check_recovered_cut(&factory.config.params, consensus, progress).map_err(hold)?;
        // Materials, execution and history may each have waited on a
        // different resource. Never switch on a later successful view.
        if let Some(epoch) = import_epoch {
            checked.confirm_material_source(version, material_tip, epoch).map_err(hold)?;
        }
        progress.stage(Stage::Switching);
        // Bind both images before the first write. If the sync result is
        // ambiguous, reread the complete management image under the lock
        // before retrying or accepting an already durable publication.
        let (before, after) = progress.retry(|_| {
            let management = &factory.management_store;
            let store = management.read();
            let before = store.writer_metadata().map_err(availability::completed)?;
            let mut after = before.clone();
            let bound = if let Some(archive) = &self.archive {
                if archive::reopen(&before, db, &factory.config)? != archive.previous {
                    return Err(availability::generation_changed("GC2 archived history changed before publication"));
                }
                let bound = archive.confirm(&before, db)?;
                after.props.insert(ARCHIVE.to_vec(), archive.record(db, self.generation.block())?);
                bound
            } else {
                if before.props.contains_key(DISCARD)
                    || !checking(&before).map_err(availability::completed)?
                    || before.staging_consensus_key != Some(self.entry.key)
                    || !before.props.get(PENDING).is_some_and(|intent| intent.starts_with(&mark(self.entry.key, &self.generation.pin)))
                    || before.current_consensus_key != self.prior.as_ref().map(|p| p.key)
                {
                    return Err(availability::generation_changed("GC2 generation changed before VERIFIED publication"));
                }
                after.props.remove(CHECKING);
                after.props.remove(PENDING);
                after.current_consensus_key = after.staging_consensus_key.take();
                bind_checked(db, &before.props[PENDING])?
            };
            if let Some(prior) = &self.prior {
                let (_, id) = previous.as_ref().ok_or_else(|| invalid("GC2 prior identity missing"))?;
                after.props.insert(RETIRING.to_vec(), retirement(prior.key, &bound, id));
            }
            let mut held = Some(store);
            trust::stage(&factory.config.params, &mut after.props, false, |prior, next| {
                // A protected update may span many history slices. Never
                // keep the management lock across the walk or stage the
                // next issuer against a changed predecessor afterwards.
                drop(held.take());
                let accepted = consensus.virtual_processor.gc2_recovery_ancestor_v3(prior, next)?;
                checked.confirm()?;
                let current = management.read();
                if current.writer_metadata().map_err(availability::completed)? != before {
                    return Err(availability::generation_changed("GC2 owner changed during protected history review"));
                }
                held = Some(current);
                Ok(accepted)
            })?;
            after.props.insert(VERIFIED.to_vec(), bound);
            trust::record_successor(&factory.config.params, &before.props, &mut after.props)?;
            retired_owner(&after).map_err(availability::completed)?;
            Ok((before, after))
        }).map_err(hold)?;
        progress.retry(|_| {
            let mut store = factory.management_store.write();
            let _generation = store.generation_guard();
            let observed = store.writer_metadata().map_err(availability::completed)?;
            let publish = must_publish(&observed, &before, &after)?;
            bind_checked(db, &after.props[VERIFIED])?;
            self.check(factory)?;
            checked.confirm()?;
            if publish {
                store.recovery_batch(&after, None).map_err(availability::completed)?;
            }
            checked.confirm()
        }).map_err(hold)?;
        let mut retired = after.clone();
        if let Some(prior) = &self.prior {
            progress.stage(Stage::Retiring);
            retired.props.remove(RETIRING);
            retired.props.remove(&retirement_key(prior.key));
            progress.retry(|_| {
                let mut store = factory.management_store.write();
                let _generation = store.generation_guard();
                let observed = store.writer_metadata().map_err(availability::completed)?;
                let remove = must_publish(&observed, &after, &retired)?;
                bind_checked(db, &after.props[VERIFIED])?;
                self.generation.check_destination(&factory.db_root_dir)?;
                freshness::ready(&factory.config.params, true)?;
                checked.confirm()?;
                if !remove {
                    return Ok(());
                }
                if factory.generations.live.lock().get(&prior.key).is_some_and(|r| r.strong_count() != 0) {
                    return Err(io::Error::other("GC2 retired generation is still owned"));
                }
                retire_copy(&factory.db_root_dir, db, prior, &observed)?;
                store.finish_generation_removal(prior.key, observed).map_err(availability::completed)
            }).map_err(hold)?;
        }
        // Both an ambiguous management write and a failed retirement may
        // leave the new DB selected. Neither can expose its signing lease.
        factory.publish_verified_writer(db, &retired, progress, |_| {
            self.generation.check_destination(&factory.db_root_dir)?;
            freshness::ready(&factory.config.params, true)?;
            checked.publish()
        }).map_err(hold)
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
        let token = bind_checked(&db, &mark(12, &"ab".repeat(32))).unwrap();
        db.put([1], [1]).unwrap();
        drop(db);
        assert!(discard_copy(root.path(), &staged, &token, false, || Err(io::Error::other("sync failure"))).is_err());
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
        let bound = bind_checked(&staging, &pin).unwrap();
        assert!(valid_intent(4, &bound));
        assert!(!valid_intent(5, &bound));
        assert!(!valid_intent(4, &bound[..71]));
        assert!(!valid_pin(4, &bound));
        staging.put([1], [2]).unwrap();
        assert!(bind_checked(&staging, &pin).is_err());
        drop(staging);
        let reopened = open("stage");
        assert_eq!(bind_checked(&reopened, &bound).unwrap(), bound);
        assert!(bind_checked(&open("replacement"), &bound).is_err());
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
        let token = bind_checked(&active, &mark(7, &"ab".repeat(32))).unwrap();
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
    fn cold_publication_after_resource_refusal_rebinds_the_same_db_and_durable_originals() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let factory = super::super::g14_orphan_dir_tests::cleanup_factory(temp.path());
        let open = |name: &str| {
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join(name)).build().unwrap()
        };
        let db = open("active");
        let expected = {
            let mut store = factory.management_store.write();
            let ConsensusEntryType::New(active) = store.active_consensus_entry().unwrap() else { panic!() };
            let token = bind_checked(&db, &mark(active.key, &"ab".repeat(32))).unwrap();
            store.save_new_active_consensus(active).unwrap();
            let mut meta = store.writer_metadata().unwrap();
            meta.props.insert(VERIFIED.to_vec(), token);
            meta.props.insert(b"original".to_vec(), vec![1]);
            store.recovery_batch(&meta, None).unwrap();
            meta
        };
        // An unconfigured test recorder returns each refusal directly,
        // so we can change the durable image between attempts without sleep.
        let mut progress = Recorder::start(&factory.db_root_dir, &factory.config.params);
        let refusal = factory.publish_verified_writer(&db, &expected, &mut progress, |props| {
            assert!(factory.management_store.try_write().is_none());
            assert_eq!(props.get(b"original".as_slice()), Some(&vec![1]));
            Err(Wait::Memory.error("selected row"))
        });
        assert_eq!(Wait::classify(&refusal.unwrap_err()), Some(Wait::Memory));
        assert!(factory.management_store.try_write().is_some());
        drop(db);
        let reopened = open("active");
        let mut read = false;
        factory.publish_verified_writer(&reopened, &expected, &mut progress, |_| {
            read = true;
            Ok(())
        }).unwrap();
        assert!(read);
        let rejected = |_: &mut HashMap<Vec<u8>, Vec<u8>>| -> io::Result<()> { panic!("different owner reached publication") };
        assert!(factory.publish_verified_writer(&open("other"), &expected, &mut progress, rejected).is_err());
        let mut changed = expected.clone();
        changed.props.insert(b"original".to_vec(), vec![2]);
        factory.management_store.write().recovery_batch(&changed, None).unwrap();
        let error = factory.publish_verified_writer(&reopened, &expected, &mut progress, rejected).unwrap_err();
        assert_eq!(Wait::classify(&error), None);
    }

    #[test]
    fn writer_publication_waits_for_retirement_and_the_exact_reopened_management_image() {
        let mut ready = MultiConsensusMetadata::default();
        ready.current_consensus_key = Some(7);
        ready.props.insert(VERIFIED.to_vec(), mark(7, &"ab".repeat(32)));
        assert!(require_writer_image(&ready, &ready).is_err());
        ready.props.get_mut(VERIFIED).unwrap().extend_from_slice(b"reopened");
        require_writer_image(&ready, &ready).unwrap();
        for key in [RETIRING, CHECKING, DISCARD, PENDING] {
            let mut dirty = ready.clone();
            dirty.props.insert(key.to_vec(), vec![1]);
            assert!(require_writer_image(&dirty, &dirty).is_err());
        }
        let mut other = ready.clone();
        other.staging_consensus_key = Some(8);
        assert!(require_writer_image(&other, &other).is_err());
        other.staging_consensus_key = None;
        other.props.get_mut(VERIFIED).unwrap().push(0);
        assert!(require_writer_image(&other, &ready).is_err());
        other.props.remove(VERIFIED);
        assert!(require_writer_image(&other, &other).is_err());
    }

    #[test]
    fn ambiguous_switch_retries_only_the_exact_prior_image_and_recognizes_the_synced_result() {
        let mut old = MultiConsensusMetadata::default();
        old.max_key_used = 9;
        old.current_consensus_key = Some(8);
        old.staging_consensus_key = Some(9);
        let mut token = mark(9, &"ab".repeat(32));
        token.extend_from_slice(b"active");
        old.props.insert(PENDING.to_vec(), token.clone());
        old.props.insert(CHECKING.to_vec(), token.clone());
        let mut new = old.clone();
        new.current_consensus_key = new.staging_consensus_key.take();
        new.props.remove(PENDING);
        new.props.remove(CHECKING);
        new.props.insert(RETIRING.to_vec(), retirement(8, &token, b"prior"));
        new.props.insert(VERIFIED.to_vec(), token.clone());
        assert!(must_publish(&old, &old, &new).unwrap());
        assert!(!must_publish(&new, &old, &new).unwrap());
        let mut replaced = old.clone();
        replaced.props.get_mut(PENDING).unwrap().push(0);
        let mut other = new.clone();
        other.props.insert(RETIRING.to_vec(), retirement(8, &token, b"other"));
        let mut moved = old.clone();
        moved.max_key_used = 10;
        for state in [replaced, other, moved] {
            let error = must_publish(&state, &old, &new).unwrap_err();
            assert_eq!(Wait::classify(&error), None);
            assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&error),
                kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        }
        let mut clean = new.clone();
        clean.props.remove(RETIRING);
        assert!(must_publish(&new, &new, &clean).unwrap());
        assert!(!must_publish(&clean, &new, &clean).unwrap());
        assert!(must_publish(&old, &new, &clean).is_err());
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
    fn staging_scan_requires_a_directory_and_does_not_credit_duplicate_links() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let path = root.path().join("staging");
        assert!(staging_allocation(&path).is_err());
        fs::create_dir(&path).unwrap();
        assert_eq!(staging_allocation(&path).unwrap(), 0);
        let page = path.join("first");
        fs::write(&page, [5u8; 8192]).unwrap();
        assert!(staging_allocation(&page).is_err());
        #[cfg(unix)]
        fs::hard_link(&page, path.join("alias")).unwrap();
        assert_eq!(staging_allocation(&path).unwrap(), storage_budget::allocated_bytes(&fs::metadata(page).unwrap()));
        assert!(STAGING_FLOOR.fits((12u64 << 30) + 1, 0, 1));
        assert!(!STAGING_FLOOR.fits(12u64 << 30, 0, 1));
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
