//! Full G14 and GateC replay with observed CCU and original-role journals.
use super::{
    common_keys::read_operator_seed, exec_input::registered_audit::replay_selected_minimal_facts,
    gc2_panel_vote::worker_configuration_id, stable_import_epoch, successor_dealer::common::retain_once,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    palw_minimal_review_v1::{
        self as review, MinimalAllocationV1, MinimalCandidateV1, MinimalReplayApprovalV1, ReplayVerdictV1, ReviewRoleV1,
        SelectedMinimalWorkV1,
    },
    palw_state_v2::PalwBondKeyV2,
};
use libcrux_ml_dsa::ml_dsa_87;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MinimalReviewSettingsV2 {
    pub version: u16,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub operator: Hash64,
    pub worker_seed: PathBuf,
    pub model: PathBuf,
}
#[derive(Clone, Debug)]
pub struct SignedMinimalApprovalV1 {
    pub claim: Hash64,
    pub role: ReviewRoleV1,
    pub allocation: Hash64,
    pub payload: Vec<u8>,
}
pub enum MinimalReviewPoll {
    Pending,
    Mismatch { diagnostic: String, first_observation: bool, persistence_error: Option<io::ErrorKind> },
    Approved(SignedMinimalApprovalV1),
}
#[derive(Clone, Debug)]
pub struct MinimalWorkerScopeV1 {
    pub worker_configuration: Hash64,
    pub duty: Hash64,
    pub binding: Hash64,
    pub worker_key: [u8; 2592],
    pub admitted_daa: u64,
    pub tip: Hash64,
    pub import_epoch: u64,
    pub signed_bytes: u64,
}
#[derive(Clone, PartialEq, Eq)]
struct Scope {
    source: SelectedMinimalWorkV1,
    allocation: MinimalAllocationV1,
    candidate: MinimalCandidateV1,
    execution_anchor: Hash64,
}
/// Local unsigned diagnostic. Public openings and a native Court relation
/// are required separately before a discrepancy can justify a Court action.
#[derive(Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
struct MismatchContext {
    genesis: Hash64,
    source: SelectedMinimalWorkV1,
    execution_anchor: Hash64,
    role: ReviewRoleV1,
    allocation: Hash64,
    operator: Hash64,
    panel: Hash64,
    original_deadline_ms: u64,
    original_deadline_daa: u64,
    liability_lot: u64,
    responsibility_source: PalwBondKeyV2,
}
#[derive(BorshDeserialize, BorshSerialize)]
struct MismatchRecord {
    version: u16,
    context: MismatchContext,
    tip: Hash64,
    import_epoch: u64,
    observed_daa: u64,
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn digest(raw: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::digest(raw).into())
}
pub(super) fn optional_file(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    let f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !f.metadata()?.is_file() || f.metadata()?.len() > max as u64 {
        return Err(invalid("invalid bounded minimal-worker record"));
    }
    let mut bytes = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(invalid("minimal worker record grew during read"));
    }
    Ok(Some(bytes))
}
pub(super) fn lock(directory: &Path, name: &str) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(directory.join(format!("{name}.lock")))?;
    if !f.metadata()?.is_file() {
        return Err(invalid("minimal journal lock is not regular"));
    }
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(f)
}
// Missing or moving candidate data is never proof of expiry.
fn candidate_daa(clock: io::Result<(u64, u64)>, assigned_blue: u64, parent_daa: u64) -> io::Result<Option<u64>> {
    let (blue, daa) = clock?;
    if daa < parent_daa {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((blue > assigned_blue).then_some(daa))
}

/// Check one short history + candidate read, never the duration of inference.
/// The selected parent and DAA can both stay fixed across a virtual publication.
/// A value or error observed across two different views cannot authorize a duty
/// or retire a queued approval.
pub fn read_replay_state(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    visit: &mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> io::Result<()>,
) -> io::Result<()> {
    use kaspa_consensus_core::palw_fast_worker_v1::current;
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    current(native, tip, epoch)?;
    let result = native.palw_tb1_read_schedule_state(tip, tip, visit);
    current(native, tip, epoch)?;
    if native.palw_producer_read_generation_v1() != Some(generation) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    result
}

/// Shared by the local replay worker and the collector before funding.
/// Call inside read_replay_state for an allocation checked by replay_locator. The
/// published candidate may move without changing the selected parent.
pub fn replay_candidate_daa(
    native: &dyn ConsensusApi,
    params: &Params,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    allocation: &MinimalAllocationV1,
    allocated_ms: u64,
    timeout: u64,
) -> io::Result<Option<u64>> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let profile = params.palw_fast_final600.ok_or_else(|| invalid("minimal review profile unavailable"))?;
    let now = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?.0;
    let Some(daa) = candidate_daa(native.palw_tb1_candidate_clock(point.block), allocation.accepted.blue_score, point.daa_score)?
    else {
        return Ok(None);
    };
    if native.get_virtual_daa_score() != daa {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_window_open(allocation, allocated_ms, timeout, daa, now)?
        .then_some(daa))
}

fn read_scope(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    claim: Hash64,
    role: ReviewRoleV1,
    cfg: &MinimalReviewSettingsV2,
) -> io::Result<Option<(Scope, u64)>> {
    let mut called = false;
    let mut result = None;
    let read = read_replay_state(native, tip, epoch, &mut |state| {
        if called {
            return Err(invalid("minimal duty callback repeated"));
        }
        called = true;
        let Some(set) = state.minimal_review_candidate_set(claim)? else { return Ok(()) };
        let Some((allocation, allocated_ms)) = state.minimal_review_allocation_with_clock(claim, role)? else { return Ok(()) };
        if state.minimal_review_signed_approval(claim, role)?.is_some() || set.source.profile != cfg.profile {
            return Ok(());
        }
        let Some((_, execution_anchor)) =
            kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_locator(state, claim, role, allocation.id())?
        else {
            return Ok(());
        };
        let selected = allocation.selected().ok_or_else(|| invalid("minimal allocation has no selected candidate"))?;
        let candidate =
            set.candidates.iter().find(|c| c.panel_id == selected).ok_or_else(|| invalid("minimal allocation lost candidate"))?;
        if candidate.operator_id != cfg.operator {
            return Ok(());
        }
        let daa = match replay_candidate_daa(native, params, state, &allocation, allocated_ms, set.policy.response_timeout_ms) {
            Ok(Some(daa)) => daa,
            Ok(None) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Unsupported => return Ok(()),
            Err(error) => return Err(error),
        };
        result = Some((Scope { source: set.source, allocation, candidate: candidate.clone(), execution_anchor }, daa));
        Ok(())
    });
    match read {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(error) => Err(error),
        Ok(()) if !called => Err(io::ErrorKind::WouldBlock.into()),
        Ok(()) => Ok(result),
    }
}
fn approval(s: &Scope) -> MinimalReplayApprovalV1 {
    let a = s.source;
    MinimalReplayApprovalV1 {
        version: review::VERSION,
        network: a.network,
        registration_id: a.registration_id,
        model: a.model,
        work: a.work,
        profile: a.profile,
        original_admission: a.original_admission,
        claim: a.claim,
        original_block: a.original_block,
        work_key: a.work_key,
        execution_contract: a.execution_contract,
        four_roots: a.four_roots,
        result_commitment: a.result_commitment,
        role: s.allocation.role,
        allocation: s.allocation.id(),
        panel_id: s.candidate.panel_id,
        operator_id: s.candidate.operator_id,
        selected_position: s.allocation.position,
        verdict: ReplayVerdictV1::Matches,
    }
}
fn journal_name(genesis: Hash64, s: &Scope) -> String {
    // Fork-specific Original, draw and candidate-freeze points cannot create a second signing slot.
    let bytes = borsh::to_vec(&(
        b"MISAKA/MinimalGC2/local-replay-duty/v2".as_slice(),
        genesis,
        s.source.profile,
        s.source.registration_id,
        s.allocation.role,
        s.candidate.signing_key,
    ))
    .expect("fixed duty");
    format!("minimal-replay-{}", digest(&bytes))
}
fn check_accounting(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    s: &Scope,
    facts: &CanonicalExecutionFactsV1,
) -> io::Result<()> {
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    let mut called = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(invalid("minimal accounting callback repeated"));
        }
        called = true;
        let verified = state.verify_retained_canonical_job_work(s.source.claim, facts)?;
        if verified.binding() != s.source.work || *verified.source() != s.source.accounting_source() {
            return Err(invalid("independent replay CCU or facts differ from Original producer statement"));
        }
        Ok(())
    })?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)
}

impl MismatchRecord {
    fn retain(&self, directory: &Path, filename: &str) -> io::Result<bool> {
        if let Some(raw) = optional_file(&directory.join(filename), 4096)? {
            let saved: Self = borsh::from_slice(&raw)?;
            if saved.version != self.version || saved.context != self.context {
                return Err(invalid("minimal replay mismatch journal changes the original duty"));
            }
            File::open(directory)?.sync_all()?;
            return Ok(false);
        }
        retain_once(directory, filename, &borsh::to_vec(self)?)?;
        Ok(true)
    }
}

#[derive(Clone)]
enum ReplayStatus {
    Pending,
    Mismatch(Option<Result<bool, io::ErrorKind>>),
    Matched(CanonicalExecutionFactsV1),
}
impl ReplayStatus {
    // The journal records the input view, not a finding against the current
    // branch. Finish this local write before reporting a completed mismatch.
    fn completed(facts: Option<CanonicalExecutionFactsV1>, retain: impl FnOnce() -> io::Result<bool>) -> Self {
        match facts {
            Some(facts) => Self::Matched(facts),
            None => Self::Mismatch(Some(retain().map_err(|e| e.kind()))),
        }
    }
}
type ReplayResult = io::Result<ReplayStatus>;
fn replay(
    native: &dyn ConsensusApi,
    tip: Hash64,
    s: &Scope,
    model: PathBuf,
    policy: &MinimalWorkerScopeV1,
    retain: impl FnOnce() -> io::Result<bool> + Send + 'static,
) -> ReplayResult {
    use super::replay_slots::{Cache, Next, Task};
    static CACHE: Cache<ReplayStatus> = Cache::new();
    let key = (approval(s).id(), policy.worker_configuration, policy.import_epoch);
    let permit = match CACHE.poll(key, Task::Review { model: s.source.model }, |status| match status {
        ReplayStatus::Mismatch(notice) => ReplayStatus::Mismatch(notice.take()),
        other => other.clone(),
    })? {
        Next::Ready(result) => return Ok(result),
        Next::Busy => return Ok(ReplayStatus::Pending),
        Next::Start(permit) => permit,
    };
    let Some(work) = native.palw_minimal_review_replay_work_v1(tip, s.source.claim, s.allocation.role, s.allocation.id())? else {
        return Ok(ReplayStatus::Pending);
    };
    if work.claim != s.source.claim
        || work.role != s.allocation.role
        || work.allocation != s.allocation.id()
        || work.original_block != s.source.original_block
        || work.context.registration_id != s.source.registration_id
    {
        return Err(invalid("minimal replay lost original selected duty"));
    }
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, policy.import_epoch)?;
    let observation = super::runtime_events::review(native, tip, &work);
    CACHE.launch(permit, key, "palw-minimal-replay", move || {
        let (start, end) = match work.role {
            ReviewRoleV1::G14 => ("g14_started", "g14_finished"),
            ReviewRoleV1::GateC => ("gate_c_started", "gate_c_finished"),
        };
        let phase = observation.begin(start, end, concat!(file!(), "::replay::worker"));
        let result = replay_selected_minimal_facts(&model, &work);
        let result = result.map(|facts| ReplayStatus::completed(facts, retain));
        let outcome = match &result {
            Ok(ReplayStatus::Matched(_)) => "ok",
            Ok(ReplayStatus::Mismatch(_)) => "mismatch",
            _ => "error",
        };
        // A later poll may never run on this branch. Preserve the I/O
        // result at completion independently of the gateway notice.
        let failure = match &result {
            Ok(ReplayStatus::Mismatch(Some(Err(kind)))) => Some(*kind),
            Err(error) => Some(error.kind()),
            _ => None,
        };
        phase.finish(outcome, Some(work.claim), failure);
        result
    })?;
    Ok(ReplayStatus::Pending)
}
/// Both roles require an actual full replay, exact original CCU and finite authority.
pub fn poll_local_approval(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    claim: Hash64,
    role: ReviewRoleV1,
    root: &Path,
    authorize: &mut dyn FnMut(&MinimalWorkerScopeV1) -> io::Result<()>,
) -> io::Result<Option<SignedMinimalApprovalV1>> {
    Ok(match poll_local_review(native, params, tip, claim, role, root, authorize)? {
        MinimalReviewPoll::Approved(vote) => Some(vote),
        MinimalReviewPoll::Mismatch { .. } | MinimalReviewPoll::Pending => None,
    })
}

/// Return the unsigned mismatch diagnosis to the ordinary gateway separately
/// from a pending replay. Only Approved may be sent to an approval collector.
pub fn poll_local_review(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    claim: Hash64,
    role: ReviewRoleV1,
    root: &Path,
    authorize: &mut dyn FnMut(&MinimalWorkerScopeV1) -> io::Result<()>,
) -> io::Result<MinimalReviewPoll> {
    let Some(profile) = params.palw_fast_final600 else { return Ok(MinimalReviewPoll::Pending) };
    let Some(raw) = optional_file(&root.join("minimal-review-worker.json"), 8192)? else { return Ok(MinimalReviewPoll::Pending) };
    let cfg: MinimalReviewSettingsV2 = serde_json::from_slice(&raw)?;
    if cfg.version != 3 || cfg.genesis != params.genesis.hash || cfg.profile != profile.id() || cfg.operator == Hash64::default() {
        return Err(invalid("minimal worker settings differ from adopted profile or operator"));
    }
    let epoch = stable_import_epoch(native).map_err(io::Error::other)?;
    let Some((scope, admitted_daa)) = read_scope(native, params, tip, epoch, claim, role, &cfg)? else {
        return Ok(MinimalReviewPoll::Pending);
    };
    let row = approval(&scope);
    let message = review::approval_message(&row);
    let seed_path = root.join(&cfg.worker_seed);
    let directory = seed_path.parent().ok_or_else(|| invalid("minimal seed lacks original journal directory"))?;
    let name = journal_name(cfg.genesis, &scope);
    let policy = MinimalWorkerScopeV1 {
        worker_configuration: worker_configuration_id(&raw),
        duty: digest(name.as_bytes()),
        binding: digest(&message),
        worker_key: scope.candidate.signing_key,
        admitted_daa,
        tip,
        import_epoch: epoch,
        signed_bytes: (message.len() + review::APPROVAL_SIGNATURE_BYTES) as u64,
    };
    authorize(&policy)?;
    let _lock = lock(directory, &name)?;
    let intent = optional_file(&directory.join(format!("{name}.intent")), review::MAX_APPROVAL_BYTES)?;
    if intent.as_deref().is_some_and(|old| old != message) {
        return Err(invalid("SigningStateUncertain: original role already locked another replay"));
    }
    let max_facts =
        profile.meter.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "canonical meter unavailable"))?.max_facts_bytes
            as usize;
    let recheck = || -> io::Result<bool> {
        Ok(read_scope(native, params, tip, epoch, claim, role, &cfg)?
            .is_some_and(|(current, daa)| current == scope && daa == admitted_daa))
    };
    if let Some(payload) = optional_file(&directory.join(format!("{name}.approval")), review::MAX_APPROVAL_BYTES)? {
        if intent.is_none() || review::verify_approval(&payload, &scope.candidate.signing_key)? != row {
            return Err(invalid("minimal approval lost its exact original journal intent"));
        }
        let facts = optional_file(&directory.join(format!("{name}.facts")), max_facts)?
            .ok_or_else(|| invalid("minimal approval lost locally replayed facts"))?;
        check_accounting(native, tip, epoch, &scope, &borsh::from_slice(&facts)?)?;
        if !recheck()? {
            return Ok(MinimalReviewPoll::Pending);
        }
        authorize(&policy)?;
        return Ok(MinimalReviewPoll::Approved(SignedMinimalApprovalV1 { claim, role, allocation: row.allocation, payload }));
    }
    let diagnostic = format!("{name}.mismatch-v1");
    let record = MismatchRecord {
        version: 1,
        context: MismatchContext {
            genesis: cfg.genesis,
            source: scope.source,
            execution_anchor: scope.execution_anchor,
            role,
            allocation: row.allocation,
            operator: scope.candidate.operator_id,
            panel: scope.candidate.panel_id,
            original_deadline_ms: scope.allocation.original_deadline_ms,
            original_deadline_daa: scope.allocation.original_deadline_daa,
            liability_lot: scope.allocation.liability_lot,
            responsibility_source: scope.allocation.responsibility_source,
        },
        tip,
        import_epoch: epoch,
        observed_daa: policy.admitted_daa,
    };
    let journal = directory.to_owned();
    let filename = diagnostic.clone();
    let facts = match replay(native, tip, &scope, root.join(&cfg.model), &policy, move || record.retain(&journal, &filename))? {
        ReplayStatus::Pending => return Ok(MinimalReviewPoll::Pending),
        ReplayStatus::Mismatch(notice) => {
            if !recheck()? {
                return Ok(MinimalReviewPoll::Pending);
            }
            return Ok(MinimalReviewPoll::Mismatch {
                diagnostic,
                first_observation: notice == Some(Ok(true)),
                persistence_error: notice.and_then(Result::err),
            });
        }
        ReplayStatus::Matched(facts) => facts,
    };
    if !recheck()? {
        return Ok(MinimalReviewPoll::Pending);
    }
    check_accounting(native, tip, epoch, &scope, &facts)?;
    authorize(&policy)?;
    let signer = ml_dsa_87::generate_key_pair(read_operator_seed(&seed_path)?);
    if signer.verification_key.as_slice() != scope.candidate.signing_key {
        return Err(invalid("minimal seed differs from assigned operator"));
    }
    retain_once(directory, &format!("{name}.facts"), &borsh::to_vec(&facts)?)?;
    retain_once(directory, &format!("{name}.intent"), &message)?;
    if !recheck()? {
        return Ok(MinimalReviewPoll::Pending);
    }
    let sig = ml_dsa_87::sign(&signer.signing_key, &message, role.domain(), [0; 32])
        .map_err(|_| invalid("minimal replay signing failed"))?;
    let payload = [message.as_slice(), sig.as_slice()].concat();
    if review::verify_approval(&payload, &scope.candidate.signing_key)? != row {
        return Err(invalid("minimal signature changed statement"));
    }
    retain_once(directory, &format!("{name}.approval"), &payload)?;
    if !recheck()? {
        return Ok(MinimalReviewPoll::Pending);
    }
    Ok(MinimalReviewPoll::Approved(SignedMinimalApprovalV1 { claim, role, allocation: row.allocation, payload }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_canonical_ccu_v1::WorkAccountingBindingV1, palw_state_v2::PalwBlockContextV2, tx::TransactionOutpoint,
    };

    #[test]
    fn replay_read_defers_a_changed_publication_parent_or_import_epoch() {
        use kaspa_consensus_core::{
            errors::pruning::PruningImportError, palw_state_v2::PalwChainStateV2, pruning::PruningImportSessionStateV1,
        };
        use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

        struct Ledger {
            parent: AtomicU64,
            epoch: AtomicU64,
            generation: AtomicU64,
        }
        impl ConsensusApi for Ledger {
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(self.parent.load(SeqCst))
            }
            fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
                Ok((PruningImportSessionStateV1 { epoch: self.epoch.load(SeqCst), ..Default::default() }, true))
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                let value = self.generation.load(SeqCst);
                (value != 0).then_some(value)
            }
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (self.get_sink(), self.get_sink()));
                visit(&PalwChainStateV2::genesis())
            }
        }
        let ledger = Ledger { parent: AtomicU64::new(1), epoch: AtomicU64::new(2), generation: AtomicU64::new(3) };
        let tip = ledger.get_sink();
        let read = |visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>| read_replay_state(&ledger, tip, 2, visit);
        read(&mut |_| Ok(())).unwrap();
        assert_eq!(read(&mut |_| Err(invalid("stable error"))).unwrap_err().kind(), io::ErrorKind::InvalidData);
        for field in [&ledger.generation, &ledger.epoch, &ledger.parent] {
            let old = field.load(SeqCst);
            let changed = read(&mut |_| {
                field.fetch_add(1, SeqCst);
                Ok(())
            });
            assert_eq!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            field.store(old, SeqCst);
        }
        let mixed = read(&mut |_| {
            ledger.generation.store(4, SeqCst);
            Err(invalid("mixed view"))
        });
        assert_eq!(mixed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        read(&mut |_| Ok(())).unwrap();
        ledger.generation.store(0, SeqCst);
        assert_eq!(read(&mut |_| panic!("unpublished view")).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn advancing_blue_can_keep_daa_and_an_unknown_candidate_does_not_authorize() {
        assert_eq!(candidate_daa(Ok((10, 100)), 10, 100).unwrap(), None);
        assert_eq!(candidate_daa(Ok((11, 100)), 10, 100).unwrap(), Some(100));
        assert_eq!(candidate_daa(Ok((11, 99)), 10, 100).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::Unsupported] {
            assert_eq!(candidate_daa(Err(kind.into()), 10, 100).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn completed_mismatch_preserves_the_first_observation_and_original_duty() {
        let failed = ReplayStatus::completed(None, || Err(io::ErrorKind::PermissionDenied.into()));
        assert!(matches!(failed, ReplayStatus::Mismatch(Some(Err(io::ErrorKind::PermissionDenied)))));
        let h = Hash64::from_u64_word;
        let mut record = MismatchRecord {
            version: 1,
            context: MismatchContext {
                genesis: h(26),
                source: SelectedMinimalWorkV1 {
                    version: review::VERSION,
                    network: h(1),
                    profile: h(2),
                    original_admission: h(3),
                    claim: h(4),
                    original_block: h(5),
                    registration_id: h(6),
                    model: h(7),
                    review_policy: h(8),
                    review_candidates: h(9),
                    work_key: h(10),
                    execution_contract: h(11),
                    four_roots: [h(12); 4],
                    result_commitment: h(13),
                    miner_operator: h(14),
                    work: WorkAccountingBindingV1 {
                        model_version: h(15),
                        meter: h(16),
                        work_profile: h(17),
                        facts: h(18),
                        ccu: 1,
                        job_max: 2,
                    },
                    accepted: PalwBlockContextV2 { block: h(5), daa_score: 2, blue_score: 3, subsidy: 0 },
                },
                execution_anchor: h(19),
                role: ReviewRoleV1::G14,
                allocation: h(20),
                operator: h(21),
                panel: h(22),
                original_deadline_ms: 6000,
                original_deadline_daa: 100,
                liability_lot: 7,
                responsibility_source: PalwBondKeyV2(TransactionOutpoint::new(h(23), 0)),
            },
            tip: h(24),
            import_epoch: 2,
            observed_daa: 29,
        };
        let root = tempfile::tempdir().unwrap();
        let name = "fixture.mismatch-v1";
        let completed = ReplayStatus::completed(None, || record.retain(root.path(), name));
        assert!(matches!(completed, ReplayStatus::Mismatch(Some(Ok(true)))));
        // No further eligible poll is needed to make the observation durable.
        assert!(root.path().join(name).is_file());
        record.tip = h(25);
        record.observed_daa += 1;
        assert!(!record.retain(root.path(), name).unwrap());
        let saved: MismatchRecord = borsh::from_slice(&std::fs::read(root.path().join(name)).unwrap()).unwrap();
        assert_eq!((saved.tip, saved.observed_daa), (h(24), 29));
        assert_eq!(saved.context, record.context);
        record.context.original_deadline_daa += 1;
        assert_eq!(record.retain(root.path(), name).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
