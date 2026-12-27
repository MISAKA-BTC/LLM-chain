//! Producer-only original public Flat projection. These files contain no private checkpoint or
//! step tensor. Their native EOF hash, not their pathname/header, authorizes any verifier use.
use kaspa_consensus_core::{Hash64, palw_backend::PalwExecutionBackendV1};
use std::{
    fs::{File, OpenOptions},
    io::BufWriter,
    path::{Path, PathBuf},
};

pub(crate) enum FlatSourceScheduleV1 {
    Wait,
    Nominate { source_id: Hash64 },
    Ready { signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2 },
    Collect,
}

/// Consume only authenticated native session state; network/cache absence is never conviction.
/// If semantic work advances early, the native retained stage must still preserve every
/// original custodian's paid obligation until collection. No clock is rederived here.
pub(crate) fn request_v1(
    session: &kaspa_consensus_core::palw_flat_constraint_stream_v1::PalwFlatConstraintSourceSessionV1,
    now: u64,
) -> Result<FlatSourceScheduleV1, String> {
    if now < session.reserved_daa {
        return Err("Flat source snapshot precedes original paid reservation".into());
    }
    if !session.collected_v1() && now >= session.collection_due_daa_v1() && now < session.collect_until_daa {
        return Ok(FlatSourceScheduleV1::Collect);
    }
    if let Some(signer) = session.ready_signer_v1() {
        return Ok(FlatSourceScheduleV1::Ready { signer });
    }
    if now < session.nomination_until_daa && session.needs_nomination_v1() {
        return Ok(FlatSourceScheduleV1::Nominate { source_id: session.source_id });
    }
    Ok(FlatSourceScheduleV1::Wait)
}

/// Producer/explicit Valid-custodian response from its own original public sidecar or bounded
/// capture range. The caller holds host guards and retains this reader across bounded polls.
pub(crate) fn answer_v1(
    session: &kaspa_consensus_core::palw_flat_constraint_stream_v1::PalwFlatConstraintSourceSessionV1,
    signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    now: u64,
    reader: &mut dyn kaspa_consensus_core::palw_backend::PalwFlatPublicSourceReaderV1,
) -> Result<Option<kaspa_consensus_core::palw_flat_constraint_stream_v1::PalwFlatConstraintSourceAnswerV1>, String> {
    use kaspa_consensus_core::palw_flat_constraint_stream_v1::{
        PalwFlatConstraintCursorV1 as Cursor, PalwFlatConstraintSourceAnswerV1,
    };
    if now < session.reserved_daa || session.response_deadline_v1(&signer).is_none_or(|until| now >= until) || session.collected_v1() {
        return Ok(None);
    }
    let cursor = session.slot_cursor_v1(&signer)?;
    if matches!(cursor, Cursor::Complete | Cursor::Nominate) {
        return Ok(None);
    }
    let Some(action) = reader.poll_v1(cursor)? else {
        return Ok(None);
    };
    action.check_wire_v1()?;
    Ok(Some(PalwFlatConstraintSourceAnswerV1 { answerer: signer, source_id: session.source_id, cursor, action }))
}

pub(crate) fn path_v1(dir: &Path, claim: Hash64) -> PathBuf {
    dir.join(format!("{claim}.flat-public"))
}

/// The claim's generic public Float32 sidecar (`palw_float_constraint_source_v1`'s format).
pub(crate) fn float_path_v1(dir: &Path, claim: Hash64) -> PathBuf {
    dir.join(format!("{claim}.float-public"))
}

pub(crate) enum FloatSourceScheduleV1 {
    Wait,
    Nominate { source_id: Hash64 },
    Ready { signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2 },
    Collect,
}

/// The greedy Float32 owner's next move, from authenticated native session state only (the
/// Flat schedule's rule: collection first, then a ready slot, then nomination).
pub(crate) fn float_request_v1(
    session: &kaspa_consensus_core::palw_float_constraint_source_v1::PalwFloatConstraintSourceSessionV1,
    now: u64,
) -> Result<FloatSourceScheduleV1, String> {
    if now < session.reserved_daa {
        return Err("Float32 source snapshot precedes original paid reservation".into());
    }
    if !session.collected_v1() && now >= session.collection_due_daa_v1() && now < session.collect_until_daa {
        return Ok(FloatSourceScheduleV1::Collect);
    }
    if let Some(signer) = session.ready_signer_v1() {
        return Ok(FloatSourceScheduleV1::Ready { signer });
    }
    if now < session.nomination_until_daa && session.needs_nomination_v1() {
        return Ok(FloatSourceScheduleV1::Nominate { source_id: session.source_id });
    }
    Ok(FloatSourceScheduleV1::Wait)
}

/// A custodian's next Float32 answer from its own public reader (sidecar or backend projection).
pub(crate) fn float_answer_v1(
    session: &kaspa_consensus_core::palw_float_constraint_source_v1::PalwFloatConstraintSourceSessionV1,
    signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    now: u64,
    reader: &mut dyn kaspa_consensus_core::palw_backend::PalwFloatPublicSourceReaderV1,
) -> Result<Option<kaspa_consensus_core::palw_float_constraint_source_v1::PalwFloatSourceAnswerV1>, String> {
    use kaspa_consensus_core::palw_float_constraint_source_v1::{PalwFloatSourceAnswerV1, PalwFloatSourceCursorV1 as Cursor};
    if now < session.reserved_daa || session.response_deadline_v1(&signer).is_none_or(|until| now >= until) || session.collected_v1() {
        return Ok(None);
    }
    let cursor = session.slot_cursor_v1(&signer)?;
    if matches!(cursor, Cursor::Complete | Cursor::Nominate) {
        return Ok(None);
    }
    let Some(action) = reader.poll_v1(cursor, session.nomination_v1().map(|(position, _)| position))? else {
        return Ok(None);
    };
    action.check_wire_v1()?;
    Ok(Some(PalwFloatSourceAnswerV1 { answerer: signer, source_id: session.source_id, cursor, action }))
}

/// The Float32 twin of [`retain_v1`]: the backend projects its run's public f32 rows into the
/// generic sidecar, or answers `false` (it retains none — every in-node backend today).
pub(crate) fn retain_float_v1(
    dir: &Path,
    claim: Hash64,
    backend: &dyn PalwExecutionBackendV1,
    capture: &[u8],
) -> Result<bool, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = float_path_v1(dir, claim);
    let partial = path.with_extension("float-public.partial");
    let mut cleanup = PartialV1(Some(partial.clone()));
    let file = OpenOptions::new().write(true).create(true).truncate(true).open(&partial).map_err(|e| e.to_string())?;
    let mut writer = BufWriter::with_capacity(16_384, file);
    if !backend.write_float_public_source_v1(capture, &mut writer)? {
        return Ok(false);
    }
    let file = writer.into_inner().map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
    cleanup.0 = None;
    File::open(dir).and_then(|dir| dir.sync_all()).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Call off the async runtime under the producer's already-held FullSeat reservation, before
/// publishing the original claim. The backend projects from that run's capture, never executes.
pub(crate) fn retain_v1(dir: &Path, claim: Hash64, backend: &dyn PalwExecutionBackendV1, capture: &[u8]) -> Result<bool, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = path_v1(dir, claim);
    let partial = path.with_extension("flat-public.partial");
    let mut cleanup = PartialV1(Some(partial.clone()));
    let file = OpenOptions::new().write(true).create(true).truncate(true).open(&partial).map_err(|e| e.to_string())?;
    let mut writer = BufWriter::with_capacity(16_384, file);
    if !backend.write_flat_public_source_v1(capture, &mut writer)? {
        return Ok(false);
    }
    let file = writer.into_inner().map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
    cleanup.0 = None;
    File::open(dir).and_then(|dir| dir.sync_all()).map_err(|e| e.to_string())?;
    Ok(true)
}
/// Remove one claim's shared original public projection. The native caller supplies the exact
/// accepted claim-wide union and the irreversible pruning clock; a path or mtime never does.
/// The store freezes such an expired union, so no later accepted lease can resurrect it.
pub(crate) fn gc_shared_claim_v1(dir: &Path, claim: Hash64, material_until: u64, irreversible_daa: u64) -> Result<bool, String> {
    if irreversible_daa <= material_until {
        return Ok(false);
    }
    let path = path_v1(dir, claim);
    let float = float_path_v1(dir, claim);
    for victim in [path.with_extension("flat-public.partial"), path, float.with_extension("float-public.partial"), float] {
        match std::fs::remove_file(&victim) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("shared public projection {}: {e}", victim.display())),
        }
    }
    match File::open(dir).and_then(|dir| dir.sync_all()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) type CacheGcCursorV1 = Option<(u64, Hash64)>;
type CacheGcPageV1<L> = (Hash64, u64, Vec<L>, CacheGcCursorV1);

/// Only the cursor survives between ticks. An expired lease is frozen by the
/// native store, but a database swap can replace it with a protected lease.
/// Re-read exactly one row inside the active database and pruning guards.
/// No worker queue, await or manager re-entry separates that read from unlink.
pub(crate) fn gc_one_v1<L: Copy + Eq>(
    manager: &kaspa_consensusmanager::ConsensusManager,
    consensus: &dyn kaspa_consensus_core::api::ConsensusApi,
    read: impl Fn() -> Result<CacheGcPageV1<L>, String>,
    deadline: impl FnOnce(L) -> Result<u64, String>,
    remove: impl FnOnce(L, u64) -> Result<bool, String>,
    acknowledge: impl FnOnce(L) -> Result<bool, String>,
) -> (CacheGcCursorV1, Result<(), String>) {
    let (point, daa, rows, next) = match read() {
        Ok(page) => page,
        Err(error) => return (None, Err(error)),
    };
    let lease = match rows.as_slice() {
        [] => return (next, Ok(())),
        [lease] => *lease,
        _ => return (None, Err("native cache GC page exceeds one requested row".into())),
    };
    let confirmed = manager.try_current_cache_gc_v1(consensus, || -> Result<bool, String> {
        let (current, irreversible, live, _) = read()?;
        if point != current || daa != irreversible || live.as_slice() != [lease] || irreversible <= deadline(lease)? {
            return Ok(false);
        }
        if remove(lease, irreversible)? {
            return acknowledge(lease);
        }
        // An incomplete scope remains eligible on the next sweep. Let later
        // scopes advance even if one directory takes many bounded slices.
        Ok(true)
    });
    match confirmed {
        Some(Ok(true)) => (next, Ok(())),
        Some(Err(error)) => (next, Err(error)),
        None | Some(Ok(false)) => (None, Ok(())),
    }
}

#[derive(Default)]
pub(crate) struct SharedClaimCacheGcV1 {
    after: CacheGcCursorV1,
}

impl SharedClaimCacheGcV1 {
    pub(crate) async fn tick_v1(
        &mut self,
        manager: &std::sync::Arc<kaspa_consensusmanager::ConsensusManager>,
        session: &kaspa_consensusmanager::ConsensusProxy,
        directory: &Path,
    ) -> Result<(), String> {
        let after = self.after;
        let manager = manager.clone();
        let directory = directory.to_path_buf();
        let (next, result) = session.clone().spawn_blocking(move |c| {
            gc_one_v1(
                &manager,
                c,
                || {
                    let page = c.palw_shared_claim_cache_gc_page_v1(after, 1)?;
                    Ok((page.pruning_block, page.irreversible_daa, page.leases, page.next))
                },
                |lease| lease.check_v1().map(|()| lease.material_until_daa),
                |lease, daa| gc_shared_claim_v1(&directory, lease.claim, lease.material_until_daa, daa),
                |lease| c.palw_shared_claim_cache_gc_ack_v1(lease),
            )
        }).await;
        self.after = next;
        result
    }
}

/// A producer's projection written before its carrier is built. Dropped without `keep`, the
/// files are removed: no accepted claim exists, so no native lease would ever retire them.
/// Only a fresh claim (the canonical builder's new random job nonce) may own this guard.
pub(crate) struct UnpublishedProjectionV1(Option<(PathBuf, PathBuf)>);
impl UnpublishedProjectionV1 {
    pub(crate) fn new(dir: &Path, claim: Hash64) -> Self {
        Self(Some((path_v1(dir, claim), float_path_v1(dir, claim))))
    }
    pub(crate) fn keep(&mut self) {
        self.0 = None;
    }
}
impl Drop for UnpublishedProjectionV1 {
    fn drop(&mut self) {
        if let Some((path, float)) = self.0.take() {
            let _ = std::fs::remove_file(path.with_extension("flat-public.partial"));
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(float.with_extension("float-public.partial"));
            let _ = std::fs::remove_file(float);
        }
    }
}

struct PartialV1(Option<PathBuf>);
impl Drop for PartialV1 {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
pub(crate) mod gc_fixture_v1 {
    use super::*;
    use kaspa_consensus_core::palw_prefix_history_v1::*;
    use std::{collections::VecDeque, sync::Mutex};

    #[derive(Default)]
    pub(crate) struct Native {
        pub shared: Mutex<VecDeque<PalwSharedClaimCacheGcPageV1>>,
        pub staged: Mutex<VecDeque<PalwStagedCacheGcPageV1>>,
        pub acknowledgements: Mutex<Vec<Hash64>>,
    }

    impl kaspa_consensusmanager::ConsensusCtl for Native {
        fn start(&self) -> Vec<std::thread::JoinHandle<()>> { vec![] }
        fn stop(&self) {}
        fn make_active(&self) {}
    }

    impl kaspa_consensus_core::api::ConsensusApi for Native {
        fn palw_shared_claim_cache_gc_page_v1(
            &self, _: CacheGcCursorV1, limit: usize,
        ) -> Result<PalwSharedClaimCacheGcPageV1, String> {
            assert_eq!(limit, 1);
            self.shared.lock().unwrap().pop_front().ok_or_else(|| "IBD in progress".into())
        }

        fn palw_staged_cache_gc_page_v1(
            &self, _: CacheGcCursorV1, limit: usize,
        ) -> Result<PalwStagedCacheGcPageV1, String> {
            assert_eq!(limit, 1);
            self.staged.lock().unwrap().pop_front().ok_or_else(|| "IBD in progress".into())
        }

        fn palw_shared_claim_cache_gc_ack_v1(&self, lease: PalwSharedClaimCacheLeaseV1) -> Result<bool, String> {
            self.acknowledgements.lock().unwrap().push(lease.claim);
            Ok(true)
        }

        fn palw_staged_cache_gc_ack_v1(&self, lease: PalwStagedCacheLeaseV1) -> Result<bool, String> {
            self.acknowledgements.lock().unwrap().push(lease.seed_id);
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn shared_gc_rechecks_point_clock_and_reprotection_before_unlink() {
        use kaspa_consensus_core::palw_prefix_history_v1::{PalwSharedClaimCacheGcPageV1, PalwSharedClaimCacheLeaseV1};
        use std::sync::Arc;
        let native = Arc::new(gc_fixture_v1::Native::default());
        let manager = Arc::new(kaspa_consensusmanager::ConsensusManager::from_consensus(native.clone()));
        let session = manager.consensus().unguarded_session();
        let dir = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(7);
        let path = path_v1(dir.path(), claim);
        std::fs::write(&path, b"protected").unwrap();
        let page = |block, irreversible_daa, material_until_daa| PalwSharedClaimCacheGcPageV1 {
            pruning_block: Hash64::from_u64_word(block),
            irreversible_daa,
            leases: vec![PalwSharedClaimCacheLeaseV1 { claim, material_until_daa }],
            next: None,
        };
        let grant = page(1, 201, 200);
        let mut gc = SharedClaimCacheGcV1::default();
        for current in [page(2, 201, 200), page(1, 200, 200), page(1, 201, 250), page(1, 201, 199)] {
            native.shared.lock().unwrap().extend([grant.clone(), current]);
            gc.tick_v1(&manager, &session, dir.path()).await.unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"protected");
            assert!(native.acknowledgements.lock().unwrap().is_empty());
        }
        native.shared.lock().unwrap().push_back(grant.clone());
        assert!(gc.tick_v1(&manager, &session, dir.path()).await.is_err());
        assert!(path.exists());
        native.shared.lock().unwrap().extend([grant.clone(), grant]);
        gc.tick_v1(&manager, &session, dir.path()).await.unwrap();
        assert!(!path.exists());
        assert_eq!(*native.acknowledgements.lock().unwrap(), vec![claim]);
    }

    #[test]
    fn shared_projection_gc_needs_strictly_irreversible_expiry_and_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(7);
        let other = Hash64::from_u64_word(8);
        std::fs::write(path_v1(directory.path(), claim), b"projection").unwrap();
        std::fs::write(path_v1(directory.path(), claim).with_extension("flat-public.partial"), b"partial").unwrap();
        std::fs::write(path_v1(directory.path(), other), b"another claim").unwrap();
        assert!(!gc_shared_claim_v1(directory.path(), claim, 200, 200).unwrap());
        assert!(path_v1(directory.path(), claim).exists());
        assert!(gc_shared_claim_v1(directory.path(), claim, 200, 201).unwrap());
        assert!(!path_v1(directory.path(), claim).exists());
        assert!(!path_v1(directory.path(), claim).with_extension("flat-public.partial").exists());
        assert!(path_v1(directory.path(), other).exists(), "only the literal expired claim is retired");
        assert!(gc_shared_claim_v1(directory.path(), claim, 200, 201).unwrap(), "a repeated GC after a lost ACK is a no-op");
    }
    #[test]
    fn an_unbuilt_carrier_leaves_no_orphan_projection_but_a_built_one_keeps_it() {
        let directory = tempfile::tempdir().unwrap();
        let (refused, built) = (Hash64::from_u64_word(9), Hash64::from_u64_word(10));
        let unbuilt = UnpublishedProjectionV1::new(directory.path(), refused);
        let mut kept = UnpublishedProjectionV1::new(directory.path(), built);
        std::fs::write(path_v1(directory.path(), refused), b"projection").unwrap();
        std::fs::write(path_v1(directory.path(), built), b"projection").unwrap();
        drop(unbuilt);
        kept.keep();
        drop(kept);
        assert!(!path_v1(directory.path(), refused).exists());
        assert!(path_v1(directory.path(), built).exists());
    }
    #[test]
    fn projection_failure_removes_both_formats_and_partial_writes() {
        let directory = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(11);
        let flat = path_v1(directory.path(), claim);
        let float = float_path_v1(directory.path(), claim);
        for failed_after in 1..=4 {
            let result = (|| -> Result<(), String> {
                let _projection = UnpublishedProjectionV1::new(directory.path(), claim);
                for (index, path) in
                    [&flat, &flat.with_extension("flat-public.partial"), &float, &float.with_extension("float-public.partial")]
                        .into_iter()
                        .enumerate()
                {
                    std::fs::write(path, b"unfinished projection").unwrap();
                    if index + 1 == failed_after {
                        return Err("backend projection or header refused".into());
                    }
                }
                Ok(())
            })();
            assert!(result.is_err());
            for path in [&flat, &flat.with_extension("flat-public.partial"), &float, &float.with_extension("float-public.partial")] {
                assert!(!path.exists(), "a failed publication cannot leave {} without a native lease", path.display());
            }
        }
    }
    #[test]
    fn projected_path_is_literal_claim_scoped_not_private_state_scoped() {
        let claim = Hash64::from_u64_word(7);
        assert_eq!(path_v1(Path::new("retained"), claim), Path::new("retained").join(format!("{claim}.flat-public")));
        assert_ne!(path_v1(Path::new("retained"), claim), path_v1(Path::new("retained"), Hash64::from_u64_word(8)));
    }
}
