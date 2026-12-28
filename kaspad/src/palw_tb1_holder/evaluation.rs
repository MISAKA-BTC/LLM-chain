//! Optional local replay for one explicitly configured evaluation receipt.
//! Replay alone has no signing authority. An optional, separately funded
//! approval binds one receipt and one duty under the current admission rules.
mod approval;
mod observed;
use super::{ConsensusApi, HolderService, Params, ReadyFees};
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_fast_worker_v1::current,
    palw_tb1::panel_reply_carrier::{actor_id, replay_message},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use misaka_palw_remote::tb1_exposure::{
    exec_input::{
        Qf1WorkerPaths,
        evaluation_worker::{EvaluationProgress, EvaluationWorker, ResidentReplay},
    },
    qf1::Qf1Prompt,
    successor_dealer::common::retain_once,
};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    genesis: Hash64,
    original: Hash64,
    public_key: PathBuf,
    approval: Option<approval::Spec>,
    directory: PathBuf,
    executable: PathBuf,
    model: PathBuf,
    runtime_config: PathBuf,
    tokenizer: PathBuf,
    tokenizer_id: Hash64,
    descriptor: Hash64,
    source: PathBuf,
    max_tokenizer_bytes: usize,
    max_source_bytes: usize,
    max_job_tokens: usize,
    max_records: usize,
    max_close_bytes: usize,
    max_blocks: usize,
    timeout_ms: u64,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn load(path: &Path, limit: usize, trusted: bool) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.len() > limit as u64
        || (trusted && (meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0))
    {
        return Err(invalid("invalid QF1 evaluation file type, permission or size"));
    }
    let mut data = Vec::new();
    file.take((limit as u64).saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 != meta.len() {
        return Err(invalid("QF1 evaluation file changed while reading"));
    }
    Ok(data)
}

impl Spec {
    fn check(&self, genesis: Hash64) -> io::Result<()> {
        if self.genesis != genesis
            || self.original == Hash64::default()
            || self.descriptor == Hash64::default()
            || !self.executable.is_absolute()
            || self.timeout_ms == 0
            || Instant::now().checked_add(Duration::from_millis(self.timeout_ms)).is_none()
            || self.max_records > usize::from(u16::MAX)
            || [
                self.max_tokenizer_bytes,
                self.max_source_bytes,
                self.max_job_tokens,
                self.max_records,
                self.max_close_bytes,
                self.max_blocks,
            ]
            .contains(&0)
            || [&self.public_key, &self.directory, &self.model, &self.runtime_config, &self.tokenizer, &self.source]
                .into_iter()
                .any(|p| p.as_os_str().is_empty())
        {
            return Err(invalid("QF1 evaluation requires a pinned genesis, Original, local files and finite budgets"));
        }
        Ok(())
    }
}

enum Inspection {
    Observed(Option<EvaluationProgress>),
    CheckPending(observed::Publication),
    CancelPending(io::Error),
}

pub(super) struct Service {
    spec: Spec,
    prompt: Qf1Prompt,
    key: MLDSA87VerificationKey,
    permit: std::sync::Mutex<Option<approval::Permit>>,
}

impl Service {
    pub(super) fn open(root: &Path, fees: &ReadyFees, params: &Params) -> io::Result<Option<Arc<Self>>> {
        let path = root.join("qf1-evaluation.json");
        let bytes = match load(&path, 64 * 1024, true) {
            Err(err) if err.kind() == io::ErrorKind::NotFound && fees.approval_points().is_none() => return Ok(None),
            other => other?,
        };
        let mut spec: Spec = serde_json::from_slice(&bytes)?;
        spec.check(params.genesis.hash)?;
        spec.directory = root.join(&spec.directory);
        fees.check_evaluation_target(spec.original, &spec.directory)?;
        spec.model = root.join(&spec.model);
        spec.runtime_config = root.join(&spec.runtime_config);
        let executable = spec.executable.symlink_metadata()?;
        if !executable.is_file()
            || executable.mode() & 0o111 == 0
            || executable.mode() & 0o022 != 0
            || !spec.directory.symlink_metadata()?.is_dir()
            || !spec.runtime_config.is_file()
            || !spec.model.exists()
        {
            return Err(invalid("incomplete local QF1 evaluation paths"));
        }
        let key = MLDSA87VerificationKey::new(
            load(&root.join(&spec.public_key), MLDSA87_PUBKEY_LEN, false)?
                .try_into()
                .map_err(|_| invalid("invalid evaluation seat public key"))?,
        );
        if fees.approval_points().is_some() != spec.approval.is_some() {
            return Err(invalid("approval requires both a pinned role and dedicated fee inputs"));
        }
        if let Some(role) = &mut spec.approval {
            role.bind(root, &key, fees)?;
        }
        let source = load(&root.join(&spec.source), spec.max_source_bytes, false)?;
        let prompt = Qf1Prompt::from_registered_tokenizer(
            &load(&root.join(&spec.tokenizer), spec.max_tokenizer_bytes, false)?,
            spec.tokenizer_id,
            spec.descriptor,
            std::str::from_utf8(&source).map_err(|_| invalid("invalid evaluation source"))?,
            spec.max_tokenizer_bytes,
            spec.max_source_bytes,
        )?;
        if prompt.job_tokens().len() > spec.max_job_tokens {
            return Err(invalid("evaluation job exceeds configured token budget"));
        }
        Ok(Some(Arc::new(Self { spec, prompt, key, permit: Default::default() })))
    }

    fn inspect(&self, native: &dyn ConsensusApi, slot: &ResidentReplay, instance: Weak<dyn ConsensusApi>) -> io::Result<Inspection> {
        self.permit.lock().map_err(|_| invalid("evaluation permit lock"))?.take();
        let tip = native.get_sink();
        let view = observed::Publication::capture(native, tip)?;
        let s = &self.spec;
        let actor = actor_id(&self.key);
        let Some(state) = view.read(native, || native.palw_qf1_evaluation_state(tip, s.original, actor))? else {
            return Ok(Inspection::Observed(None));
        };
        if view.read(native, || state.qf1_panel_approval_checked(s.original))?.is_some() {
            let block =
                view.read(native, || observed::approval(native, &state, tip, s.original, actor))?.ok_or(io::ErrorKind::WouldBlock)?;
            return Ok(Inspection::Observed(Some(EvaluationProgress::ApprovalAccepted { block })));
        }
        let paths = Qf1WorkerPaths { executable: &s.executable, model: &s.model, runtime_config: &s.runtime_config };
        let worker = EvaluationWorker {
            directory: &s.directory,
            key: &self.key,
            paths: &paths,
            max_close_bytes: s.max_close_bytes,
            max_blocks: s.max_blocks,
            resident: Some(slot),
        };
        let deadline =
            Instant::now().checked_add(Duration::from_millis(s.timeout_ms)).ok_or_else(|| invalid("invalid replay timeout"))?;
        let progress = match view.poll(native, || {
            worker.poll_selected(native, &state, s.original, &self.prompt, s.max_records, s.max_job_tokens, deadline, None)
        }) {
            Ok(Some(progress)) => progress,
            Ok(None) => return Ok(Inspection::CheckPending(view)),
            // A pending request can precede an error at the closing
            // check. Only touch the child again outside the session.
            Err(err) => return Ok(Inspection::CancelPending(err)),
        };
        if let EvaluationProgress::ApprovalMessage(message) = &progress {
            let draw = state.qf1_panel_draw(s.original).ok_or(io::ErrorKind::WouldBlock)?;
            if !state.qf1_evaluation_reply_open(s.original)
                || native.get_virtual_daa_score() >= draw.deadline
                || *message != replay_message(&draw.duty, actor)
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            // This is an unsigned result, scoped to the original receipt and
            // assignment. It cannot authorize a vote after a selected change.
            let record = borsh::to_vec(&(s.genesis, &draw, actor, message))?;
            view.check(native)?;
            let dir = s.directory.join(s.original.to_string());
            let name = format!("evaluation-{}.unsigned", Hash64::from_bytes(draw.duty));
            match load(&dir.join(&name), record.len(), true) {
                Ok(bytes) if bytes == record => (),
                Ok(_) => return Err(invalid("conflicting evaluation result for this duty")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => retain_once(&dir, &name, &record)?,
                Err(e) => return Err(e),
            }
            view.check(native)?;
            if s.approval.as_ref().is_some_and(|role| role.matches(&draw, actor)) {
                *self.permit.lock().map_err(|_| invalid("evaluation permit lock"))? =
                    Some(approval::Permit { draw, instance, tip, epoch: view.epoch, generation: view.generation });
            }
        }
        Ok(Inspection::Observed(Some(progress)))
    }

    pub(super) async fn run(self: Arc<Self>, holder: Arc<HolderService>) {
        let mut instance: Option<Weak<dyn ConsensusApi>> = None;
        let mut replay = Arc::new(ResidentReplay::default());
        let mut last: Option<EvaluationProgress> = None;
        let mut warning = None;
        loop {
            let active = holder.manager.consensus();
            let session = tokio::select! {biased; _=holder.shutdown.listener.clone()=>break, s=active.session()=>s};
            let id = session.weak_consensus_api_v1();
            if !instance.as_ref().is_some_and(|previous| previous.ptr_eq(&id)) {
                replay = Arc::new(ResidentReplay::default());
                instance = Some(id.clone());
                last = None;
            }
            let worker = self.clone();
            let slot = replay.clone();
            let inspected = id.clone();
            let result = session.spawn_blocking(move |native| worker.inspect(native, &slot, inspected)).await;
            drop(active);
            if holder.shutdown.listener.is_triggered() {
                break;
            }
            let mut error = None;
            match result {
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => (),
                Ok(Inspection::CancelPending(err)) => {
                    // Cancel only the staged request. Completed replay data
                    // remain bound to the original duty and selected ancestry.
                    let slot = replay.clone();
                    if tokio::task::spawn_blocking(move || slot.run_pending(|| true)).await.is_err() {
                        replay = Arc::new(ResidentReplay::default());
                    }
                    if err.kind() != io::ErrorKind::WouldBlock {
                        error = Some(err);
                    }
                }
                Ok(Inspection::CheckPending(view)) => {
                    let slot = replay.clone();
                    let stop = holder.shutdown.listener.clone();
                    let manager = holder.manager.clone();
                    // An import, a new publication of the same tip or a DB
                    // swap can intervene while awaiting the blocking pool.
                    // Release the temporary API reference before child I/O.
                    let launch = move || {
                        let live = id.upgrade().is_some_and(|api| view.can_launch(&*api, || manager.is_current_consensus_v1(&*api)));
                        if !live {
                            let _ = slot.run_pending(|| true);
                            return Ok(false);
                        }
                        slot.run_pending(|| stop.is_triggered())
                    };
                    match tokio::task::spawn_blocking(launch).await {
                        Ok(Ok(true)) => continue,
                        Ok(Ok(false)) => (),
                        Ok(Err(err)) => error = Some(err),
                        Err(err) => {
                            replay = Arc::new(ResidentReplay::default());
                            error = Some(io::Error::other(err));
                        }
                    }
                }
                Err(err) => error = Some(err),
                Ok(Inspection::Observed(progress)) => {
                    if last != progress {
                        let phase = match &progress {
                            Some(EvaluationProgress::ApprovalAccepted { .. }) => "approval included",
                            Some(EvaluationProgress::ApprovalMessage(_)) => "unsigned agreement",
                            Some(EvaluationProgress::Queued { .. }) => "filing queued",
                            Some(EvaluationProgress::NeedsOpening { .. }) => "waiting for opening",
                            Some(EvaluationProgress::CaseAccepted { .. }) => "case included",
                            Some(EvaluationProgress::Refuted { .. }) => "refutation confirmed",
                            None => "assignment unavailable",
                        };
                        kaspa_core::info!("QF1 evaluation {}: {}", self.spec.original, phase);
                        last = progress;
                    }
                }
            }
            if let Some(err) = error
                && warning.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(60))
            {
                kaspa_core::warn!("QF1 evaluation {} deferred: {}", self.spec.original, err);
                warning = Some(Instant::now());
            }
            tokio::select! {_=holder.shutdown.listener.clone()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>()}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn local_replay_requires_genesis_named_receipt_and_explicit_budgets() {
        let mut spec = Spec {
            genesis: h(1),
            original: h(2),
            public_key: "seat".into(),
            approval: None,
            directory: "filings".into(),
            executable: "/opt/qf1".into(),
            model: "model".into(),
            runtime_config: "config".into(),
            tokenizer: "tokens".into(),
            tokenizer_id: h(3),
            descriptor: h(4),
            source: "source".into(),
            max_tokenizer_bytes: 10,
            max_source_bytes: 11,
            max_job_tokens: 12,
            max_records: 1,
            max_close_bytes: 14000,
            max_blocks: 10,
            timeout_ms: 5000,
        };
        assert!(spec.check(h(1)).is_ok());
        assert!(spec.check(h(9)).is_err());
        spec.max_records = 0;
        assert!(spec.check(h(1)).is_err());
        spec.max_records = 1;
        spec.original = Hash64::default();
        assert!(spec.check(h(1)).is_err());
    }
    #[test]
    fn configuration_is_bounded_and_does_not_follow_links() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("config");
        std::fs::write(&file, b"test").unwrap();
        assert_eq!(load(&file, 4, false).unwrap(), b"test");
        assert!(load(&file, 3, false).is_err());
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(load(&link, 4, false).is_err());
    }
}
