//! Local bootstrap policy. No entry in RELEASES is synthesized from the
//! inventory, peers, management votes or a supplied profile.
use super::{Gc2Profile, Hash64, Params, invalid, unavailable};
use kaspa_consensus_core::{
    palw_gc2::court_v3::notice::VerifiedNotice,
    pq_accounts::trust_anchor::{DAY_MS, Decision, ManifestV1, Release},
};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) mod export;
mod idle;
pub use idle::{Observation, Watch, watch};

mod issuer;
mod mounted;
mod persistence;
mod review;
mod selection;
pub(crate) use review::{adopt, check_published_prefix, check_recovered_cut, permit_successor, record_successor, recovering, retained_notice_anchor};
use kaspa_consensus_core::pq_accounts::trust_anchor::companion;
const CUSTODY: &[u8] = b"gc2/t13/trust/custody/v1";
const BOUND_CUSTODY: &[u8] = b"gc2/t13/trust/custody/v2";
const OBSERVED: &[u8] = b"gc2/t13/trust/utc/v1";
const HEALTHY: &str = companion::MARKER;
pub(crate) const HEAD: &[u8] = b"gc2/t13/trust/head/v1";

fn release(params: &Params) -> io::Result<Option<Release>> {
    kaspa_consensus_core::pq_accounts::trust_anchor::checked_release(params.net, params.genesis.hash)
}

/// The separately pinned operator inventory names an immutable Borsh
/// file and an existing local evidence directory, outside the chain DB.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    pub(super) manifest: PathBuf,
    operator_digest: Hash64,
    pub(super) evidence: PathBuf,
    #[serde(default)]
    pub(super) recovery_review: Option<review::Request>,
    /// Explicit prior handoffs, oldest first. These do not authorize the
    /// current request or replace any part of the current release.
    #[serde(default)]
    pub(super) recovery_history: Vec<review::Request>,
    /// Optional read-only mount for untrusted, retained notice envelopes.
    #[serde(default)]
    pub(super) notice_archive: Option<PathBuf>,
}

fn read(path: &Path) -> io::Result<ManifestV1> {
    if !path.is_absolute() || !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("expected a regular absolute bootstrap manifest"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(2049).read_to_end(&mut bytes)?;
    ManifestV1::decode(&bytes)
}

enum Inventory {
    Notice,
    Distribution,
    Maintenance,
    Review,
}

#[derive(Debug)]
struct Clock {
    high_water: u64,
    last_check: Option<Instant>,
    authenticated: Option<u64>,
    distribution_ok: bool,
    candidate: Option<Hash64>,
    // A failed save cannot lose the exact rejected distribution when
    // the channel subsequently advances. Retry under the original owner.
    pending_conflicts: Vec<ManifestV1>,
    retry_status: Option<persistence::conflict::RetryStatus>,
}

#[derive(Debug)]
pub(super) struct Guard {
    pub(super) manifest: ManifestV1,
    release: Release,
    // Different from the reader only during a stopped, independently
    // approved predecessor replay under a corrected distribution.
    corrected: Option<(Release, File)>,
    operator: Hash64,
    source: PathBuf,
    #[cfg(unix)]
    evidence_owner: File,
    evidence: PathBuf,
    clock: Mutex<Clock>,
    held: AtomicBool,
    // Irreversible for this process. A rejected selected view revokes
    // both writers without asserting that a stopped marker was persisted.
    writer_withdrawn: AtomicBool,
    review: Option<review::Request>,
    archived: Option<review::Archive>,
    history: Vec<review::Archive>,
    // Only set on the stopped reader between the two custody renames.
    interrupted_destination: Option<PathBuf>,
    review_progress: Mutex<review::Progress>,
    inbox: Option<mounted::Inbox>,
    retained: mounted::Inbox,
    companion: Mutex<Option<issuer::Publication>>,
    selection: selection::Owner<crate::pipeline::virtual_processor::VirtualStateProcessor>,
    // The first owner seen on cold open may be the direct predecessor.
    // Only the checked installation can supersede this observation.
    observed_issuer: std::sync::OnceLock<(File, ManifestV1)>,
    // Only a local management batch or its checked replay can pin a staged successor.
    pending_issuer: std::sync::OnceLock<File>,
    // Independent open: preserve identity after dropping the publication lock.
    retained_issuer: std::sync::OnceLock<File>,
    live_marker: std::sync::OnceLock<File>,
    custody_loss: AtomicBool,
    // Exclude the brief live-to-stopped marker rename from idle inspection.
    // Never hold this over signer drain or incident writes.
    stopping: Mutex<()>,
    published: AtomicBool,
    writers: RwLock<()>,
}

pub(super) fn check_input(
    params: &Params,
    input: Option<&Input>,
    profile: Gc2Profile,
    post_activation: bool,
) -> io::Result<Option<Arc<Guard>>> {
    let Some(release) = release(params)? else {
        return if input.is_none() { Ok(None) } else { Err(invalid("no approved bootstrap contract for this network")) };
    };
    let input = input.ok_or_else(|| unavailable("missing independently pinned bootstrap manifest"))?;
    if !post_activation || release.params != params.consensus_params_id() || profile.manifest().genesis != release.genesis {
        return Err(invalid("bootstrap checkpoint requires its exact staged profile"));
    }
    let history = review::load_history(input, profile, release)?;
    if let Some(prior) = input.interrupted_reader()? {
        if profile.public_activation_id().is_some() || review::stopped_predecessor(&prior, release)?.is_none() {
            return Err(invalid("only a stopped isolated predecessor may resume a custody move"));
        }
        let mut old = check_input(params, Some(&prior), profile, post_activation)?
            .ok_or_else(|| invalid("missing stopped recovery owner"))?;
        let guard = Arc::get_mut(&mut old).ok_or_else(|| invalid("unexpected shared recovery owner"))?;
        if guard.corrected.is_none() || !guard.is_held() {
            return Err(invalid("cannot install a live owner from the archive"));
        }
        guard.history = history;
        guard.interrupted_destination = Some(input.evidence.clone());
        return Ok(Some(old));
    }
    let evidence = input.evidence.canonicalize()?;
    if evidence != input.evidence || !evidence.is_dir() || input.manifest.starts_with(&evidence) {
        return Err(invalid("independent local bootstrap custody directory required"));
    }
    let (manifest, release, corrected, retained_conflict) = match review::stopped_predecessor(input, release)? {
        Some((prior, original, owner)) => (prior, original, Some((release, owner)), true),
        None => {
            let (manifest, retained) = idle::for_start(input, release)?;
            (manifest, release, None, retained)
        }
    };
    let archived = if corrected.is_none() {
        review::archived(input, profile, manifest, release)?
    } else { None };
    open_guard(input, manifest, release, corrected, retained_conflict, archived, history).map(Some)
}

// An archived predecessor is always held and scoped to the independently
// reviewed release. It never becomes the process issuer.
fn open_guard(
    input: &Input,
    manifest: ManifestV1,
    release: Release,
    corrected: Option<(Release, File)>,
    retained_conflict: bool,
    archived: Option<review::Archive>,
    history: Vec<review::Archive>,
) -> io::Result<Arc<Guard>> {
    let evidence = input.evidence.canonicalize()?;
    if evidence != input.evidence || !evidence.is_dir() || input.manifest.starts_with(&evidence) {
        return Err(invalid("independent local bootstrap custody directory required"));
    }
    let now = super::freshness::now_ms()?;
    let guard = Guard {
        manifest,
        release,
        operator: if corrected.is_some() { release.digest } else { input.operator_digest },
        corrected,
        source: input.manifest.clone(),
        #[cfg(unix)]
        evidence_owner: File::open(&evidence)?,
        evidence,
        clock: Mutex::new(Clock {
            high_water: now,
            // Reopen a complete staged conflict read-only, then recheck
            // the independent source on the first ordinary idle pass.
            last_check: (!retained_conflict).then(Instant::now),
            authenticated: None,
            distribution_ok: !retained_conflict,
            candidate: None,
            pending_conflicts: Vec::new(),
            retry_status: None,
        }),
        held: AtomicBool::new(retained_conflict),
        writer_withdrawn: AtomicBool::new(false),
        review: input.recovery_review.clone().filter(|_| archived.is_none()),
        archived,
        history,
        interrupted_destination: None,
        review_progress: Mutex::default(),
        inbox: input.notice_archive.as_deref().map(|path| mounted::Inbox::open(path, &input.evidence)).transpose()?,
        retained: mounted::Inbox::local(input.evidence.clone()),
        companion: Mutex::new(None),
        selection: Default::default(),
        observed_issuer: std::sync::OnceLock::new(),
        pending_issuer: std::sync::OnceLock::new(),
        retained_issuer: std::sync::OnceLock::new(),
        live_marker: std::sync::OnceLock::new(),
        custody_loss: AtomicBool::new(false),
        stopping: Mutex::new(()),
        published: AtomicBool::new(false),
        writers: RwLock::new(()),
    };
    // The entire directory is reserved for unresolved evidence. Unknown
    // files, incomplete writes and unreadable records never clear a stop.
    if !guard.healthy(true)? {
        guard.held.store(true, Ordering::Release);
    }
    if guard.review.is_some() && !guard.is_held() {
        return Err(invalid("recovery review requires retained stop evidence"));
    }
    Ok(Arc::new(guard))
}

impl Guard {
    fn custody_stopped(&self) -> bool {
        self.corrected.is_some() || self.held.load(Ordering::Acquire)
    }

    pub(super) fn is_held(&self) -> bool {
        self.custody_stopped() || self.writer_withdrawn.load(Ordering::Acquire)
    }

    fn withdraw_writer(&self) {
        self.writer_withdrawn.store(true, Ordering::Release);
        self.withdraw_companion();
    }

    fn healthy(&self, initial: bool) -> io::Result<bool> {
        let result = self.inspect_marker(initial);
        // The final check may run under a signature read lease. Latch
        // immediately but drain writers only outside that scope.
        if !initial && !matches!(&result, Ok(true)) {
            self.note_custody_loss();
        }
        result
    }

    fn confirm_archives(&self) -> io::Result<()> {
        for archive in self.history.iter().chain(self.archived.iter()) {
            archive.confirm()?;
        }
        Ok(())
    }

    fn inspect_marker(&self, initial: bool) -> io::Result<bool> {
        Ok(self.inspect_marker_files(initial, !self.published.load(Ordering::Acquire))? && self.companion_present()?)
    }

    // Publication already owns the companion mutex. Share all on-disk
    // checks without recursively locking that mutex or accepting a prior
    // owner after installing the new generation.
    fn inspect_marker_files(&self, initial: bool, allow_prior: bool) -> io::Result<bool> {
        self.check_directory()?;
        self.confirm_archives()?;
        let mut found = false;
        let mut issuer = false;
        for entry in fs::read_dir(&self.evidence)? {
            let file = entry?;
            if file.file_name() == companion::OWNER
                && self.check_companion(&file.path(), allow_prior).unwrap_or(false)
            {
                issuer = true;
                continue;
            }
            if allow_prior && self.is_unpublished_successor(&file.path()).unwrap_or(false) {
                continue;
            }
            if file.file_name() != HEALTHY
                || !file.file_type()?.is_file()
                || file.metadata()?.len() != 64
                || !self.same_marker(&file.path())?
            {
                return Ok(false);
            }
            found = true;
        }
        self.check_directory()?;
        if !issuer && (self.observed_issuer.get().is_some() || self.retained_issuer.get().is_some()) {
            return Ok(false);
        }
        Ok(found || initial && self.live_marker.get().is_none())
    }

    // A byte-identical recreated marker is a different lock domain. Readers
    // in other processes must not be disjoint from the owner's stop drain.
    fn same_marker(&self, path:&Path) -> io::Result<bool> {
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        (&file).take(65).read_to_end(&mut bytes)?;
        if bytes != self.manifest.genesis.as_byte_slice() {return Ok(false);}
        mounted::same(&file,path)?;
        if self.live_marker.get().is_none() {
            let _ = self.live_marker.set(file);
        }
        mounted::same(self.live_marker.get().ok_or_else(|| unavailable("missing marker owner"))?,path)?;
        Ok(true)
    }

    // A live issuer can lose its payment originals while a replacement
    // generation is being examined. Refusing the replacement alone would
    // leave the old writer lease usable again if those files reappear.
    fn recheck_live_custody(&self) -> io::Result<()> {
        if self.published.load(Ordering::Acquire) && !self.healthy(false).unwrap_or(false) {
            self.save_detected_loss()?;
            return Err(unavailable("live issuer custody lost"));
        }
        // Withdrawal can race the archive scan without changing any file.
        if self.is_held() {
            return Err(unavailable("issuer already stopped"));
        }
        Ok(())
    }

    fn review_with_custody<T>(&self, inspect: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.recheck_live_custody()?;
        let result = inspect();
        self.recheck_live_custody()?;
        result
    }

    fn save_detected_loss(&self) -> io::Result<()> {
        // healthy() distinguishes a newly observed loss from a concurrent
        // ordinary stop. Do not introduce an extra cause for the latter.
        if self.custody_loss.load(Ordering::Acquire) {
            self.mark_stopped()?;
            // A companion may still own a read lease. Never wait for it
            // under the factory lock. Keep the ordinary idle drain armed
            // even when the original itself can already be persisted.
            let drained = (|| -> io::Result<File> {
                let path = self.evidence.join("stopped-v1");
                let marker = File::open(&path)?;
                marker.try_lock().map_err(io::Error::from)?;
                mounted::same(&marker, &path)?;
                if let Some(original) = self.live_marker.get() {
                    mounted::same(original, &path)?;
                }
                Ok(marker)
            })();
            self.record_publication_loss()?;
            drained.inspect_err(|_| self.custody_loss.store(true, Ordering::Release))?;
        }
        Ok(())
    }

    fn seal(&self, first: bool) -> io::Result<()> {
        if !first && self.published.load(Ordering::Acquire) {
            return self.recheck_live_custody();
        }
        if self.is_held() || !self.inspect_marker(first)? {
            return Err(unavailable("bootstrap safety evidence is missing or held"));
        }
        if first {
            match File::options().write(true).create_new(true).open(self.evidence.join(HEALTHY)) {
                Ok(mut file) => {
                    file.write_all(self.manifest.genesis.as_byte_slice())?;
                    file.sync_all()?;
                    File::open(&self.evidence)?.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && self.healthy(false)? => (),
                Err(e) => return Err(e),
            }
            if !self.healthy(false)? {
                return Err(unavailable("bootstrap safety marker changed during adoption"));
            }
        }
        Ok(())
    }

    fn stop(&self, reason: &str, evidence: &[u8]) -> io::Result<bool> {
        self.stop_and_save(|| self.persist_stop(reason, &[evidence]))
    }

    fn mark_stopped(&self) -> io::Result<()> {
        let _transition = self.stopping.lock().unwrap_or_else(|e| e.into_inner());
        self.held.store(true, Ordering::Release);
        self.withdraw_companion();
        // Leave a durable stop even if the subsequent larger evidence
        // write is interrupted. An empty directory cannot reopen a DB.
        self.check_directory()?;
        let healthy = self.evidence.join(HEALTHY);
        let marker = self.evidence.join("stopped-v1");
        if !marker.try_exists()? && healthy.try_exists()? {
            match fs::rename(&healthy, &marker) {
                Ok(()) => File::open(&self.evidence)?.sync_all()?,
                Err(e) if e.kind() == io::ErrorKind::NotFound && marker.try_exists()? => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn stop_and_save(&self, save: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
        self.stop_with_reservation(|| Ok(()), |()| save())
    }

    // Exclude the final review from incident observation through durable
    // save, including a separately opened stopped reader. Each entrant
    // needs its own file description, not a clone of evidence_owner.
    fn incident_inventory(&self, purpose: Inventory) -> io::Result<File> {
        // A process-only withdrawal still needs its first durable stop
        // before waiting for inventory access. A subsequent cause on a
        // stopped reader rechecks its marker inside the shared scope.
        if matches!(purpose, Inventory::Notice) && !self.custody_stopped() {
            self.mark_stopped()?;
        }
        self.check_directory()?;
        let directory = File::open(&self.evidence)?;
        mounted::same(&directory, &self.evidence)?;
        match purpose {
            Inventory::Review => directory.try_lock().map_err(io::Error::from)?,
            // Maintenance can own factory or history locks and distribution
            // owns its clock. Never wait for a reviewer needing those locks.
            Inventory::Distribution | Inventory::Maintenance => directory.try_lock_shared().map_err(io::Error::from)?,
            // A late notice may wait only after revocation and without
            // any writer or clock lock.
            Inventory::Notice => directory.lock_shared()?,
        }
        self.check_directory()?;
        mounted::same(&directory, &self.evidence)?;
        Ok(directory)
    }

    fn stop_with_reservation<T>(
        &self,
        reserve: impl FnOnce() -> io::Result<T>,
        save: impl FnOnce(T) -> io::Result<bool>,
    ) -> io::Result<bool> {
        self.mark_stopped().inspect_err(|_| {
            // A second stop can fail before reserving its own intent. Do
            // not mistake the earlier durable cause for a complete list.
            self.custody_loss.store(true, Ordering::Release);
        })?;
        // An older, already durable cause cannot cover an authenticated
        // notice arriving while a local signature is still in flight.
        // Even a failed reservation must finish draining both writer sets.
        let reserved = reserve();
        let _exclusive = self.writers.write().unwrap_or_else(|e| e.into_inner());
        let saved = reserved.and_then(save);
        if self.review.is_some() && !matches!(&saved, Ok(false)) {
            self.reviewing(review::Progress::Originals);
        }
        // Drain exactly the marker previously published to readers. Waiting
        // for a slow response must not delay durable evidence, and a newly
        // recreated file cannot stand in for the actual lock owner.
        if let Some(readers) = self.live_marker.get() {
            readers.lock()?;
            readers.unlock()?;
        }
        saved
    }

    fn permit(&self) -> io::Result<std::sync::RwLockReadGuard<'_, ()>> {
        // Expiry of a distribution is not withdrawal of the original
        // ledger contract. Do check daily distribution conflicts here even
        // on a continuously running node which has not started another IBD.
        self.ready(false, u64::MAX, None)?;
        self.final_permit()
    }

    fn final_permit(&self) -> io::Result<std::sync::RwLockReadGuard<'_, ()>> {
        if !self.published.load(Ordering::Acquire) {
            return Err(unavailable("unpublished bootstrap cannot sign"));
        }
        let lease = self.writers.read().map_err(|_| unavailable("bootstrap signer lock unavailable"))?;
        // A virtual commit withdraws the issuer without waiting for this
        // read lock. Intact custody after that withdrawal is not a permit.
        if !self.healthy(false).unwrap_or(false) || self.is_held() {
            drop(lease);
            self.save_detected_loss()?;
            return Err(unavailable("local evidence lost or signing stopped"));
        }
        Ok(lease)
    }

    fn ready(&self, bootstrap: bool, original_end: u64, observed: Option<u64>) -> io::Result<()> {
        if self.published.load(Ordering::Acquire) && !self.healthy(false).unwrap_or(false) {
            self.held.store(true, Ordering::Release);
        }
        if self.is_held() {
            // A different in-flight permit can still own the read lock.
            // Sync the stop or its intent before attempting a cold retry.
            self.save_detected_loss()?;
            self.persist_custody_loss()?;
            return Err(unavailable("local bootstrap protection stop"));
        }
        let original_end = self.archived.as_ref().filter(|a| a.target == self.manifest)
            .map_or(original_end, |a| original_end.min(a.original_end_ms));
        self.refresh_distribution(bootstrap, original_end, observed)
    }

    // Keep the protected management image first even when the conflicting
    // image was encountered by a new process during adoption. A subsequent
    // old-owner restart needs both originals, in the same order as idle review.
    fn stop_conflict(&self, protected: ManifestV1, rejected: ManifestV1) -> io::Result<bool> {
        if protected == rejected
            || (protected.network, protected.genesis, protected.generation) != (rejected.network, rejected.genesis, rejected.generation)
            || (self.manifest != protected && self.manifest != rejected)
        {
            return Err(invalid("not a conflict for this protected generation"));
        }
        // The idle observer holds the inventory before it reads the
        // distribution. A rejected startup candidate has no such lease.
        // Keep it stopped if the old reader is already switching custody.
        let _startup = if self.manifest == rejected {
            match self.incident_inventory(Inventory::Distribution) {
                Ok(directory) => Some(directory),
                Err(error) => {
                    self.mark_stopped()?;
                    return Err(error);
                }
            }
        } else {
            None
        };
        self.stop_and_save(|| {
            let pair = borsh::to_vec(&(protected, rejected))?;
            self.persist_distribution(&format!("conflicting-manifest-{}", rejected.digest()?), &pair)
        })
    }

    // Called under the distribution inventory lease, including a fresh
    // observation by the stopped owner between daily checks.
    fn retain_distribution_conflict(&self, clock: &mut Clock, row: ManifestV1) -> io::Result<()> {
        let old = self.manifest;
        if row == old || (row.network, row.genesis, row.generation) != (old.network, old.genesis, old.generation) {
            return Ok(());
        }
        clock.distribution_ok = false;
        clock.candidate = None;
        if !clock.pending_conflicts.contains(&row)
            && let Err(error) = self.stop_conflict(old, row)
        {
            clock.pending_conflicts.try_reserve(1).map_err(|e| {
                self.custody_loss.store(true, Ordering::Release);
                io::Error::new(io::ErrorKind::OutOfMemory, e)
            })?;
            clock.pending_conflicts.push(row);
            return Err(error);
        }
        Err(unavailable("conflicting local bootstrap manifest"))
    }

    // Also check for independent conflicts while the local issuer is held.
    fn refresh_distribution(&self, bootstrap: bool, original_end: u64, observed: Option<u64>) -> io::Result<()> {
        let mut clock = self.clock.lock().map_err(|_| unavailable("bootstrap clock unavailable"))?;
        // A different stopped reader may be switching this same directory.
        // Obtain the shared lease before reading any new conflict or
        // retrying an earlier one. A busy review must not consume our day.
        let due = clock.last_check.is_none_or(|last| last.elapsed() >= Duration::from_millis(DAY_MS));
        let _inventory = (due || !clock.pending_conflicts.is_empty())
            .then(|| self.incident_inventory(Inventory::Distribution))
            .transpose()?;
        // Retry observed originals independently of the daily distribution
        // read. Neither a busy earlier intent nor an advancing channel may
        // erase or suppress another observed conflict.
        let mut deferred = None;
        clock.pending_conflicts.retain(|&rejected| match self.stop_conflict(self.manifest, rejected) {
            Ok(_) => false,
            Err(error) => {
                deferred.get_or_insert(error);
                true
            }
        });
        if due {
            clock.last_check = Some(Instant::now());
            clock.distribution_ok = false;
            clock.candidate = None;
            let distributed = read(&self.source);
            if let Ok(row) = &distributed {
                self.retain_distribution_conflict(&mut clock, *row)?;
            }
            match distributed {
                Ok(row) if row == self.manifest => clock.distribution_ok = true,
                Ok(row) if matches!(row.transition(Some(&self.manifest)), Ok(Decision::Update)) => {
                    // A candidate never substitutes for the release, the
                    // independent operator pin, or staged history validation.
                    clock.candidate = Some(row.digest()?);
                }
                _ if bootstrap => return Err(unavailable("recheck the bootstrap distribution before adoption")),
                _ => (), // Never invalidate continuously checked ledger history on expiry.
            }
        }
        if let Some(error) = deferred {
            return Err(error);
        }
        if bootstrap {
            if self.is_held() { return Err(unavailable("local bootstrap protection stop")); }
            if !clock.distribution_ok {
                return Err(unavailable("independent bootstrap distribution unavailable"));
            }
            let now = super::freshness::now_ms()?;
            if now < clock.high_water || now < self.manifest.issued_ms || now >= self.manifest.expires_ms || now >= original_end {
                return Err(unavailable("bootstrap clock regressed or release expired"));
            }
            if let Some(ms) = observed.or(clock.authenticated) {
                self.manifest.bootstrap_until(ms, now, clock.high_water, original_end)?;
                clock.authenticated = Some(ms);
            }
            clock.high_water = now;
        }
        Ok(())
    }
}

fn issuer_permit() -> io::Result<std::sync::RwLockReadGuard<'static, ()>> {
    let owner = super::VERIFIED.get().and_then(|proof| proof.anchor.as_deref())
        .ok_or_else(|| unavailable("no independently verified issuer"))?;
    owner.selection.signing_permit(owner)
}

/// A signing key alone cannot identify a network. Do not share the
/// process-wide issuer across DB owners when a pinned contract is present.
pub fn install_issuer(params: &Params) -> io::Result<()> {
    static BOUND: Mutex<Option<bool>> = Mutex::new(None);
    let mut prior = BOUND.lock().map_err(|_| unavailable("issuer startup lock poisoned"))?;
    let armed = guard(params)?.is_some();
    if *prior == Some(true) || (armed && prior.is_some()) {
        return Err(unavailable("a pinned daemon requires a single signing custody domain"));
    }
    if armed {
        kaspa_consensus_core::pq_accounts::trust_anchor::install_issuer_guard(params.genesis.hash, issuer_permit)?;
    }
    *prior = Some(armed);
    Ok(())
}

pub fn require_local_issuer() -> io::Result<()> {
    if let Some(g) = super::VERIFIED.get().and_then(|proof| proof.anchor.as_deref()) {
        drop(g.selection.signing_permit(g)?);
    }
    Ok(())
}

fn guard(params: &Params) -> io::Result<Option<&'static Guard>> {
    let Some(release) = release(params)? else { return Ok(None) };
    let guard = super::VERIFIED
        .get()
        .and_then(|proof| proof.anchor.as_deref())
        .ok_or_else(|| unavailable("bootstrap release has no checked operator pin"))?;
    if guard.corrected.as_ref().map_or(guard.release, |(r, _)| *r) != release || release.params != params.consensus_params_id()
        || guard.operator != guard.release.digest
    {
        return Err(unavailable("bootstrap release changed"));
    }
    Ok(Some(guard))
}

/// Observed only after freshness::ready rechecked the distribution.
pub(crate) fn distribution(params: &Params) -> io::Result<Option<(bool, serde_json::Value)>> {
    let Some(g) = guard(params)? else { return Ok(None) };
    let clock = g.clock.lock().map_err(|_| unavailable("bootstrap clock unavailable"))?;
    let held = g.is_held() || !g.published.load(Ordering::Acquire);
    Ok(Some((
        held,
        serde_json::json!({
            "generation":g.manifest.generation,
            "digest":g.release.digest,
            "stagedRecoveryDigest":g.corrected.as_ref().map(|(r, _)| r.digest),
            "protectionHold":held,
            "distributionMatches":clock.distribution_ok,
            "unverifiedSuccessorDigest":clock.candidate,
            "unfinishedDistributionConflicts":clock.pending_conflicts.len(),
            "retainedDistributionRetry":clock.retry_status,
            "recovery":g.review_status(),
        }),
    )))
}

/// Only admit an isolated, independently pinned local archive to the
/// factory's physical-owner checks. This does not authorize a writer.
pub fn require_local_archive(params: &Params) -> io::Result<()> {
    if !params.is_paid_devnet()
        || params.isolated_gc2_profile().is_none_or(|p| p.public_activation_id().is_some())
        || !super::recovery::using_pinned_generation(params)
        || guard(params)?.is_none()
    {
        return Err(unavailable("GC2 local archive requires an isolated independently pinned generation"));
    }
    Ok(())
}

pub(crate) fn candidate(params: &Params) -> io::Result<Option<ManifestV1>> {
    Ok(guard(params)?.map(|g| g.manifest))
}

/// Read the manifest bound to the published physical generation only.
/// A stop does not erase the original needed to authenticate further notices.
pub fn current_anchor(params: &Params) -> io::Result<Option<ManifestV1>> {
    let Some(guard) = guard(params)? else { return Ok(None) };
    if !guard.published.load(Ordering::Acquire) {
        return Err(unavailable("bootstrap candidate is not published"));
    }
    Ok(Some(guard.manifest))
}

// Only the native reader which completed startup may publish an issuer.
fn published(
    params: &Params,
    confirm: impl FnOnce() -> io::Result<()>,
    observe: impl FnOnce(&Guard) -> io::Result<()>,
) -> io::Result<()> {
    if let Some(guard) = guard(params)? {
        if !guard.is_held() {
            guard.seal_publication()?;
        }
        if !guard.is_held() {
            guard.publish_writer(confirm)?;
        }
        // A held reader still needs the origin to validate new causes.
        // Active readers are published under the issuer marker lock.
        if guard.is_held() && !guard.published.load(Ordering::Acquire) {
            guard.prepare_stopped_reader();
            observe(guard)?;
            guard.published.store(true, Ordering::Release);
        }
    }
    Ok(())
}

pub(crate) fn ready(params: &Params, bootstrap: bool) -> io::Result<bool> {
    let Some(guard) = guard(params)? else { return Ok(false) };
    let window = super::VERIFIED.get().and_then(|p| p.window.as_ref()).ok_or_else(|| unavailable("missing bootstrap window"))?;
    guard.ready(bootstrap, window.bounds().1, None)?;
    Ok(true)
}

pub(super) fn checked_time(params: &Params, ms: u64) -> io::Result<()> {
    let Some(guard) = guard(params)? else { return Ok(()) };
    let window = super::VERIFIED.get().and_then(|p| p.window.as_ref()).ok_or_else(|| unavailable("missing bootstrap window"))?;
    guard.ready(true, window.bounds().1, Some(ms))
}

fn key(generation: u64) -> Vec<u8> {
    [b"gc2/t13/trust/manifest/v1/".as_slice(), &generation.to_le_bytes()].concat()
}

/// The pinned head authenticates each retained original backwards.
fn check_chain(props: &HashMap<Vec<u8>,Vec<u8>>, mut head: ManifestV1) -> io::Result<()> {
    let mut remaining = props.keys().filter(|k| k.starts_with(b"gc2/t13/trust/manifest/v1/")).count();
    loop {
        let read = |generation| {
            let raw = props.get(&key(generation)).ok_or_else(|| invalid("missing retained bootstrap original"))?;
            ManifestV1::decode(raw)
        };
        if read(head.generation)? != head {return Err(invalid("retained bootstrap original differs from head"));}
        remaining = remaining.checked_sub(1).ok_or_else(|| invalid("bootstrap inventory underflow"))?;
        if head.previous == Hash64::default() {
            if remaining != 0 {return Err(invalid("retained generation outside the protected bootstrap chain"));}
            return Ok(());
        }
        let previous = read(head.generation.checked_sub(1).ok_or_else(||invalid("bootstrap predecessor underflow"))?)?;
        if head.transition(Some(&previous))? != Decision::Update {
            return Err(invalid("bootstrap original is not the direct predecessor"));
        }
        head=previous;
    }
}

// Local management only. The mandatory path and its version are a
// single entry, so losing every identity row cannot look like a legacy
// image. A later adoption must preserve the original path and edition.
fn custody_entry(props: &HashMap<Vec<u8>, Vec<u8>>) -> io::Result<(&'static [u8], &[u8])> {
    if props.keys().filter(|k| k.starts_with(b"gc2/t13/trust/custody/")).take(2).count() != 1 {
        return Err(invalid("missing or ambiguous local custody edition"));
    }
    match (props.get(CUSTODY), props.get(BOUND_CUSTODY)) {
        (Some(path), None) => Ok((CUSTODY, path.as_slice())),
        (None, Some(path)) => Ok((BOUND_CUSTODY, path.as_slice())),
        _ => Err(invalid("missing or ambiguous local custody edition")),
    }
}

/// This is not permission to import, retire, migrate or replace a DB.
/// Callers must bind the existing physical owner and forbid pending work.
pub(crate) fn held_reader(params: &Params, props: &HashMap<Vec<u8>, Vec<u8>>) -> io::Result<bool> {
    let Some(g) = guard(params)? else { return Ok(false) };
    if g.pending_handoff(props)? {
        return Ok(true);
    }
    g.verify_handoff(props)?;
    // A replacement must check the incumbent before the factory can
    // mutate its pending or retirement inventory. A cold reopen of the
    // same owner records a loss only after the physical DB was verified.
    if let Some(raw) = props.get(HEAD) {
        let head = ManifestV1::decode(raw)?;
        if custody_entry(props)?.1 != g.evidence.as_os_str().as_encoded_bytes() {
            return Err(invalid("issuer custody changed before opening"));
        }
        if g.manifest != head {
            g.verify_local_issuer(props, head)?;
        }
    }
    if !g.is_held() { return Ok(false); }
    if let Some((_, owner)) = &g.corrected {
        mounted::same(owner, &g.evidence.join(companion::OWNER))?;
    }
    let Some(raw) = props.get(HEAD) else { return Ok(false) };
    check_chain(props,ManifestV1::decode(raw)?)?;
    Ok(ManifestV1::decode(raw)? == g.manifest && props.get(&key(g.manifest.generation)) == Some(raw)
        && custody_entry(props)?.1 == g.evidence.as_os_str().as_encoded_bytes())
}

fn management_guard(params: &Params, props: &HashMap<Vec<u8>, Vec<u8>>) -> io::Result<Option<&'static Guard>> {
    let retained = props.keys().any(|k| k.starts_with(b"gc2/t13/trust/"));
    if retained && !props.contains_key(HEAD) {
        return Err(unavailable("bootstrap inventory lost its protected head"));
    }
    let Some(guard) = guard(params)? else {
        if retained {
            return Err(unavailable("restore the original pinned release"));
        }
        return Ok(None);
    };
    Ok(Some(guard))
}

// A restart can finish an interrupted retirement without opening a
// CheckedCut. The factory already bound the active DB and held_reader
// verified any archived handoff. Bind the ordinary row too, even if this
// is the unchanged head whose physical check normally waits for stage().
pub(crate) fn confirm_retirement(params: &Params, props: &HashMap<Vec<u8>, Vec<u8>>) -> io::Result<()> {
    let Some(owner) = management_guard(params, props)? else { return Ok(()) };
    owner.confirm_retiring_issuer(props)
}

/// The command-line check lacks access to the management DB. Only allow
/// proceeding to the factory's physical-owner check, never to an import.
pub(super) fn held_at_startup(params: &Params) -> io::Result<bool> {
    Ok(guard(params)?.is_some_and(Guard::is_held))
}

/// These properties are committed in the existing VERIFIED management
/// batch, together with the physical DB owner. Never switch a side file.
pub(crate) fn stage(
    params: &Params,
    props: &mut HashMap<Vec<u8>, Vec<u8>>,
    reopening: bool,
    mut ancestry: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    let Some(guard) = management_guard(params, props)? else { return Ok(()) };
    if guard.pending_handoff(props)? {
        // Only reopen the unchanged VERIFIED reader to repeat native
        // review. Never promote a replacement or issue a marker here.
        return if reopening { Ok(()) } else { Err(invalid("cannot import during a recovery handoff")) };
    }
    guard.verify_handoff(props)?;
    let m = guard.manifest;
    let prior = props.get(HEAD).map(|bytes| ManifestV1::decode(bytes)).transpose()?;
    let custody = guard.evidence.as_os_str().as_encoded_bytes();
    if let Some(old) = prior {
        if custody_entry(props)?.1 != custody {
            return Err(unavailable("bootstrap evidence location changed"));
        }
        let high_water = props
            .get(OBSERVED)
            .and_then(|v| v.as_slice().try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or_else(|| unavailable("missing bootstrap clock record"))?;
        if super::freshness::now_ms()? < high_water {
            return Err(unavailable("bootstrap UTC moved backwards across restart"));
        }
        check_chain(props,old)?;
        if old.generation == m.generation && old != m {
            guard.stop_conflict(old, m)?;
            return Err(invalid("same generation has two pinned originals"));
        }
        if let Err(error) = guard.verify_local_issuer(props, old) {
            if !reopening || old != m || !guard.recorded_directory(props, old)? {
                return Err(error);
            }
            // Only the unchanged VERIFIED reader may record this loss.
            // A copied owner can still be inspected but cannot be adopted.
            guard.note_custody_loss();
            guard.save_detected_loss()?;
        }
    }
    let decision = m.transition(prior.as_ref())?;
    if reopening && decision != Decision::Resume {
        return Err(unavailable("bootstrap record does not match the restored owner"));
    }
    if decision == Decision::Update
        && let Some(old) = prior
        && !ancestry(old.block, m.block)?
    {
        return Err(unavailable("cannot demonstrate protected continuity; retrieve archival history"));
    }
    if reopening {
        // Only the same, already durable VERIFIED owner reaches this
        // branch. Keep it readable without issuing a fresh healthy marker.
        if !guard.healthy(false).unwrap_or(false) {
            guard.held.store(true, Ordering::Release);
        }
        let header = props
            .get(b"gc2/t13/trust/protected/v1".as_slice())
            .and_then(|v| v.as_slice().try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or_else(|| unavailable("missing authenticated bootstrap clock on reopen"))?;
        guard.check_committed_issuer()?;
        if guard.is_held() {
            if header == 0 || header > m.issued_ms || m.issued_ms >= m.expires_ms {
                return Err(invalid("invalid retained protected header clock"));
            }
        } else {
            checked_time(params, header)?;
        }
    } else {
        guard.seal(decision == Decision::First)?;
        guard.ready(true, u64::MAX, None)?;
        if let Some(previous) = prior {
            guard.check_import_issuer(previous, decision)?;
        } else {
            guard.prepare_initial_issuer()?;
            props.insert(BOUND_CUSTODY.to_vec(), custody.to_vec());
        }
        guard.stage_local_issuer(props, decision)?;
        let clock = guard.clock.lock().map_err(|_| unavailable("missing bootstrap clock"))?;
        let Some(authenticated) = clock.authenticated else {
            return Err(unavailable("missing verified protected header timestamp"));
        };
        props.insert(OBSERVED.to_vec(), clock.high_water.to_le_bytes().to_vec());
        props.insert(b"gc2/t13/trust/protected/v1".to_vec(), authenticated.to_le_bytes().to_vec());
        let raw = borsh::to_vec(&m)?;
        if props.get(&key(m.generation)).is_some_and(|old| *old != raw) {
            return Err(invalid("existing bootstrap generation would be overwritten"));
        }
        props.insert(key(m.generation), raw.clone());
        props.insert(HEAD.to_vec(), raw);
    }
    // Only an unchanged VERIFIED owner can request inspection. A mismatch
    // never lifts the protection stop or blocks access to the old original.
    if reopening && guard.is_held() && let Err(e) = guard.review_originals() {
        kaspa_core::warn!("[gc2-bootstrap] recovery originals refused, protection stop retained: {e}");
    }
    Ok(())
}

/// Only a locally authenticated notice reaches this boundary. A peer
/// error cannot acquire a stop capability. Preserve every distinct cause.
pub fn stop_notice(params: &Params, notice: &VerifiedNotice<'_>, obligations: Hash64, paid: Hash64) -> io::Result<bool> {
    let guard = guard(params)?.ok_or_else(|| unavailable("no adopted release for Court notice"))?;
    let profile = params.isolated_gc2_profile().ok_or_else(|| invalid("no matching GC2 profile"))?;
    if !guard.published.load(Ordering::Acquire)
        || notice.genesis() != params.genesis.hash
        || notice.network() != profile.manifest().network
        || notice.profile() != profile.id()
        || notice.checkpoint() != guard.release.digest
    {
        return Err(invalid("notice outside independently fixed bootstrap scope"));
    }
    guard.stop_notice_original(notice.cause_id(), notice.source(), |len| {
        borsh::to_vec(&(guard.manifest, notice.cause_id(), notice.branch(), notice.position(), obligations, paid, len))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::params::MAINNET_PARAMS, pq_accounts::trust_anchor::Roots};

    pub(super) fn local(path: &Path) -> Guard {
        let h = Hash64::from_u64_word;
        let manifest = ManifestV1 {
            network: MAINNET_PARAMS.net,
            params: MAINNET_PARAMS.consensus_params_id(),
            genesis: h(1),
            version: 1,
            generation: 1,
            previous: Hash64::default(),
            block: h(2),
            position: 1,
            daa: 2,
            rate_clock_ms: 3,
            roots: Roots {
                state: h(3),
                utxo: h(4),
                evm: h(5),
                authorization_index: h(6),
                liabilities: h(7),
                materials: h(8),
                policy: h(9),
            },
            verifier: 1,
            issued_ms: 10,
            expires_ms: 20,
        };
        let digest = manifest.digest().unwrap();
        Guard {
            manifest,
            release: Release { network: manifest.network, params: manifest.params, genesis: manifest.genesis, verifier: 1, digest },
            corrected: None,
            operator: digest,
            source: path.join("unavailable"),
            #[cfg(unix)]
            evidence_owner: File::open(path).unwrap(),
            evidence: path.canonicalize().unwrap(),
            clock: Mutex::new(Clock {
                high_water: 10,
                last_check: Some(Instant::now()),
                authenticated: None,
                distribution_ok: true,
                candidate: None,
                pending_conflicts: Vec::new(),
                retry_status: None,
            }),
            held: AtomicBool::new(false),
            writer_withdrawn: AtomicBool::new(false),
            review: None,
            archived: None,
            history: Vec::new(),
            interrupted_destination: None,
            review_progress: Mutex::default(),
            inbox: None,
            retained: mounted::Inbox::local(path.canonicalize().unwrap()),
        companion: Mutex::new(None),
        selection: Default::default(),
        observed_issuer: std::sync::OnceLock::new(),
        pending_issuer: std::sync::OnceLock::new(),
        retained_issuer: std::sync::OnceLock::new(),
        live_marker: std::sync::OnceLock::new(),
        custody_loss: AtomicBool::new(false),
        stopping: Mutex::new(()),
            published: AtomicBool::new(false),
        writers: RwLock::new(()),
        }
    }

    #[test]
    fn interrupted_retirement_cannot_forget_a_missing_pinned_release() {
        let mut props = HashMap::new();
        confirm_retirement(&MAINNET_PARAMS, &props).unwrap();
        props.insert(CUSTODY.to_vec(), vec![1]);
        assert!(confirm_retirement(&MAINNET_PARAMS, &props).is_err());
        props.insert(HEAD.to_vec(), vec![1]);
        assert!(confirm_retirement(&MAINNET_PARAMS, &props).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn a_published_companion_lease_is_withdrawn_before_a_durable_stop() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        let path = d.path().join(companion::OWNER);
        assert_eq!(read(&path).unwrap(), q.manifest);
        let stale = File::open(&path).unwrap();
        assert!(stale.try_lock_shared().is_err());
        drop(q.permit().unwrap());
        q.stop("cause-a", b"approved evidence").unwrap();
        stale.try_lock_shared().unwrap();
        assert!(q.publish_companion().is_err());
        assert!(!local(d.path()).healthy(true).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn a_live_native_writer_cannot_outlast_the_companion_lease_even_with_the_same_marker() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        drop(q.permit().unwrap());
        q.withdraw_companion();
        assert!(q.evidence.join(HEALTHY).exists());
        assert!(q.permit().is_err());
        assert!(q.is_held());
        assert!(q.evidence.join("lost-custody-v1").exists());
        assert!(q.publish_companion().is_err());
    }

    #[test]
    #[cfg(unix)]
    fn a_published_successor_replaces_only_the_previous_issuer_and_staging_is_a_hold() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(d.path());
        old.seal(true).unwrap();
        old.publish_companion().unwrap();
        let path = d.path().join(companion::OWNER);
        let mut next = local(d.path());
        next.manifest = ManifestV1 { generation: 2, previous: old.operator, ..old.manifest };
        next.operator = next.manifest.digest().unwrap();
        next.release.digest = next.operator;
        assert!(next.publish_companion().is_err());
        assert!(!next.published.load(Ordering::Acquire));
        assert!(next.permit().is_err());
        assert_eq!(read(&path).unwrap(), old.manifest);
        drop(old);
        next.seal(false).unwrap();
        next.publish_companion().unwrap();
        assert!(next.published.load(Ordering::Acquire));
        assert_eq!(read(&path).unwrap(), next.manifest);
        drop(next.permit().unwrap());
        fs::write(d.path().join("issuer-v1.staging"), b"incomplete").unwrap();
        assert!(next.permit().is_err());
        assert!(next.is_held());
    }

    #[test]
    fn no_idle_worker_is_armed_by_an_unpinned_chain() {
        let params = kaspa_consensus_core::config::params::SIMNET_PARAMS;
        assert!(watch(&params).unwrap().is_none());
    }

    #[test]
    fn conflicting_startup_records_both_originals_for_the_stopped_prior_reader() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let channel = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(d.path());
        old.seal(true).unwrap();
        let mut candidate = local(d.path());
        candidate.manifest.expires_ms += 1;
        let rejected = candidate.manifest;
        let other = ManifestV1 { genesis: Hash64::from_u64_word(77), ..old.manifest };
        assert!(candidate.stop_conflict(other, rejected).is_err());
        assert!(!candidate.is_held());
        assert!(candidate.stop_conflict(old.manifest, rejected).unwrap());
        assert!(!candidate.stop_conflict(old.manifest, rejected).unwrap());
        let source = channel.path().join("conflict");
        fs::write(&source, borsh::to_vec(&rejected).unwrap()).unwrap();
        let input = Input {
            manifest: source, operator_digest: old.operator, evidence: old.evidence.clone(),
            recovery_review: None, recovery_history: Vec::new(), notice_archive: None,
        };
        assert_eq!(idle::for_start(&input, old.release).unwrap(), (old.manifest, true));
        assert!(candidate.is_held());
        assert!(local(d.path()).seal(false).is_err());
    }

    #[test]
    fn idle_distribution_and_live_requests_share_one_clock_and_conflicts_survive_restart() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let channel = kaspa_database::utils::get_kaspa_tempdir();
        let mut q = local(d.path());
        q.source = channel.path().join("distribution");
        assert_eq!(q.observe_idle().unwrap().0, Observation::Pending);
        assert!(!q.is_held());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        let next = ManifestV1 { generation: 2, previous: q.manifest.digest().unwrap(), ..q.manifest };
        fs::write(&q.source, borsh::to_vec(&next).unwrap()).unwrap();
        q.clock.lock().unwrap().last_check = None;
        let (seen, due) = q.observe_idle().unwrap();
        assert_eq!(seen, Observation::Candidate(next.digest().unwrap()));
        assert!(due <= Duration::from_millis(DAY_MS));
        let conflict = ManifestV1 { expires_ms: 19, ..q.manifest };
        fs::write(&q.source, borsh::to_vec(&conflict).unwrap()).unwrap();
        q.ready(false, u64::MAX, None).unwrap();
        assert_eq!(q.observe_idle().unwrap().0, seen);
        // No writer, RPC or import performs the next daily recheck.
        q.clock.lock().unwrap().last_check = None;
        assert!(q.observe_idle().is_err());
        assert!(q.is_held());
        let path = d.path().join(format!("conflicting-manifest-{}", conflict.digest().unwrap()));
        let original = borsh::to_vec(&(q.manifest, conflict)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        let mut input = Input { manifest:q.source.clone(), operator_digest:q.operator, evidence:q.evidence.clone(), recovery_review: None, recovery_history: Vec::new(), notice_archive: None };
        assert_eq!(idle::for_start(&input, q.release).unwrap(), (q.manifest, true));
        input.operator_digest = conflict.digest().unwrap();
        assert!(idle::for_start(&input, q.release).is_err());
        input.operator_digest = q.operator;
        fs::write(&path, &original[..original.len() - 1]).unwrap();
        assert!(idle::for_start(&input, q.release).is_err());
        fs::write(&path, borsh::to_vec(&(q.manifest, next)).unwrap()).unwrap();
        assert!(idle::for_start(&input, q.release).is_err());
        fs::write(&path, original).unwrap();
        fs::write(&q.source, borsh::to_vec(&q.manifest).unwrap()).unwrap();
        q.clock.lock().unwrap().last_check = None;
        assert_eq!(q.observe_idle().unwrap().0, Observation::Held);
        assert!(q.permit().is_err());
        assert!(local(d.path()).seal(false).is_err());
    }

    #[test]
    fn idle_missing_source_does_not_block_monitoring_or_recreate_a_lost_marker() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        q.clock.lock().unwrap().last_check = None;
        assert_eq!(q.observe_idle().unwrap().0, Observation::Missing);
        assert!(!q.is_held());
        assert!(q.ready(true, u64::MAX, None).is_err());
        drop(q.permit().unwrap());
        let marker = d.path().join(HEALTHY);
        fs::remove_file(&marker).unwrap();
        assert_eq!(q.observe_idle().unwrap().0, Observation::Held);
        assert!(!marker.exists());
        assert_eq!(fs::read(d.path().join("lost-custody-v1")).unwrap(), borsh::to_vec(&q.manifest).unwrap());
        fs::write(marker, q.manifest.genesis.as_byte_slice()).unwrap();
        assert!(q.permit().is_err());
        assert!(local(d.path()).seal(false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_custody_directory_never_receives_the_original_owners_record() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let path = d.path().join("custody");
        let prior = d.path().join("prior");
        fs::create_dir(&path).unwrap();
        let q = local(&path);
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        fs::rename(&path, &prior).unwrap();
        fs::create_dir(&path).unwrap();
        fs::copy(prior.join(HEALTHY), path.join(HEALTHY)).unwrap();
        assert!(q.observe_idle().is_err());
        assert!(q.is_held());
        assert!(path.join(HEALTHY).exists());
        assert!(!path.join("lost-custody-v1").exists());
        fs::rename(&path, d.path().join("other")).unwrap();
        fs::rename(prior, &path).unwrap();
        assert_eq!(q.observe_idle().unwrap().0, Observation::Held);
        assert!(path.join("lost-custody-v1").exists());
        assert!(!path.join(HEALTHY).exists());
    }

    #[test]
    #[cfg(unix)]
    fn identical_marker_replacement_is_a_distinct_lease_and_a_persistent_hold() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        drop(q.permit().unwrap());
        let marker = d.path().join(HEALTHY);
        fs::remove_file(&marker).unwrap();
        fs::write(&marker, q.manifest.genesis.as_byte_slice()).unwrap();
        assert!(q.permit().is_err());
        assert!(q.is_held());
        assert!(d.path().join("lost-custody-v1").exists());
        assert!(!local(d.path()).healthy(true).unwrap());
    }

    #[test]
    fn an_unpublished_or_held_signer_never_resumes_on_marker_recreation() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        assert!(q.permit().is_err());
        q.publish_companion().unwrap();
        let permit = q.permit().unwrap();
        assert!(q.writers.try_write().is_err());
        drop(permit);
        assert!(q.writers.try_write().is_ok());
        fs::remove_file(d.path().join(HEALTHY)).unwrap();
        assert!(q.permit().is_err());
        fs::write(d.path().join(HEALTHY), q.manifest.genesis.as_byte_slice()).unwrap();
        assert!(q.permit().is_err());
    }

    #[test]
    fn retained_manifest_chain_rejects_missing_or_replaced_predecessor() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let first = local(d.path()).manifest;
        let second = ManifestV1 { generation: 2, previous: first.digest().unwrap(), ..first };
        let third = ManifestV1 { generation: 3, previous: second.digest().unwrap(), ..second };
        let mut rows = HashMap::from([
            (key(1), borsh::to_vec(&first).unwrap()),
            (key(2), borsh::to_vec(&second).unwrap()),
            (key(3), borsh::to_vec(&third).unwrap()),
        ]);
        check_chain(&rows, third).unwrap();
        rows.insert(key(4), borsh::to_vec(&third).unwrap());
        assert!(check_chain(&rows,third).is_err());
        rows.remove(&key(4));
        rows.remove(&key(1));
        assert!(check_chain(&rows, third).is_err());
        rows.insert(key(1), borsh::to_vec(&ManifestV1 { expires_ms: 19, ..first }).unwrap());
        assert!(check_chain(&rows, third).is_err());
    }

    #[test]
    fn a_daily_successor_is_not_adopted_and_only_scoped_conflicts_stop_the_signer() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let channel = kaspa_database::utils::get_kaspa_tempdir();
        let mut q = local(d.path());
        q.source = channel.path().join("manifest");
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        let recheck = |row: ManifestV1| {
            fs::write(&q.source, borsh::to_vec(&row).unwrap()).unwrap();
            q.clock.lock().unwrap().last_check = None;
            q.permit().map(drop)
        };
        recheck(ManifestV1 { genesis: Hash64::from_u64_word(44), ..q.manifest }).unwrap();
        assert!(!q.clock.lock().unwrap().distribution_ok);
        let successor = ManifestV1 { generation: 2, previous: q.manifest.digest().unwrap(), ..q.manifest };
        recheck(successor).unwrap();
        assert_eq!(q.clock.lock().unwrap().candidate, Some(successor.digest().unwrap()));
        assert_eq!(q.manifest.generation, 1);
        assert!(q.ready(true, u64::MAX, None).is_err());
        recheck(q.manifest).unwrap();
        assert_eq!(q.clock.lock().unwrap().candidate, None);
        assert!(recheck(ManifestV1 { expires_ms: 19, ..q.manifest }).is_err());
        assert!(q.is_held());
        assert!(recheck(q.manifest).is_err());
        assert!(local(d.path()).seal(false).is_err());
    }

    #[test]
    fn custody_commits_the_marker_before_encoding_and_compares_the_entire_original_in_chunks() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        assert!(q.stop_and_save(|| Err(io::ErrorKind::OutOfMemory.into())).is_err());
        assert!(q.is_held());
        assert!(local(d.path()).seal(false).is_err());
        let mut body = vec![7u8; 16385];
        let header = borsh::to_vec(&(q.manifest, body.len() as u32)).unwrap();
        let canonical = borsh::to_vec(&(q.manifest, body.as_slice())).unwrap();
        assert!(q.stop_and_save(|| q.persist_stop("cause-a", &[&header, &body])).unwrap());
        assert!(!q.stop("cause-a", &canonical).unwrap());
        body[16384] ^= 1;
        assert!(q.stop_and_save(|| q.persist_stop("cause-a", &[&header, &body])).is_err());
        assert_eq!(fs::read(d.path().join("cause-a")).unwrap(), canonical);
    }

    #[test]
    fn a_lost_record_or_an_interrupted_stop_never_reopens_and_distinct_causes_survive() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        assert!(q.seal(false).is_err());
        q.seal(true).unwrap();
        local(d.path()).seal(false).unwrap();
        assert!(q.stop("cause-a", b"one").unwrap());
        assert!(!q.stop("cause-a", b"one").unwrap());
        assert!(q.stop("cause-a", b"replacement").is_err());
        assert!(q.stop("cause-b", b"two").unwrap());
        assert!(q.ready(false, u64::MAX, None).is_err());
        assert_eq!(fs::read(d.path().join("cause-a")).unwrap(), b"one");
        assert_eq!(fs::read(d.path().join("cause-b")).unwrap(), b"two");
        assert!(local(d.path()).seal(false).is_err());
        let interrupted = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(interrupted.path());
        q.seal(true).unwrap();
        fs::rename(interrupted.path().join(HEALTHY), interrupted.path().join("stopped-v1")).unwrap();
        assert!(local(interrupted.path()).seal(false).is_err());
    }

    #[test]
    fn a_missing_distribution_blocks_fresh_bootstrap_but_not_continuous_validation() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.clock.lock().unwrap().last_check = None;
        q.ready(false, u64::MAX, None).unwrap();
        assert!(!q.clock.lock().unwrap().distribution_ok);
        assert!(q.ready(true, u64::MAX, None).is_err());
    }
}
