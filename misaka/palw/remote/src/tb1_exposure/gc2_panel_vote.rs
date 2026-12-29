//! Local common-Panel positive votes for the selected, paid P2 assignment.
use super::{
    common_keys::read_operator_seed, exec_input::registered_audit::replay_selected_gc2_match, stable_import_epoch,
    successor_dealer::common::retain_once,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_gc2::{CertificationSubject, WorkContext, attestation::GATE_C_REPLAY_SIGNATURE_DOMAIN},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use serde::Deserialize;
use sha3::{Digest, Sha3_512};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct SignedPanelVoteV2 {
    pub original: Hash64,
    pub selection: Hash64,
    pub seed_certificate: Hash64,
    pub panel: Hash64,
    pub signature: [u8; 4627],
}
impl SignedPanelVoteV2 {
    pub const BYTES: usize = 4 * 64 + 4627;
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerSettings {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    panel: Option<Hash64>,
    worker_actor: Option<Hash64>,
    worker_seed: PathBuf,
    model: PathBuf,
}

impl WorkerSettings {
    fn valid_selector(&self) -> bool {
        matches!((self.panel,self.worker_actor),(Some(id),None)|(None,Some(id)) if id!=Hash64::default())
    }
    fn matches_panel(&self, panel: Hash64, actor: impl FnOnce() -> Hash64) -> bool {
        match (self.panel, self.worker_actor) {
            (Some(id), None) => id == panel,
            (None, Some(id)) => id == actor(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct VoteIntent {
    original: Hash64,
    attempt: Hash64,
    work: Hash64,
    origin_block: Hash64,
    exec: Hash64,
    selection: Hash64,
    seed_certificate: Hash64,
    panel: Hash64,
    message: Hash64,
}

#[derive(Eq, PartialEq)]
struct Scope {
    context: WorkContext,
    subject: CertificationSubject,
    intent: VoteIntent,
    key: [u8; 2592],
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn optional_file(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let m = f.metadata()?;
    if !m.is_file() || m.len() > limit as u64 {
        return Err(invalid("invalid local P2 record"));
    }
    let mut bytes = Vec::new();
    f.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("oversized local P2 record"));
    }
    Ok(Some(bytes))
}

fn read_scope(native: &dyn ConsensusApi, tip: Hash64, slot: Hash64, epoch: u64, cfg: &WorkerSettings) -> io::Result<Option<Scope>> {
    if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let daa = native.get_header(tip).map_err(io::Error::other)?.daa_score;
    let now = daa.max(native.get_virtual_daa_score());
    let mut result = None;
    let found = native.palw_gc2_with_gate_c_assignment_v1(tip, slot, &mut |freeze, a| {
        let context = *freeze.work();
        let subject = *freeze.subject();
        let selection = freeze.selection();
        if context.protocol_profile != cfg.profile || context.genesis_hash != cfg.genesis || context.registration_slot_key != slot {
            return Err(invalid("P2 selected profile, chain or registration slot mismatch"));
        }
        if !(selection.replay_from_daa..selection.replay_until_daa_exclusive).contains(&now) {
            return Ok(());
        }
        let mut matches = a.assigned_panels().filter(|p| cfg.matches_panel(p.panel_id, || p.participant().actor));
        let Some(panel) = matches.next().map(|p| p.panel_id) else {
            return Ok(());
        };
        if matches.next().is_some() {
            return Err(invalid("P2 worker selector matches multiple native panel identities"));
        }
        let request = a.positive_vote_request(now, panel).map_err(|_| invalid("invalid selected P2 positive vote request"))?;
        result = Some(Scope {
            context,
            subject,
            intent: VoteIntent {
                original: subject.original_id,
                attempt: subject.attempt,
                work: subject.work_key,
                origin_block: freeze.history().original,
                exec: context.execution_anchor,
                selection: a.selection_id(),
                seed_certificate: a.seed_certificate(),
                panel,
                message: request.message,
            },
            key: request.panel.signing_key,
        });
        Ok(())
    })?;
    if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(if found { result } else { None })
}

fn journal_name(genesis: Hash64, profile: Hash64, registration: Hash64, exec_slot: u64, key: &[u8]) -> String {
    let mut digest = Sha3_512::new();
    digest.update(b"MISAKA/PALW/GC2/local-positive-duty/v2");
    for id in [genesis, profile, registration] {
        digest.update(id.as_byte_slice());
    }
    digest.update(exec_slot.to_le_bytes());
    digest.update(key);
    format!("gc2-positive-{}", Hash64::from_bytes(digest.finalize().into()))
}

impl VoteIntent {
    fn with_signature(&self, signature: [u8; 4627]) -> SignedPanelVoteV2 {
        SignedPanelVoteV2 {
            original: self.original,
            selection: self.selection,
            seed_certificate: self.seed_certificate,
            panel: self.panel,
            signature,
        }
    }
    fn check(&self, key: &[u8; 2592], vote: &SignedPanelVoteV2) -> io::Result<()> {
        if self.with_signature(vote.signature) != *vote {
            return Err(invalid("P2 journal receipt scope mismatch"));
        }
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
            &MLDSA87VerificationKey::new(*key),
            self.message.as_byte_slice(),
            GATE_C_REPLAY_SIGNATURE_DOMAIN,
            &MLDSA87Signature::new(vote.signature),
        )
        .map_err(|_| invalid("P2 journal signature differs from selected panel duty"))
    }
}

fn restored(directory: &Path, name: &str, intent: &VoteIntent, key: &[u8; 2592]) -> io::Result<Option<SignedPanelVoteV2>> {
    let body = borsh::to_vec(intent)?;
    let locked = optional_file(&directory.join(format!("{name}.intent")), body.len())?;
    if locked.as_ref().is_some_and(|bytes| bytes != &body) {
        return Err(invalid("the selected P2 registration already locked another positive vote"));
    }
    let Some(bytes) = optional_file(&directory.join(format!("{name}.vote")), SignedPanelVoteV2::BYTES)? else {
        super::signed_original::unused(directory, name, locked.is_some())?;
        return Ok(None);
    };
    if locked.is_none() {
        return Err(invalid("stored P2 vote has no retained positive intent"));
    }
    let vote: SignedPanelVoteV2 = borsh::from_slice(&bytes)?;
    intent.check(key, &vote)?;
    super::signed_original::pin(directory, name, &body, &bytes)?;
    Ok(Some(vote))
}

/// No retry, model cache, inbound public signature, or negative replay opens this capability.

#[derive(Clone, Copy)]
struct MatchedReplay(());

type ReplayResult = io::Result<Option<MatchedReplay>>;

#[derive(Default)]
struct LocalReplay {
    // Keep one model resident per process. A partially executed model cannot authorize a vote.
    running: Option<(VoteIntent, std::thread::JoinHandle<ReplayResult>)>,
    finished: std::collections::VecDeque<(VoteIntent, ReplayResult)>,
}

impl LocalReplay {
    fn collect(&mut self) {
        if self.running.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (id, job) = self.running.take().expect("completed P2 replay");
            let result = job.join().unwrap_or_else(|_| Err(io::Error::other("P2 numerical replay thread stopped")));
            if self.finished.len() == 32 {
                self.finished.pop_front();
            }
            self.finished.push_back((id, result));
        }
    }
    fn poll(&mut self, native: &dyn ConsensusApi, tip: Hash64, slot: Hash64, model: PathBuf, scope: &Scope) -> ReplayResult {
        self.collect();
        if let Some(index) = self.finished.iter().position(|(id, _)| *id == scope.intent) {
            if let Ok(matched) = &self.finished[index].1 {
                return Ok(*matched);
            }
            let (_, error) = self.finished.remove(index).expect("completed P2 replay entry");
            return error;
        }
        if self.running.is_some() {
            return Ok(None);
        }
        let Some(work) = native.palw_gc2_panel_replay_work_v2(tip, slot)? else {
            return Ok(None);
        };
        let context = scope.context;
        let subject = scope.subject;
        let original = scope.intent.origin_block;
        let job = std::thread::Builder::new()
            .name("palw-p2-hex64".into())
            .spawn(move || Ok(replay_selected_gc2_match(&model, &work, &context, &subject, original)?.then_some(MatchedReplay(()))))?;
        self.running = Some((scope.intent.clone(), job));
        Ok(None)
    }
}

fn replay_result(native: &dyn ConsensusApi, tip: Hash64, slot: Hash64, model: PathBuf, scope: &Scope) -> ReplayResult {
    static WORKER: std::sync::OnceLock<std::sync::Mutex<LocalReplay>> = std::sync::OnceLock::new();
    WORKER
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| io::Error::other("P2 replay worker unavailable"))?
        .poll(native, tip, slot, model, scope)
}

fn authorize_vote(
    _: MatchedReplay,
    directory: &Path,
    name: &str,
    intent: &VoteIntent,
    seed_path: &Path,
    expected_key: &[u8; 2592],
) -> io::Result<SignedPanelVoteV2> {
    if let Some(vote) = restored(directory, name, intent, expected_key)? {
        return Ok(vote);
    }
    let signer = ml_dsa_87::generate_key_pair(read_operator_seed(seed_path)?);
    if signer.verification_key.as_slice() != expected_key.as_slice() {
        return Err(invalid("P2 worker seed differs from paid selected panel"));
    }
    let body = borsh::to_vec(intent)?;
    retain_once(directory, &format!("{name}.intent"), &body)?;
    super::signed_original::begin(directory, name, &body)?;
    let signature = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&signer.signing_key, intent.message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [0; 32])
        .map_err(|_| invalid("P2 positive replay signing failed"))?;
    let vote = intent.with_signature(signature.as_slice().try_into().map_err(|_| invalid("P2 signature length"))?);
    intent.check(expected_key, &vote)?;
    let bytes = borsh::to_vec(&vote)?;
    retain_once(directory, &format!("{name}.vote"), &bytes)?;
    super::signed_original::pin(directory, name, &body, &bytes)?;
    Ok(vote)
}

/// Called by both the common holder and the independent P2 public worker. Out-of-window,
/// unassigned and mismatching numerical runs yield no signature. A changed view is retried.
pub fn poll_local_vote(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    slot: Hash64,
    root: &Path,
) -> io::Result<Option<SignedPanelVoteV2>> {
    if params.palw_fast_final600.is_some() {
        return Err(invalid("FastFinal600 P2 worker requires finite signing authority"));
    }
    poll_local_vote_with_authority(native, params, tip, slot, root, &mut |_| Ok(()))
}

/// Exact settings and native selected duty passed to the host's finite operation
/// authority before replay, recovery and signing. It exposes no secret key.
#[derive(Clone, Debug)]
pub struct WorkerVoteScopeV1 {
    pub worker_configuration: Hash64,
    pub duty: Hash64,
    pub binding: Hash64,
    pub worker_key: [u8; 2592],
    pub admitted_daa: u64,
    pub tip: Hash64,
    pub import_epoch: u64,
}

pub fn worker_configuration_id(raw: &[u8]) -> Hash64 {
    let mut hash = Sha3_512::new();
    hash.update(b"MISAKA/autonomous-worker-configuration/v1");
    hash.update(raw);
    Hash64::from_bytes(hash.finalize().into())
}

pub fn poll_local_vote_with_authority(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    slot: Hash64,
    root: &Path,
    authority: &mut dyn FnMut(&WorkerVoteScopeV1) -> io::Result<()>,
) -> io::Result<Option<SignedPanelVoteV2>> {
    let Some(profile) = params.isolated_gc2_profile().filter(|p| p.manifest().version == 2) else {
        return Ok(None);
    };
    let Some(raw) = optional_file(&root.join("gc2-panel-worker.json"), 8192)? else {
        return Ok(None);
    };
    let cfg: WorkerSettings = serde_json::from_slice(&raw)?;
    if cfg.version != 2 || cfg.genesis != params.genesis.hash || cfg.profile != profile.id() || !cfg.valid_selector() {
        return Err(invalid("local P2 worker settings differ from the installed profile"));
    }
    let epoch = stable_import_epoch(native)?;
    let Some(scope) = read_scope(native, tip, slot, epoch, &cfg)? else {
        return Ok(None);
    };
    let seed_path = root.join(&cfg.worker_seed);
    let model = root.join(&cfg.model);
    let journal = seed_path.parent().ok_or_else(|| invalid("P2 worker seed lacks a journal directory"))?;
    // A fork may change the accepted Original, draw or seed certificate for this
    // registered duty. None of those mutable coordinates may create another lock.
    let name = journal_name(cfg.genesis, cfg.profile, scope.context.registration_id, scope.context.exec_slot, &scope.key);
    let worker_scope = |native: &dyn ConsensusApi| -> io::Result<WorkerVoteScopeV1> {
        Ok(WorkerVoteScopeV1 {
            worker_configuration: worker_configuration_id(&raw),
            duty: Hash64::from_bytes(Sha3_512::digest(name.as_bytes()).into()),
            binding: Hash64::from_bytes(Sha3_512::digest(borsh::to_vec(&scope.intent)?).into()),
            worker_key: scope.key,
            admitted_daa: native.get_header(tip).map_err(io::Error::other)?.daa_score.max(native.get_virtual_daa_score()),
            tip,
            import_epoch: epoch,
        })
    };
    authority(&worker_scope(native)?)?;
    let recheck = || -> io::Result<()> {
        if optional_file(&root.join("gc2-panel-worker.json"),8192)?.as_deref()!=Some(raw.as_slice())
            || read_scope(native, native.get_sink(), slot, epoch, &cfg)?.as_ref() != Some(&scope) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    };
    if let Some(vote) = restored(journal, &name, &scope.intent, &scope.key)? {
        recheck()?;
        authority(&worker_scope(native)?)?;
        return Ok(Some(vote));
    }
    let Some(matched) = replay_result(native, tip, slot, model, &scope)? else {
        return Ok(None);
    };
    recheck()?;
    authority(&worker_scope(native)?)?;
    let vote = authorize_vote(matched, journal, &name, &scope.intent, &seed_path, &scope.key)?;
    recheck()?;
    Ok(Some(vote))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn intent(n: u8) -> VoteIntent {
        VoteIntent {
            original: h(n),
            attempt: h(2),
            work: h(3),
            origin_block: h(4),
            exec: h(5),
            selection: h(n),
            seed_certificate: h(n),
            panel: h(8),
            message: h(n),
        }
    }

    #[test]
    fn stable_actor_tracks_new_enrollments_without_matching_another_worker() {
        let mut cfg = WorkerSettings {
            version: 2,
            genesis: h(1),
            profile: h(2),
            panel: None,
            worker_actor: Some(h(3)),
            model: "real.tir".into(),
            worker_seed: "worker.seed".into(),
        };
        assert!(cfg.valid_selector());
        assert!(cfg.matches_panel(h(7), || h(3)) && cfg.matches_panel(h(8), || h(3)));
        assert!(!cfg.matches_panel(h(7), || h(4)));
        cfg.panel = Some(h(7));
        assert!(!cfg.valid_selector());
        cfg.worker_actor = None;
        assert!(cfg.valid_selector());
        assert!(cfg.matches_panel(h(7), || panic!("exact selection needs no actor digest")));
        assert!(!cfg.matches_panel(h(8), || h(3)));
        cfg.panel = None;
        assert!(!cfg.valid_selector());
    }

    #[test]
    fn different_selected_forks_racing_for_same_duty_cannot_both_sign() {
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("worker.seed");
        fs::write(&seed, [13; 32]).unwrap();
        fs::set_permissions(&seed, fs::Permissions::from_mode(0o600)).unwrap();
        let pk: [u8; 2592] = ml_dsa_87::generate_key_pair([13; 32]).verification_key.as_slice().try_into().unwrap();
        let name = journal_name(h(7), h(6), h(5), 42, &pk);
        assert_ne!(name, journal_name(h(7), h(6), h(5), 43, &pk));
        let one = intent(20);
        let two = intent(21);
        let started = std::sync::Barrier::new(2);
        let run = |intent: &VoteIntent| {
            started.wait();
            authorize_vote(MatchedReplay(()), dir.path(), &name, intent, &seed, &pk)
        };
        let (one_result, two_result) = std::thread::scope(|s| {
            let one_handle = s.spawn(|| run(&one));
            let two_handle = s.spawn(|| run(&two));
            (one_handle.join().unwrap(), two_handle.join().unwrap())
        });
        assert_ne!(one_result.is_ok(), two_result.is_ok());
        let (accepted, rejected, vote) = match (one_result, two_result) {
            (Ok(a), Err(_)) => (&one, &two, a),
            (Err(_), Ok(b)) => (&two, &one, b),
            _ => unreachable!(),
        };
        let encoded = borsh::to_vec(&vote).unwrap();
        assert_eq!(encoded.len(), SignedPanelVoteV2::BYTES);
        assert_eq!(restored(dir.path(), &name, accepted, &pk).unwrap().as_ref(), Some(&vote));
        assert!(restored(dir.path(), &name, rejected, &pk).is_err());
        let mut changed = vote.clone();
        changed.original = h(100);
        assert!(accepted.check(&pk, &changed).is_err());
        let mut changed = vote;
        changed.signature[0] ^= 1;
        assert!(accepted.check(&pk, &changed).is_err());
        fs::remove_file(dir.path().join(format!("{name}.vote"))).unwrap();
        assert!(authorize_vote(MatchedReplay(()), dir.path(), &name, accepted, &seed, &pk).is_err());
        fs::remove_file(dir.path().join(format!("{name}.intent"))).unwrap();
        assert!(authorize_vote(MatchedReplay(()), dir.path(), &name, rejected, &seed, &pk).is_err());
        assert!(!dir.path().join(format!("{name}.vote")).exists());
    }

    #[test]
    fn missing_or_changed_intent_never_restores_a_positive_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let body = intent(9);
        let vote = body.with_signature([0; 4627]);
        fs::write(dir.path().join("r.vote"), borsh::to_vec(&vote).unwrap()).unwrap();
        assert!(restored(dir.path(), "r", &body, &[0; 2592]).is_err());
        fs::remove_file(dir.path().join("r.vote")).unwrap();
        retain_once(dir.path(), "r.intent", &borsh::to_vec(&body).unwrap()).unwrap();
        assert!(restored(dir.path(), "r", &body, &[0; 2592]).is_err());
        assert!(restored(dir.path(), "r", &intent(10), &[0; 2592]).is_err());
    }
}
