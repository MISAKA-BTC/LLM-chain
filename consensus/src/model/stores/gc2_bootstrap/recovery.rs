//! A locally adopted, byte-pinned logical generation. The transport never opens
//! a supplier's RocksDB, transfers management state, or changes the chain profile.
use super::super::{
    gc2_ledger::DbGc2LedgerStore, palw_class_carriage::PALW_CLASS_CARRIAGE_SCHEMA_VERSION,
    palw_state_v2::PALW_STATE_V2_STORE_SCHEMA_VERSION,
};
use super::*;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub(crate) mod availability;
mod https;
mod pages;
pub mod progress;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recovery {
    manifest: PathBuf,
    sha256: String,
    #[serde(default)]
    mirrors: Vec<PathBuf>,
    #[serde(default)]
    https_mirrors: Vec<String>,
    max_bytes: u64,
    #[serde(default)]
    io_bytes_per_second: Option<std::num::NonZeroU64>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Roots {
    block: Hash64,
    timestamp_ms: u64,
    daa: u64,
    blue: u64,
    pruning_point: Hash64,
    pruning_utxo: Hash64,
    pruning_inner: Option<Hash64>,
    inner: Hash64,
    palw: Hash64,
    utxo: Hash64,
    evm: Hash64,
    effective_order: Hash64,
    certified_index: Hash64,
    secure_head: Hash64,
    confirmed_head: Hash64,
    pending_liabilities: Hash64,
    retained_material: Hash64,
    source_references: u64,
    required_source_pairs: u64,
}

// Inventory provenance only. This is the program writing the candidate,
// not evidence about who produced the source chain or a new trust anchor.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Exporter {
    package_version: String,
    commit: String,
    binary_sha256: String,
}

impl Exporter {
    fn validate(&self) -> io::Result<()> {
        let digest = |text: &str, width| {
            text.len() == width && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && text.bytes().any(|b| b != b'0')
        };
        if self.package_version.is_empty()
            || self.package_version.len() > 128
            || !self.package_version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
            || !digest(&self.commit, 40)
            || !digest(&self.binary_sha256, 64)
        {
            return Err(invalid("invalid GC2 export binary identity"));
        }
        Ok(())
    }

    fn current() -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        let mut binary = fs::File::open("/proc/self/exe")?;
        #[cfg(not(target_os = "linux"))]
        let mut binary = fs::File::open(std::env::current_exe()?)?;
        let before = binary.metadata()?;
        if !before.is_file() || before.len() == 0 {
            return Err(unavailable("GC2 export binary unavailable"));
        }
        let mut sha = Sha256::new();
        let mut buffer = [0u8; 32768];
        let mut remaining = before.len();
        while remaining != 0 {
            let n = remaining.min(buffer.len() as u64) as usize;
            binary.read_exact(&mut buffer[..n])?;
            sha.update(&buffer[..n]);
            remaining -= n as u64;
        }
        let after = binary.metadata()?;
        if before.len() != after.len() || before.modified()? != after.modified()? {
            return Err(unavailable("GC2 export binary changed"));
        }
        let exporter = Self {
            package_version: env!("CARGO_PKG_VERSION").into(),
            commit: kaspa_utils::git::hash_str().ok_or_else(|| unavailable("missing GC2 export source revision"))?.into(),
            binary_sha256: faster_hex::hex_string(&sha.finalize()),
        };
        exporter.validate()?;
        Ok(exporter)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    version: u16,
    db_version: u32,
    // A missing field is a v10 default. Explicit null is never a declaration.
    #[serde(default, deserialize_with = "declared", skip_serializing_if = "Option::is_none")]
    max_link_version: Option<u16>,
    #[serde(default, deserialize_with = "declared", skip_serializing_if = "Option::is_none")]
    multiset_deltas: Option<bool>,
    #[serde(default, deserialize_with = "declared", skip_serializing_if = "Option::is_none")]
    packed_bodies: Option<bool>,
    state_schema: u32,
    class_schema: u32,
    exporter: Exporter,
    network: String,
    genesis: Hash64,
    params: String,
    schedule: String,
    profile: Hash64,
    predecessor: Hash64,
    roots: Roots,
    pages: Vec<pages::Page>,
}

fn declared<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(input: D) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

impl Manifest {
    // Both import and independently reviewed exports name a complete
    // generation. A review checks the declarations without fetching pages
    // or accepting the export as a substitute for selected native replay.
    fn inventory(&self, limit: u64) -> io::Result<u64> {
        self.exporter.validate()?;
        self.layout()?;
        let roots = &self.roots;
        if self.version != 1
            || self.state_schema != PALW_STATE_V2_STORE_SCHEMA_VERSION
            || self.class_schema != PALW_CLASS_CARRIAGE_SCHEMA_VERSION
            || roots.timestamp_ms == 0
            || roots.required_source_pairs > roots.source_references
            || [
                roots.block,
                roots.pruning_point,
                roots.pruning_utxo,
                roots.inner,
                roots.palw,
                roots.utxo,
                roots.effective_order,
                roots.certified_index,
                roots.secure_head,
                roots.confirmed_head,
                roots.pending_liabilities,
                roots.retained_material,
            ].contains(&Hash64::default())
        {
            return Err(invalid("incomplete GC2 generation inventory"));
        }
        pages::validate(&self.pages, limit)
    }

    fn layout(&self) -> io::Result<(u16, bool, bool)> {
        use crate::consensus::factory::{LATEST_DB_VERSION, PRE_GC2_COMPACTION_DB_VERSION};
        let (links, deltas, bodies) = match self.db_version {
            // Each absent historical field independently means full rows.
            // Even a partial explicit declaration may never widen v10.
            PRE_GC2_COMPACTION_DB_VERSION => (
                self.max_link_version.unwrap_or_else(legacy_link_version),
                self.multiset_deltas.unwrap_or(false),
                self.packed_bodies.unwrap_or(false),
            ),
            LATEST_DB_VERSION => match (self.max_link_version, self.multiset_deltas, self.packed_bodies) {
                (Some(links), Some(deltas), Some(bodies)) => (links, deltas, bodies),
                _ => return Err(invalid("GC2 v11 manifest omits a storage format declaration")),
            },
            _ => return Err(invalid("unsupported GC2 generation database version")),
        };
        if !supports_generation(self.db_version, links, deltas, bodies) {
            return Err(invalid("GC2 manifest storage formats conflict with the writer version"));
        }
        Ok((links, deltas, bodies))
    }
}

fn legacy_link_version() -> u16 { 2 }

fn supports_generation(db_version: u32, links: u16, deltas: bool, bodies: bool) -> bool {
    use crate::consensus::factory::{LATEST_DB_VERSION, PRE_GC2_COMPACTION_DB_VERSION};
    match db_version {
        PRE_GC2_COMPACTION_DB_VERSION => links == 2 && !deltas && !bodies,
        LATEST_DB_VERSION => matches!(links, 2 | 3),
        _ => false,
    }
}

#[derive(Debug)]
pub(crate) struct Generation {
    manifest: Manifest,
    pub(crate) pin: String,
    mirrors: Vec<PathBuf>,
    remote: Vec<String>,
    protected: Vec<PathBuf>,
    pub(crate) bytes: u64,
    io_rate: u64,
    transfer: OnceLock<pages::Transfer>,
    retries: progress::Retries,
}

impl Recovery {
    pub(super) fn load(&self, params: &Params, profile: Gc2Profile, block: Hash64, sources: &[Source; 4]) -> io::Result<Generation> {
        if !(1..=8).contains(&(self.mirrors.len() + self.https_mirrors.len())) || self.mirrors.iter().any(|path| !path.is_absolute()) {
            return Err(invalid("GC2 recovery needs one to eight local or HTTPS mirror roots"));
        }
        https::validate(&self.https_mirrors)?;
        let raw = kaspa_consensus_core::config::gc2_input::read_pinned_bytes_io(&self.manifest, &self.sha256, pages::MANIFEST_MAX)?;
        let manifest: Manifest = serde_json::from_slice(&raw).map_err(invalid)?;
        let bytes = manifest.inventory(self.max_bytes)?;
        let roots = &manifest.roots;
        if manifest.network != params.net.to_string()
            || manifest.genesis != params.genesis.hash
            || manifest.profile != profile.id()
            || manifest.predecessor != profile.manifest().bootstrap.block
            || roots.block != block
            || roots.blue <= profile.manifest().bootstrap.blue_score
            || !profile.active_at(roots.daa)
        {
            return Err(invalid("GC2 recovery differs from local chain, activation, schema or checkpoint"));
        }
        let mut protected = audit_paths(sources);
        protected.push(self.manifest.clone());
        protected.extend(self.mirrors.iter().cloned());
        Ok(Generation {
            protected,
            io_rate: self.io_bytes_per_second.map_or(64 << 20, std::num::NonZeroU64::get),
            transfer: OnceLock::new(),
            retries: Default::default(),
            manifest,
            pin: self.sha256.to_ascii_lowercase(),
            mirrors: self.mirrors.clone(),
            remote: self.https_mirrors.clone(),
            bytes,
        })
    }
}

/// Capture roots only, never key contents or local custody state.
pub fn audit_paths(sources: &[Source; 4]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for source in sources {
        paths.extend([source.consensus_db.clone(), source.journal.clone(), source.archive.clone()]);
        if let Some(old) = &source.legacy_material {
            paths.extend(old.capture_directories.iter().chain(&old.class_artifacts).cloned());
            for provider in &old.provider_stores {
                paths.extend([provider.file.clone(), provider.ownership_signature.clone()]);
            }
        }
    }
    paths
}

// Check every prefix: even a symlink pointing *out* of a disposable tree
// would itself be lost. Never treat a dangling symlink as a missing directory.
fn resolve(path: &Path, forbidden: Option<&Path>) -> io::Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(invalid("empty GC2 storage path"));
    }
    let absolute = std::env::current_dir()?.join(path);
    let mut prefix = PathBuf::new();
    let mut missing = false;
    for part in absolute.components() {
        use std::path::Component;
        if matches!(part, Component::ParentDir) && missing {
            return Err(invalid("ambiguous GC2 storage path below missing directory"));
        }
        prefix.push(part);
        if forbidden.is_some_and(|root| prefix.starts_with(root)) {
            return Err(invalid("GC2 custody or bootstrap path inside disposable storage"));
        }
        if !missing && matches!(part, Component::Normal(_) | Component::ParentDir) {
            match fs::symlink_metadata(&prefix) {
                Ok(_) => prefix = prefix.canonicalize()?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => missing = true,
                Err(e) => return Err(e),
            }
            if forbidden.is_some_and(|root| prefix.starts_with(root)) {
                return Err(invalid("GC2 custody or bootstrap path resolves inside disposable storage"));
            }
        }
    }
    Ok(prefix)
}

pub fn check_managed_paths(params: &Params, root: &Path, protected: &[PathBuf]) -> io::Result<()> {
    let root = resolve(root, None)?;
    separate(&root, protected)?;
    if let Some(generation) = params.isolated_gc2_profile().and_then(configured) {
        separate(&root, &generation.protected)?;
    }
    Ok(())
}

fn separate(root: &Path, protected: &[PathBuf]) -> io::Result<()> {
    for path in protected {
        resolve(path, Some(root))?;
    }
    Ok(())
}

/// The export tip may differ from its protected pruning point.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReviewTip {
    pub(super) block: Hash64,
    pub(super) timestamp: u64,
    pub(super) daa: u64,
    pub(super) blue: u64,
    pub(super) utxo: Hash64,
    pub(super) evm: Hash64,
    pub(super) inner: Hash64,
    pub(super) palw: Hash64,
    pub(super) liabilities: Hash64,
    pub(super) materials: kaspa_consensus_core::api::Gc2ReviewedMaterialsV3,
    pub(super) predecessor: Hash64,
    pub(super) schedule: String,
    pub(super) certified_index: Hash64,
    pub(super) effective_order: Hash64,
    pub(super) secure_head: Hash64,
    pub(super) confirmed_head: Hash64,
}

/// Offline, read-only cross-check of independently pinned originals.
/// The retained inner root refers to the whole protected PALW state, as
/// in a stop notice. Only a staged replay can establish paid continuity.
pub(super) fn check_review_candidate(
    path:&Path, sha256:&str, target:&kaspa_consensus_core::pq_accounts::trust_anchor::ManifestV1, paid_reference:Hash64,
) -> io::Result<ReviewTip> {
    let raw = kaspa_consensus_core::config::gc2_input::read_pinned_bytes_io(path, sha256, pages::MANIFEST_MAX)?;
    let candidate: Manifest = serde_json::from_slice(&raw).map_err(invalid)?;
    candidate.inventory(u64::MAX)?;
    validate_candidate_roots(&candidate, target, paid_reference)?;
    let roots = &candidate.roots;
    Ok(ReviewTip {
        block: roots.block, timestamp: roots.timestamp_ms, daa: roots.daa, blue: roots.blue,
        utxo: roots.utxo, evm: roots.evm, inner: roots.inner, palw: roots.palw,
        liabilities: roots.pending_liabilities,
        materials: kaspa_consensus_core::api::Gc2ReviewedMaterialsV3 {
            root: roots.retained_material, source_references: roots.source_references, required_source_pairs: roots.required_source_pairs,
        },
        predecessor: candidate.predecessor, schedule: candidate.schedule,
        certified_index: roots.certified_index, effective_order: roots.effective_order,
        secure_head: roots.secure_head, confirmed_head: roots.confirmed_head,
    })
}

fn validate_candidate_roots(
    candidate: &Manifest, target: &kaspa_consensus_core::pq_accounts::trust_anchor::ManifestV1, paid_reference: Hash64,
) -> io::Result<()> {
    let roots = &candidate.roots;
    if roots.daa < target.daa || roots.blue < target.position || paid_reference == Hash64::default()
        || candidate.network != target.network.to_string() || candidate.genesis != target.genesis
        || candidate.params != target.params.to_string() || candidate.profile != target.roots.policy
        || roots.pruning_point != target.block || roots.pruning_utxo != target.roots.utxo
        || roots.certified_index != target.roots.authorization_index || roots.pruning_inner != Some(paid_reference)
        || (roots.block == target.block && (roots.palw != target.roots.state || roots.pending_liabilities != target.roots.liabilities
            || roots.inner != paid_reference || roots.blue != target.position || roots.daa != target.daa
            || roots.evm != target.roots.evm || roots.utxo != target.roots.utxo || roots.retained_material != target.roots.materials))
    {
        return Err(invalid("reviewed generation differs from the protected recovery reference"));
    }
    Ok(())
}

fn installed_settings(params: &Params, expected: &str, schedule: &str) -> bool {
    params.consensus_params_id().to_string() == expected && params.consensus_schedule_id().to_string() == schedule
}

pub fn using_pinned_generation(params: &Params) -> bool {
    params.isolated_gc2_profile().and_then(configured).is_some()
}

impl Generation {
    pub(super) fn protect_trust_input(&mut self, input: &super::trust::Input) -> io::Result<()> {
        if let Some(prior) = input.interrupted_reader()? {
            separate(&prior.evidence, &self.protected)?;
            separate(&input.evidence, &self.protected)?;
        } else {
            separate(&input.evidence.canonicalize()?, &self.protected)?;
        }
        self.protected.extend([input.evidence.clone(), input.manifest.clone()]);
        if let Some(directory) = &input.notice_archive {
            if resolve(directory, None)? != *directory {
                return Err(invalid("noncanonical notice archive path"));
            }
            separate(directory, &self.protected)?;
            self.protected.push(directory.clone());
        }
        let reviews = input.recovery_history.iter().chain(input.recovery_review.iter());
        for review in reviews.clone() {
            self.protected.extend([review.record.clone(), review.manifest.clone(), review.generation.clone()]);
        }
        for review in reviews {
            if let Some(archive) = review.archive() {
                separate(&archive.canonicalize()?, &self.protected)?;
                self.protected.push(archive.to_path_buf());
            }
        }
        Ok(())
    }

    pub(crate) fn check_destination(&self, root: &Path) -> io::Result<()> {
        separate(&root.canonicalize()?, &self.protected)
    }

    // Check the installed schedule at audit and again when opening the DB.
    pub(crate) fn check_config(&self, params: &Params, profile: Gc2Profile) -> io::Result<()> {
        if !installed_settings(params, &self.manifest.params, &self.manifest.schedule)
            || self.manifest.profile != profile.id()
            || params.isolated_gc2_profile() != Some(profile)
        {
            return Err(invalid("GC2 generation differs from installed params or activation schedule"));
        }
        Ok(())
    }
    pub(crate) fn block(&self) -> Hash64 {
        self.manifest.roots.block
    }
    pub(super) fn timestamp(&self) -> u64 {
        self.manifest.roots.timestamp_ms
    }
    pub(crate) fn restore(
        &self, db: &DB, checking: bool, recorder: &mut progress::Recorder<'_>,
        mut confirm: impl FnMut(&mut progress::Recorder<'_>) -> io::Result<()>,
        check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let transfer = pages::restore_with(db, &self.manifest.pages, &self.mirrors, &self.remote, self.io_rate,
            checking, recorder, |recorder, stage, t| recorder.pages(stage, t),
            |recorder, wait, delay| {
                recorder.pause(wait, delay)?;
                confirm(recorder)
            }, check)?;
        let _ = self.transfer.set(transfer);
        Ok(())
    }
    pub(crate) fn verify_inventory(&self, db: &Arc<DB>, profile: Gc2Profile, prefix: &mut pages::VerifiedPrefix, check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
        let (links, deltas, bodies) = self.manifest.layout()?;
        let replay = Some(pages::Replay { profile, headers: DbHeadersStore::new(db.clone(), Empty, Empty), deltas });
        pages::verify_from(db, &self.manifest.pages, self.io_rate, links, replay, bodies, prefix, check)
    }
    pub(crate) fn verify(&self, db: &Arc<DB>, params: &Params, profile: Gc2Profile) -> io::Result<()> {
        if roots(db, params, profile, None)? != self.manifest.roots {
            return Err(invalid("GC2 recovered execution, index, liability or material roots disagree"));
        }
        Ok(())
    }
}

/// This inventory commits the native retention references and reopens the
/// required bodies. Large off-chain TRACE remains with its contractual holders.
pub(crate) fn materials(db: &Arc<DB>, state: &PalwChainStateV2, params: &Params) -> io::Result<(Hash64, u64, u64)> {
    let (mut references, mut required) = (0u64, 0u64);
    let mut hash = Sha3_512::new().chain_update(b"LLMarket/GC2/retained-sources/v1");
    let mut cursor = None;
    let required_body = |id| super::available_body(db, state, id)?
        .ok_or_else(|| invalid("completed GC2 inventory lacks required legacy body"));
    loop {
        let (page, next) = state.qf1_retained_original_page(cursor)?;
        for (claim, block) in page {
            let live = state.qf1_material_required_at_tip(claim)?;
            let clocked = state.qf1_deadlines(claim).is_some();
            let close = if clocked {
                state.qf1_source_close(claim).ok_or_else(|| invalid("missing EXEC retention reference"))?
            } else {
                let original = required_body(block)?;
                let close = required_body(super::legacy_locator(&original, claim)?)?;
                super::check_legacy_pair(state, claim, &original, &close, params)?
            };
            let deadline = state.qf1_retention_end(claim).ok_or_else(|| invalid("missing original retention deadline"))?;
            references = references.checked_add(1).ok_or_else(|| invalid("reference count overflow"))?;
            hash.update(claim.as_byte_slice());
            hash.update(deadline.to_le_bytes());
            hash.update(block.as_byte_slice());
            hash.update(close.as_byte_slice());
            hash.update([u8::from(live)]);
            if live {
                required = required.checked_add(1).ok_or_else(|| invalid("required reference count overflow"))?;
                for id in [block, close] {
                    let source = if clocked {
                        state.qf1_retained_source_body(id)?.ok_or_else(|| invalid("required GC2 source body unavailable"))?
                    } else {
                        required_body(id)?
                    };
                    super::source_payload(db, &source, true)?;
                }
            }
        }
        match next {
            None => break,
            Some(at) if cursor.is_none_or(|last| last < at) => cursor = Some(at),
            _ => return Err(invalid("nonadvancing GC2 material inventory")),
        }
    }
    Ok((Hash64::from_bytes(hash.finalize().into()), references, required))
}

fn roots(
    db: &Arc<DB>, params: &Params, profile: Gc2Profile, export: Option<&mut super::trust::export::Original>,
) -> io::Result<Roots> {
    use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2;
    crate::consensus::storage::check_palw_layout_before_open(db).map_err(availability::completed)?;
    crate::model::stores::qf1_legacy::audit(db)?;
    let meta = PruningMetaStores::new(db.clone(), Empty);
    let session = meta.import_session().map_err(availability::completed)?;
    if session.active.is_some()
        || session.utxos_started
        || session.utxos_imported
        || !meta.try_pruning_utxoset_stable_flag().map_err(availability::completed)?
        || !meta.try_is_anticone_fully_synced().map_err(availability::completed)?
    {
        return Err(invalid("unfinished pruning generation"));
    }
    if super::super::gc2_certificates::DbGc2CertificateArchive::new(db.clone()).publication_pending(profile).map_err(availability::completed)? {
        return Err(invalid("unpublished observations cannot enter a GC2 generation"));
    }
    let row = DbGc2LedgerStore::new(db.clone())
        .virtual_record()
        .map_err(availability::completed)?
        .ok_or_else(|| invalid("no published GC2 execution"))?;
    let virt =
        CachedDbItem::<Arc<VirtualState>>::new(db.clone(), DatabaseStorePrefixes::VirtualState.into()).read().map_err(availability::completed)?;
    row.check_view(profile, &virt).map_err(availability::completed)?;
    let point = row.ledger_tip;
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let header = headers.get_header(point).map_err(availability::completed)?;
    let genesis = headers.get_header(params.genesis.hash).map_err(availability::completed)?;
    if genesis.hash != params.genesis.hash
        || kaspa_consensus_core::hashing::header::hash(&genesis) != genesis.hash
        || DbStatusesStore::new(db.clone(), Empty).get(point).map_err(availability::completed)? != BlockStatus::StatusUTXOValid
    {
        return Err(invalid("GC2 generation lacks its genesis or accepted ledger tip"));
    }
    let accepted = kaspa_consensus_core::palw_gc2::header::PinnedGc2Header::read(profile, &header, point)
        .map_err(|why| invalid(format!("GC2 generation header: {why:?}")))?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid("native state required")) };
    let store = DbPalwStateV2Store::new(db.clone(), Empty)
        .with_uncertified_weightless(params.palw_uncertified_weightless)
        .with_canonical_work_daa(params.palw_canonical_work_daa())
        .with_native39_frontier_context_v1(params);
    // The served pruning table has a different point and can even use a
    // different UTXO mapping. Verify it before loading the tip into memory.
    use super::super::pruning::{DbPruningStore, PruningStoreReader};
    let pruning = DbPruningStore::new(db.clone());
    let pruning_point = pruning.pruning_point().map_err(availability::completed)?;
    if meta.utxoset_position().map_err(availability::completed)? != pruning_point
        || pruning.retention_checkpoint().map_err(availability::completed)? != pruning.retention_period_root().map_err(availability::completed)?
    {
        return Err(invalid("unfinished pruning or GC at recovery source"));
    }
    let pp = headers.get_header(pruning_point).map_err(availability::completed)?;
    if pp.hash != pruning_point || kaspa_consensus_core::hashing::header::hash(&pp) != pruning_point {
        return Err(invalid("recovery pruning header differs"));
    }
    let mut served = kaspa_muhash::MuHash::new_with_scheme(params.utxo_commitment_scheme_at(pp.daa_score));
    for result in meta.utxo_set.iterator() {
        let (outpoint, entry) = result.map_err(availability::iterator)?;
        served.add_utxo(&outpoint, &entry);
    }
    let pruning_utxo = served.finalize();
    if pruning_utxo != pp.utxo_commitment {
        return Err(invalid("served pruning UTXO root differs"));
    }
    let anchor = match export.as_ref() {
        Some(original) => Some(original.anchor),
        None => super::trust::candidate(params)?,
    };
    let pruning_inner = match store.load_pruning_snapshot_retained_v1(&bundle.state).map_err(availability::completed)? {
        Some((at, state)) if at == pruning_point && state.last_point().is_some_and(|p| p.block == at) => {
            let retained = materials(db, &state, params)?.0;
            if let Some(anchor) = anchor {
                // The separately served snapshot has its own protected
                // position. Never substitute the newer live tip for it.
                let roots = kaspa_consensus_core::pq_accounts::trust_anchor::Roots {
                    state: palw_committed_state_root_v2(&state, params),
                    utxo: pruning_utxo,
                    evm: pp.evm_commitment_root,
                    authorization_index: row.certified_index,
                    liabilities: liability_stream(&state, None)?.0,
                    materials: retained,
                    policy: profile.id(),
                };
                let evm = if params.is_evm_active(pp.daa_score) {
                    DbEvmHeaderStore::new(db.clone(), Empty).get(at).map_err(availability::completed)?.commitment_root()
                } else {
                    Hash64::default()
                };
                if anchor.block != at || anchor.position != pp.blue_score || anchor.daa != pp.daa_score
                    || state.selected_rate_clock_ms()? != Some(anchor.rate_clock_ms)
                    || anchor.roots != roots || evm != roots.evm || !profile.active_at(pp.daa_score)
                {
                    return Err(invalid("protected bootstrap position, clocks or roots differ"));
                }
                match export {
                    Some(original) => original.authenticate(pp.timestamp)?,
                    None => super::trust::checked_time(params, pp.timestamp)?,
                }
            }
            Some(state.state_root())
        }
        None if pruning_point == params.genesis.hash && anchor.is_none() => None,
        _ => return Err(invalid("PALW pruning snapshot unavailable at declared point")),
    };
    let (at, state) =
        store.load_tip_cached(&bundle.state).map_err(availability::completed)?.ok_or_else(|| invalid("missing native ledger tip"))?;
    let inner = state.state_root();
    state.check_gc2_configured_state(params).map_err(invalid)?;
    if at != point
        || state.last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some((point, header.daa_score, header.blue_score))
        || store.tip_key().map_err(availability::completed)? != Some((point, inner))
        || palw_committed_state_root_v2(&state, params) != row.parent_palw_commitment
        || header.utxo_commitment != row.parent_utxo_commitment
        || header.evm_commitment_root != row.parent_evm_commitment
    {
        return Err(invalid("GC2 published header, virtual and native state disagree"));
    }
    let evm = if params.is_evm_active(header.daa_score) {
        DbEvmHeaderStore::new(db.clone(), Empty).get(point).map_err(availability::completed)?.commitment_root()
    } else {
        Hash64::default()
    };
    if evm != header.evm_commitment_root {
        return Err(invalid("GC2 executed EVM commitment differs"));
    }
    verify_utxos(db, params, &virt, &header)?;
    let (retained_material, source_references, required_source_pairs) = materials(db, &state, params)?;
    Ok(Roots {
        block: point,
        pruning_point,
        pruning_utxo,
        pruning_inner,
        timestamp_ms: header.timestamp,
        daa: header.daa_score,
        blue: header.blue_score,
        inner,
        palw: row.parent_palw_commitment,
        utxo: header.utxo_commitment,
        evm,
        effective_order: accepted.effective_order(),
        certified_index: row.certified_index,
        secure_head: row.secure_head,
        confirmed_head: row.confirmed_head().ok_or_else(|| invalid("GC2 generation lacks confirmed head"))?,
        pending_liabilities: liability_stream(&state, None)?.0,
        retained_material,
        source_references,
        required_source_pairs,
    })
}

/// Reopen the selected point without borrowing a virtual commitment or a
/// newer scheme. A missing history row can be reacquired during review,
/// while a fully transferred generation must already contain the row.
pub(crate) fn verify_selected_utxo(
    db: &Arc<DB>,
    params: &Params,
    header: &kaspa_consensus_core::header::Header,
    failure: impl FnOnce(kaspa_database::prelude::StoreError) -> io::Error,
) -> io::Result<()> {
    let mut stored = DbUtxoMultisetsStore::new(db.clone(), Empty).get(header.hash).map_err(failure)?;
    if stored.scheme() != params.utxo_commitment_scheme_at(header.daa_score) || stored.finalize() != header.utxo_commitment {
        return Err(invalid("GC2 retained UTXO scheme or selected commitment differs"));
    }
    Ok(())
}

pub(crate) fn verify_utxos(
    db: &Arc<DB>,
    params: &Params,
    virt: &VirtualState,
    header: &kaspa_consensus_core::header::Header,
) -> io::Result<()> {
    use super::super::utxo_set::UtxoSetStoreReader;
    use kaspa_database::prelude::StoreResultExt;
    let set = DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::VirtualUtxoset.into());
    verify_selected_utxo(db, params, header, availability::completed)?;
    let expected = params.utxo_commitment_scheme_at(header.daa_score);
    if virt.multiset.scheme() != params.utxo_commitment_scheme_at(virt.daa_score) {
        return Err(invalid("wrong GC2 selected or virtual UTXO mapping"));
    }
    // At a mapping boundary the virtual and selected lanes cannot be mixed.
    let mut selected = kaspa_muhash::MuHash::new_with_scheme(expected);
    let mut actual = kaspa_muhash::MuHash::new_with_scheme(virt.multiset.scheme());
    for entry in set.iterator() {
        let (point, entry) = entry.map_err(availability::iterator)?;
        actual.add_utxo(&point, &entry);
        if !virt.utxo_diff.add.contains_key(&point) {
            selected.add_utxo(&point, &entry);
        }
    }
    for (point, value) in &virt.utxo_diff.add {
        if UtxoSetStoreReader::get(&set, point).map_err(availability::completed)?.as_ref() != value {
            return Err(invalid("GC2 virtual addition differs from durable UTXO"));
        }
    }
    for (point, value) in &virt.utxo_diff.remove {
        if !virt.utxo_diff.add.contains_key(point) && UtxoSetStoreReader::get(&set, point).optional().map_err(availability::completed)?.is_some() {
            return Err(invalid("removed output remains in GC2 virtual UTXOs"));
        }
        selected.add_utxo(point, value);
    }
    if actual.finalize() != virt.multiset.clone().finalize()
        || selected.finalize() != header.utxo_commitment
    {
        return Err(invalid("GC2 selected or virtual UTXO commitment differs"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Export {
    #[serde(default)]
    trust: Option<super::trust::export::Pin>,
    consensus_db: PathBuf,
    destination: PathBuf,
    #[serde(default)]
    reuse_directory: Option<PathBuf>,
    #[serde(default = "default_export_generations")]
    max_generations: std::num::NonZeroU16,
    max_bytes: u64,
}

fn default_export_generations() -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(2).expect("nonzero backup slots")
}

impl Export {
    /// Read only an operator-selected, stopped consensus generation. This
    /// output is a candidate for independent adoption, never an installed pin.
    pub fn candidate(&self, params: &Params, profile: Gc2Profile) -> io::Result<String> {
        if self.trust.is_some() {
            return Err(invalid("pinned export requires its four-source audit"));
        }
        self.write_candidate(params, profile, None)
    }

    pub fn pinned_origin(&self) -> bool { self.trust.is_some() }

    fn separate_destination(&self, protected: &[PathBuf]) -> io::Result<()> {
        let output = resolve(&self.destination, None)?;
        separate(&output, protected)?;
        for path in protected {
            if output.starts_with(resolve(path, None)?) {
                return Err(invalid("candidate export cannot write into an audited source"));
            }
        }
        Ok(())
    }

    pub(super) fn original(
        &self, params: &Params, profile: Gc2Profile, sources: &[Source; 4],
    ) -> io::Result<super::trust::export::Original> {
        self.separate_destination(&audit_paths(sources))?;
        self.trust.as_ref().ok_or_else(|| invalid("missing pinned export origin"))?.open(params, profile)
    }

    pub(super) fn write_candidate(
        &self, params: &Params, profile: Gc2Profile, mut original: Option<super::trust::export::Original>,
    ) -> io::Result<String> {
        if original.is_some() != self.trust.is_some() { return Err(invalid("mismatched export audit")); }
        let path = self.consensus_db.canonicalize()?;
        if path != self.consensus_db
            || !self.destination.is_absolute()
            || self.destination.starts_with(&path)
            || self.reuse_directory.as_ref().is_some_and(|p| {
                p.canonicalize().ok().as_ref() != Some(p) || !p.is_dir() || p.starts_with(&path) || self.destination.starts_with(p)
            })
            || self.destination.parent().is_none_or(|p| p.canonicalize().ok().as_deref() != Some(p))
        {
            return Err(invalid("GC2 export paths must be canonical and separate"));
        }
        let guard = kaspa_utils::fd_budget::acquire_guard(32).map_err(unavailable)?;
        let mut options = rocksdb::Options::default();
        options.set_max_open_files(32);
        let inner =
            rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, &path, false).map_err(unavailable)?;
        let db = Arc::new(DB::new(inner, guard));
        let roots = roots(&db, params, profile, original.as_mut())?;
        let exporter = Exporter::current()?;
        if self.max_bytes == 0 {
            return Err(invalid("empty GC2 export budget"));
        }
        kaspa_utils::storage_budget::create_generation_directory(&self.destination, self.max_generations)?;
        let (pages, mut space) = pages::export(&db, &self.destination, self.max_bytes, self.reuse_directory.as_deref())?;
        let manifest = Manifest {
            version: 1,
            db_version: crate::consensus::factory::LATEST_DB_VERSION,
            max_link_version: Some(3),
            multiset_deltas: Some(true),
            packed_bodies: Some(true),
            state_schema: PALW_STATE_V2_STORE_SCHEMA_VERSION,
            class_schema: PALW_CLASS_CARRIAGE_SCHEMA_VERSION,
            exporter,
            network: params.net.to_string(),
            genesis: params.genesis.hash,
            params: params.consensus_params_id().to_string(),
            schedule: params.consensus_schedule_id().to_string(),
            profile: profile.id(),
            predecessor: profile.manifest().bootstrap.block,
            roots,
            pages,
        };
        if let Some(source) = &original {
            manifest.inventory(self.max_bytes)?;
            // Check that this candidate could be reviewed. Only the later
            // independent review supplies an approved paid reference.
            let inner = manifest.roots.pruning_inner.ok_or_else(|| invalid("missing protected paid root"))?;
            validate_candidate_roots(&manifest, &source.anchor, inner)?;
        }
        let raw = serde_json::to_vec(&manifest).map_err(invalid)?;
        if raw.len() > pages::MANIFEST_MAX {
            return Err(unavailable("GC2 inventory exceeds local limit"));
        }
        space.ensure(raw.len() as u64).map_err(unavailable)?;
        if let Some(source) = &original { source.confirm()?; }
        let mut file = fs::File::create_new(self.destination.join("manifest.json"))?;
        file.write_all(&raw)?;
        file.sync_all()?;
        fs::File::open(&self.destination)?.sync_all()?;
        fs::File::open(self.destination.parent().ok_or_else(|| invalid("missing GC2 export parent"))?)?.sync_all()?;
        if let Some(source) = &original { source.confirm()?; }
        Ok(faster_hex::hex_string(&Sha256::digest(&raw)))
    }
}

/// A node stopped immediately after the audited predecessor IBD can have
/// no GC2 publication yet. Do not treat an absent sidecar on any other
/// incumbent as permission to restart from scratch.
pub(crate) fn previous_import(
    db: &Arc<DB>,
    params: &Params,
    profile: Gc2Profile,
    virt: &VirtualState,
    meta: &PruningMetaStores,
) -> io::Result<Hash64> {
    use super::super::pruning::{DbPruningStore, PruningStoreReader};
    let audit = installed(profile)?;
    let point = audit.commitments().block;
    let pp = DbPruningStore::new(db.clone());
    if meta.import_session().map_err(availability::completed)?.epoch == 0
        || profile.active_at(virt.daa_score)
        || virt.ghostdag_data.selected_parent != point
        || pp.pruning_point().map_err(availability::completed)? != point
        || meta.utxoset_position().map_err(availability::completed)? != point
        || pp.retention_period_root().map_err(availability::completed)? != pp.retention_checkpoint().map_err(availability::completed)?
        || DbSelectedChainStore::new(db.clone(), Empty).get_tip().map_err(availability::completed)?.1 != point
        || DbStatusesStore::new(db.clone(), Empty).get(point).map_err(availability::completed)? != BlockStatus::StatusUTXOValid
    {
        return Err(unavailable("prior ledger lacks a GC2 publication or completed exact predecessor import"));
    }
    let legacy = audit.legacy.as_ref();
    let PalwConsensusMode::ConsensusV2(bundle) = &legacy.palw_consensus_mode else { return Err(invalid("missing legacy policies")) };
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let genesis = headers.get_header(legacy.genesis.hash).map_err(availability::completed)?;
    let header = headers.get_header(point).map_err(availability::completed)?;
    if genesis.hash != legacy.genesis.hash || kaspa_consensus_core::hashing::header::hash(&genesis) != genesis.hash {
        return Err(invalid("prior generation genesis differs"));
    }
    let store = DbPalwStateV2Store::new(db.clone(), Empty)
        .with_uncertified_weightless(legacy.palw_uncertified_weightless)
        .with_canonical_work_daa(legacy.palw_canonical_work_daa())
        .with_native39_frontier_context_v1(legacy);
    let expected = Some((point, audit.inner_root_v1()));
    if store.tip_key().map_err(availability::completed)? != expected || store.pruning_snapshot_key().map_err(availability::completed)? != expected {
        return Err(invalid("prior predecessor native commitments differ"));
    }
    let (at, state) =
        store.load_tip_retained_v1(&bundle.state).map_err(availability::completed)?.ok_or_else(|| invalid("missing prior native state"))?;
    if at != point {
        return Err(invalid("prior native state differs from predecessor"));
    }
    let mut served = kaspa_muhash::MuHash::new_with_scheme(legacy.utxo_commitment_scheme_at(header.daa_score));
    for row in meta.utxo_set.iterator() {
        let (outpoint, entry) = row.map_err(availability::iterator)?;
        served.add_utxo(&outpoint, &entry);
    }
    let evm = if point != legacy.genesis.hash && legacy.is_evm_active(header.daa_score) {
        Some(DbEvmHeaderStore::new(db.clone(), Empty).get(point).map_err(availability::completed)?.commitment_root())
    } else {
        None
    };
    audit.check_staged_predecessor_v1(db, params, &header, &state, audit.inner_root_v1(), &meta.utxo_set, &served, evm)?;
    verify_utxos(db, legacy, virt, &header)?;
    Ok(point)
}

pub(crate) fn configured(profile: Gc2Profile) -> Option<Arc<Generation>> {
    installed(profile).ok().and_then(|proof| proof.recovery)
}

/// The profile at the captured virtual DAA determines whether publication
/// is mandatory. Neither recovery mode can waive the binding check. Only a
/// pre-activation view without a sidecar can return an absent publication.
pub(crate) fn checked_publication<P, R, T>(
    active: Option<P>, sidecar: Option<R>, check: impl FnOnce(P, R) -> io::Result<T>,
) -> io::Result<Option<T>> {
    match (active, sidecar) {
        (None, None) => Ok(None),
        (Some(profile), Some(row)) => check(profile, row).map(Some),
        _ => Err(invalid("published virtual state lacks its matching GC2 profile/sidecar")),
    }
}

pub(crate) fn status(profile: Gc2Profile) -> serde_json::Value {
    let proof = installed(profile).ok();
    let window = proof.as_ref().and_then(|p| p.window.as_ref()).map(|w| w.bounds());
    let portable = proof.as_ref().and_then(|p| p.recovery.as_ref());
    serde_json::json!({
        "profile":profile.id(),"audited":proof.is_some(),"predecessor":profile.manifest().bootstrap.block,
        "block":portable.map_or(profile.manifest().bootstrap.block,|p|p.block()),
        "timestampMs":window.map(|w|w.0),"expiresExclusiveMs":window.map(|w|w.1),
        "mode":if portable.is_some() {"pinnedGeneration"} else {"predecessorReplay"},
        "stateSchema":portable.map(|p|p.manifest.state_schema),"classSchema":portable.map(|p|p.manifest.class_schema),
        "exporter":portable.map(|p|&p.manifest.exporter),"dbVersion":portable.map(|p|p.manifest.db_version),
        "maxLinkVersion":portable.map(|p|p.manifest.max_link_version.unwrap_or(2)),
        "multisetDeltas":portable.map(|p|p.manifest.multiset_deltas.unwrap_or(false)),
        "packedBodies":portable.map(|p|p.manifest.packed_bodies.unwrap_or(false)),
        "manifestSha256":portable.map(|p|p.pin.as_str()),"inventoryPages":portable.map(|p|p.manifest.pages.len()),
        "localMirrorCount":portable.map(|p|p.mirrors.len()),"httpsMirrorCount":portable.map(|p|p.remote.len()),
        "startupRetriesThisProcess":portable.map(|p|p.retries.status()),
        "transferThisProcess":portable.and_then(|p|p.transfer.get()),"ioBytesPerSecond":portable.map(|p|p.io_rate),
        "inventoryBytes":portable.map(|p|p.bytes),"adoptedRoots":portable.map(|p|&p.manifest.roots),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::utxo_set::UtxoSetStore;
    use kaspa_consensus_core::{
        config::params::{DEVNET_PARAMS, ForkActivation},
        header::Header,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    use kaspa_muhash::{MuHash, MuHashScheme};
    #[test]
    fn candidate_output_must_be_outside_the_audited_journals_and_databases() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().canonicalize().unwrap();
        let journal = root.join("journal");
        fs::create_dir(&journal).unwrap();
        let mut request: Export = serde_json::from_value(serde_json::json!({
            "consensusDb": root.join("db"), "destination": root.join("out"), "maxBytes": 4096
        })).unwrap();
        let sources = [journal.clone(), root.join("db")];
        request.separate_destination(&sources).unwrap();
        request.destination = journal.join("candidate");
        assert!(request.separate_destination(&sources).is_err());
        request.destination = root;
        assert!(request.separate_destination(&sources).is_err());
    }

    #[test]
    fn pinned_candidate_inventory_needs_both_inputs_and_cannot_imply_adoption() {
        let mut request = serde_json::json!({
            "consensusDb": "/db", "destination": "/candidate", "maxBytes": 4096,
            "trust": { "manifest": "/origin", "operatorDigest": Hash64::from_u64_word(1) }
        });
        assert!(serde_json::from_value::<Export>(request.clone()).unwrap().pinned_origin());
        for key in ["manifest", "operatorDigest"] {
            let mut incomplete = request.clone();
            incomplete["trust"].as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Export>(incomplete).is_err());
        }
        request["trust"]["adopt"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Export>(request.clone()).is_err());
        request.as_object_mut().unwrap().remove("trust");
        assert!(!serde_json::from_value::<Export>(request).unwrap().pinned_origin());
    }

    #[test]
    fn installed_inventory_rejects_predecessor_params_and_mixed_schedules() {
        let old = DEVNET_PARAMS;
        let mut current = old.clone();
        current.max_tx_inputs ^= 1;
        current.utxo_commitment_v2 = Some(ForkActivation::new(17));
        let expected = current.consensus_params_id().to_string();
        let schedule = current.consensus_schedule_id().to_string();
        assert!(installed_settings(&current, &expected, &schedule));
        assert!(!installed_settings(&old, &expected, &schedule));
        assert!(!installed_settings(&current, &old.consensus_params_id().to_string(), &schedule));
        assert!(!installed_settings(&current, &expected, &old.consensus_schedule_id().to_string()));
    }
    #[test]
    fn portable_v10_keeps_only_full_rows_and_v11_requires_known_layouts() {
        assert!(supports_generation(10, legacy_link_version(), false, false));
        assert!(!supports_generation(10, 3, false, false));
        assert!(!supports_generation(10, 2, true, false));
        assert!(!supports_generation(10, 2, false, true));
        assert!(supports_generation(11, 3, true, true));
        assert!(!supports_generation(11, 4, false, false));
        for version in [9, 12] {
            assert!(!supports_generation(version, 2, false, false));
        }
    }

    #[test]
    fn portable_manifest_requires_complete_v11_declarations_and_rejects_v10_relabeling() {
        let hash = Hash64::from_u64_word(42);
        let mut raw = serde_json::json!({
            "version":1, "dbVersion":10, "stateSchema":1, "classSchema":1,
            "exporter":{"packageVersion":"1", "commit":"a".repeat(40), "binarySha256":"b".repeat(64)},
            "network":"fixture", "genesis":hash, "params":"p", "schedule":"s", "profile":hash,
            "predecessor":hash, "pages":[], "roots":{
                "block":hash, "timestampMs":1, "daa":2, "blue":3, "pruningPoint":hash, "pruningUtxo":hash,
                "inner":hash, "palw":hash, "utxo":hash, "evm":hash, "effectiveOrder":hash,
                "certifiedIndex":hash, "secureHead":hash, "confirmedHead":hash, "pendingLiabilities":hash,
                "retainedMaterial":hash, "sourceReferences":4, "requiredSourcePairs":4
            }
        });
        let layout = |value: &serde_json::Value| {
            serde_json::from_value::<Manifest>(value.clone()).map_err(invalid)?.layout()
        };
        assert_eq!(layout(&raw).unwrap(), (2, false, false));
        raw["dbVersion"] = 11.into();
        assert!(layout(&raw).is_err());
        raw["maxLinkVersion"] = 3.into();
        raw["multisetDeltas"] = true.into();
        raw["packedBodies"] = true.into();
        assert_eq!(layout(&raw).unwrap(), (3, true, true));
        for field in ["maxLinkVersion", "multisetDeltas", "packedBodies"] {
            let mut missing = raw.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(layout(&missing).is_err());
            missing[field] = serde_json::Value::Null;
            assert!(layout(&missing).is_err());
            missing["dbVersion"] = 10.into();
            assert!(serde_json::from_value::<Manifest>(missing).is_err());
        }
        raw["dbVersion"] = 10.into();
        assert!(layout(&raw).is_err());
        raw["maxLinkVersion"] = 2.into();
        raw["multisetDeltas"] = false.into();
        raw["packedBodies"] = false.into();
        for mask in 1..7 {
            let mut partial = raw.clone();
            for (index, name) in ["maxLinkVersion", "multisetDeltas", "packedBodies"].iter().enumerate() {
                if mask & (1 << index) != 0 {
                    partial.as_object_mut().unwrap().remove(*name);
                }
            }
            assert_eq!(layout(&partial).unwrap(), (2, false, false));
            let mut forbidden = partial.clone();
            let (field, value) = if mask & 1 == 0 {
                ("maxLinkVersion", serde_json::json!(3))
            } else if mask & 2 == 0 {
                ("multisetDeltas", serde_json::json!(true))
            } else {
                ("packedBodies", serde_json::json!(true))
            };
            forbidden[field] = value;
            assert!(layout(&forbidden).is_err());
            partial["dbVersion"] = 11.into();
            assert!(layout(&partial).is_err());
        }
        for version in [9, 12] {
            let mut unsupported = raw.clone();
            unsupported["dbVersion"] = version.into();
            assert!(layout(&unsupported).is_err());
        }
        assert_eq!(layout(&raw).unwrap(), (2, false, false));
        raw["dbVersion"] = 11.into();
        assert_eq!(layout(&raw).unwrap(), (2, false, false));
    }

    #[cfg(unix)]
    #[test]
    fn export_generation_limit_counts_interrupted_and_complete_siblings() {
        use kaspa_utils::storage_budget::create_generation_directory;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let mut config = serde_json::json!({"consensusDb":"/db", "destination":root.join("candidate"), "maxBytes":4096});
        let export: Export = serde_json::from_value(config.clone()).unwrap();
        assert_eq!(export.max_generations.get(), 2);
        config["maxGenerations"] = 0.into();
        assert!(serde_json::from_value::<Export>(config.clone()).is_err());
        let old = root.join("old");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("manifest.json"), b"pinned").unwrap();
        create_generation_directory(&export.destination, export.max_generations).unwrap();
        let next = root.join("next");
        let err = create_generation_directory(&next, export.max_generations).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(!next.exists());
        assert!(export.destination.is_dir());
        assert_eq!(fs::read(old.join("manifest.json")).unwrap(), b"pinned");
        config["maxGenerations"] = 3.into();
        let raised: Export = serde_json::from_value(config).unwrap();
        create_generation_directory(&next, raised.max_generations).unwrap();
        std::os::unix::fs::symlink(&old, root.join("alias")).unwrap();
        assert!(create_generation_directory(&root.join("more"), std::num::NonZeroU16::MAX).is_err());
    }

    #[test]
    fn candidate_requires_complete_unambiguous_binary_metadata() {
        let mut id = Exporter { package_version: "1.2.3-test+1".into(), commit: "a".repeat(40), binary_sha256: "3".repeat(64) };
        id.validate().unwrap();
        id.commit.truncate(7);
        assert!(id.validate().is_err());
        id.commit = "b".repeat(40);
        id.binary_sha256 = "0".repeat(64);
        assert!(id.validate().is_err());
        id.binary_sha256 = "f".repeat(64);
        id.package_version.push('\n');
        assert!(id.validate().is_err());
    }

    #[test]
    fn recovery_never_reclaims_a_managed_audit_or_journal_path() {
        let root = Path::new("/node/consensus");
        for protected in ["/node/consensus", "/node/consensus/consensus-001", "/node/consensus/consensus-002/holder/journal"] {
            assert!(separate(root, &[protected.into()]).is_err());
        }
        assert!(separate(root, &["/node/consensus-history/consensus-001".into(), "/node/journal".into()]).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn missing_custody_and_aliases_cannot_enter_spill_or_generations() {
        use std::os::unix::fs::symlink;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let base = dir.path().canonicalize().unwrap();
        let managed = base.join("storage-tmp");
        let custody = base.join("custody");
        fs::create_dir(&custody).unwrap();
        assert!(separate(&managed, &[managed.join("new/journal")]).is_err());
        assert!(separate(&managed, &[base.join("absent/../storage-tmp")]).is_err());
        symlink(&managed, base.join("alias")).unwrap();
        let pending = base.join("alias/new/exposure");
        assert!(separate(&managed, std::slice::from_ref(&pending)).is_err());
        fs::create_dir(&managed).unwrap();
        assert!(separate(&managed, &[pending]).is_err());
        symlink(&custody, managed.join("out")).unwrap();
        assert!(separate(&managed, &[managed.join("out/key")]).is_err());
        assert!(separate(&managed, &[custody.join("new/journal")]).is_ok());
    }

    #[test]
    fn cold_gc2_reopen_requires_the_physical_coins_outside_the_virtual_delta() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db =
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(dir.path().join("db")).build().unwrap();
        let params = DEVNET_PARAMS;
        let mut header = Header::from_precomputed_hash(Hash64::from_u64_word(7), vec![Hash64::from_u64_word(6)]);
        header.daa_score = 9;
        let point = TransactionOutpoint::new(Hash64::from_u64_word(15), 1);
        let coin = UtxoEntry::new(10, Default::default(), 8, false);
        let mut selected = MuHash::new_with_scheme(params.utxo_commitment_scheme_at(header.daa_score));
        selected.add_utxo(&point, &coin);
        header.utxo_commitment = selected.clone().finalize();
        let mut batch = rocksdb::WriteBatch::default();
        DbUtxoMultisetsStore::new(db.clone(), Empty).set_batch(&mut batch, header.hash, selected).unwrap();
        db.write(batch).unwrap();
        let mut view =
            VirtualState { daa_score: 10, multiset: MuHash::new_with_scheme(params.utxo_commitment_scheme_at(10)), ..Default::default() };
        view.multiset.add_utxo(&point, &coin);
        let check = || verify_utxos(&db, &params, &view, &header);
        let mut table = DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::VirtualUtxoset.into());
        // The publication, selected commitment and empty overlay are
        // unchanged for all three attempts. Only the physical row varies.
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::InvalidData);
        table.write_many(&[(point, UtxoEntry::new(11, Default::default(), 8, false))]).unwrap();
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::InvalidData);
        table.write_many(&[(point, coin)]).unwrap();
        check().unwrap();
    }

    #[test]
    fn selected_and_virtual_commitments_cross_activation_without_retagging() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db =
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(dir.path().join("db")).build().unwrap();
        let mut params = DEVNET_PARAMS;
        params.utxo_commitment_v2 = Some(ForkActivation::new(10));
        let mut header = Header::from_precomputed_hash(Hash64::from_u64_word(7), vec![Hash64::from_u64_word(6)]);
        header.daa_score = 9;
        let key = TransactionOutpoint::new(Hash64::from_u64_word(15), 1);
        let old = UtxoEntry::new(10, Default::default(), 8, false);
        let new = UtxoEntry::new(11, Default::default(), 10, false);
        let mut selected = MuHash::new_with_scheme(MuHashScheme::LegacyV1);
        selected.add_utxo(&key, &old);
        header.utxo_commitment = selected.clone().finalize();
        let mut batch = rocksdb::WriteBatch::default();
        DbUtxoMultisetsStore::new(db.clone(), Empty).set_batch(&mut batch, header.hash, selected).unwrap();
        db.write(batch).unwrap();
        verify_selected_utxo(&db, &params, &header, crate::consensus::reader_store_io_error).unwrap();
        let mut other = header.clone();
        other.daa_score = 10;
        assert!(verify_selected_utxo(&db, &params, &other, crate::consensus::reader_store_io_error).is_err());
        other = header.clone();
        other.utxo_commitment = Hash64::default();
        assert!(verify_selected_utxo(&db, &params, &other, crate::consensus::reader_store_io_error).is_err());
        other.hash = Hash64::from_u64_word(8);
        let missing = verify_selected_utxo(&db, &params, &other, crate::consensus::reader_store_io_error).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        let mut view =
            VirtualState { daa_score: 10, multiset: MuHash::new_with_scheme(MuHashScheme::Shake256V2), ..Default::default() };
        view.multiset.add_utxo(&key, &new);
        view.utxo_diff.remove.insert(key, old);
        view.utxo_diff.add.insert(key, new);
        DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::VirtualUtxoset.into()).write_diff(&view.utxo_diff).unwrap();
        verify_utxos(&db, &params, &view, &header).unwrap();
        view.daa_score = 9;
        assert!(verify_utxos(&db, &params, &view, &header).is_err());
        view.daa_score = 10;
        view.utxo_diff.remove.clear();
        assert!(verify_utxos(&db, &params, &view, &header).is_err());
    }
}
