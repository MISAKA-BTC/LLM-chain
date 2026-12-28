//! Non-paying replay and receipt-scoped handoff. The holder independently
//! authenticates each filing and supplies its own explicit fee authority.
pub mod registration;
mod replay;
use super::*;
use super::{
    panel_cut::{EvaluationOutcome, actor_id},
    terminal_case::{PublishedTerminalCase, TerminalOutcome},
};
use crate::tb1_exposure::{
    qf1::{Qf1Prompt, Qf1Use},
    stable_import_epoch,
    successor_dealer::common::retain_once,
};
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwChainStateV2, Qf1CourtOutcome},
    palw_tb1::{
        exec_registration::ExecRegistrationProfile,
        panel_material::PublicEndRecord::{End, LastChunk},
        qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
    },
};
pub use replay::ResidentReplay;
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Instant,
};

impl<'a> ExecInputTerms<'a> {
    /// Rebuild the exact preimage for SignedExecInput. The batch constructor
    /// still checks the signature, preparation and complete ordered roster.
    pub fn from_evaluation_context(
        context: &[u8],
        prompt: &'a Qf1Prompt,
        rounds: &QualifiedExecPanel,
        owner: &MLDSA87VerificationKey,
        max_tokens: usize,
    ) -> io::Result<Self> {
        let reg = ExecRegistration::inspect_context(context).map_err(|_| invalid("invalid QF1 evaluation registration"))?;
        let ExecRegistrationProfile::Qf1Local { descriptor, source } = reg.profile else {
            return Err(invalid("expected non-paying QF1 registration"));
        };
        if descriptor != prompt.instance_descriptor || source.as_bytes() != prompt.source_digest {
            return Err(invalid("different evaluation instance or source"));
        }
        let terms = Self {
            qf1: Some(Qf1Use::LocalInference(prompt)),
            registration_anchor: reg.registration_anchor,
            candidate_set: reg.candidate_set.as_bytes(),
            beneficiary: reg.beneficiary.as_bytes(),
            model_root: reg.model_root,
            class_id: reg.class_id,
            tokenizer: reg.tokenizer,
            job_tokens: prompt.job_tokens(),
            vocab: reg.vocab,
            max_positions: reg.max_positions,
            decode_tokens: reg.decode_tokens,
            max_leaves: reg.max_leaves,
            nonce: reg.nonce,
            policy: reg.policy.as_bytes(),
            difficulty: reg.difficulty.as_bytes(),
            target: reg.target,
            accounting: reg.accounting.as_bytes(),
            moe2_quote: reg.quote,
            open_daa: reg.open_daa,
            deadline_exclusive_daa: reg.deadline_exclusive_daa,
        };
        if terms.registration_preimage(reg.preparation, rounds, owner, max_tokens)?.as_slice() != context {
            return Err(invalid("evaluation preimage differs from registration"));
        }
        Ok(terms)
    }
}

pub struct EvaluationWorker<'a> {
    pub directory: &'a Path,
    pub key: &'a MLDSA87VerificationKey,
    pub paths: &'a Qf1WorkerPaths<'a>,
    pub resident: Option<&'a ResidentReplay>,
    pub max_close_bytes: usize,
    pub max_blocks: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EvaluationProgress {
    ApprovalMessage([u8; 64]),
    /// The holder observed this non-paying reply on the selected branch.
    ApprovalAccepted {
        block: Hash64,
    },
    NeedsOpening {
        receipt: Hash64,
    },
    Queued {
        marker: [u8; 64],
    },
    CaseAccepted {
        case: Hash64,
        verdict_marker: [u8; 64],
    },
    Refuted {
        case: Hash64,
        decision: Hash64,
    },
}

fn observed(
    case: PublishedTerminalCase,
    marker: [u8; 64],
    pending: bool,
    outcome: Option<Qf1CourtOutcome>,
) -> io::Result<EvaluationProgress> {
    match (case.verdict, pending, outcome) {
        (Some((decision, TerminalOutcome::ComputationRefuted)), false, Some(Qf1CourtOutcome::Refuted)) => {
            Ok(EvaluationProgress::Refuted { case: case.block, decision })
        }
        (None, true, Some(Qf1CourtOutcome::Pending)) => {
            Ok(EvaluationProgress::CaseAccepted { case: case.block, verdict_marker: marker })
        }
        _ => Err(io::ErrorKind::WouldBlock.into()),
    }
}

/// Shared with the local holder while it prepares a reply for this same Claim.
pub fn claim_lock(root: &Path, original: Hash64) -> io::Result<(PathBuf, File)> {
    if !root.symlink_metadata()?.is_dir() {
        return Err(invalid("invalid evaluation root"));
    }
    let dir = root.join(original.to_string());
    match fs::create_dir(&dir) {
        Ok(()) => File::open(root)?.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() => (),
        Err(e) => return Err(e),
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("evaluation.lock"))?;
    if !file.metadata()?.is_file() {
        return Err(invalid("invalid evaluation lock"));
    }
    file.try_lock().map_err(io::Error::from)?;
    Ok((dir, file))
}

// The caller holds the per-claim lock. Check the literal durable bytes on
// every poll, without creating and syncing a temporary file on a cache hit.
fn retained_matches(path: &Path, expected: &[u8]) -> io::Result<bool> {
    use std::io::Read;
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != expected.len() as u64 {
        return Err(invalid("invalid evaluation journal record"));
    }
    let mut bytes = Vec::new();
    file.take(expected.len() as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.as_slice() != expected {
        return Err(invalid("conflicting evaluation journal record"));
    }
    Ok(true)
}

impl EvaluationWorker<'_> {
    /// Poll once per selected view or evidence arrival, outside the consensus
    /// callback lock. A saved mismatch never confers approval or spending authority.
    #[allow(clippy::too_many_arguments)]
    pub fn poll(
        &self,
        inputs: &ExecInputBatch<'_>,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        close: Hash64,
        slot: u64,
        original: Hash64,
        deadline: Instant,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationProgress> {
        let epoch = stable_import_epoch(native)?;
        let generation = native.palw_producer_read_generation_v1();
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let check = || -> io::Result<()> {
            check_audit_view(native, point.block, epoch)?;
            if generation != native.palw_producer_read_generation_v1() || native.is_consensus_in_transitional_ibd_state() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Ok(())
        };
        check()?;
        if self.max_blocks == 0 {
            return Err(invalid("missing evaluation history budget"));
        }
        let branch = inputs.derive_native_at_parent(native, state, close, slot, self.max_close_bytes)?;
        let input = &branch.input;
        let draw = state.qf1_bound_panel_draw(input.chain, original, branch.parent).ok_or(io::ErrorKind::WouldBlock)?;
        let receipt = draw.original_block;
        let (claim, intake) = state.qf1_original_for_slot(close, slot)?.ok_or(io::ErrorKind::WouldBlock)?;
        if !branch.native_certificate
            || !matches!(input.terms.qf1, Some(Qf1Use::LocalInference(_)))
            || claim != original
            || intake.registration.as_bytes() != input.registration_key
            || (intake.original_block, intake.deadline) != (receipt, draw.deadline)
            || draw.deadline != input.terms.deadline_exclusive_daa
            || state.qf1_evaluation_actor(original) != Some(actor_id(self.key))
            || actor_id(self.key) == actor_id(input.owner)
            || !native.is_chain_ancestor_of(draw.certificate, branch.parent).map_err(io::Error::other)?
        {
            return Err(invalid("different QF1 evaluation assignment"));
        }
        let live = || -> io::Result<()> {
            if point.daa_score >= draw.deadline || native.get_virtual_daa_score() >= draw.deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            input.check_live(native)?;
            check()
        };
        let (dir, _guard) = claim_lock(self.directory, original)?;
        let waiting = format!("evaluation-{}.waiting", Hash64::from_bytes(draw.duty));
        let saved = evaluation_filing::read(self.directory, original, receipt)?;
        // Keep a private copy before scanning history or consulting the fee
        // preflight. Only the final .filing file is visible to ReadyFees.
        let staged = format!("evaluation-{receipt}.candidate");
        let saved = match saved {
            Some(bytes) => Some(bytes),
            None => evaluation_filing::read_named(self.directory, original, receipt, &staged)?,
        };
        let fresh = saved.is_none();
        let payload = if let Some(payload) = saved {
            payload
        } else {
            live()?;
            let duty = borsh::to_vec(&draw)?;
            let waiting_saved = retained_matches(&dir.join(&waiting), &duty)?;
            let result = if waiting_saved {
                EvaluationOutcome::NeedsOpening { original, block: receipt }
            } else {
                if !state.qf1_evaluation_reply_open(original) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                match self.resident {
                    Some(slot) => {
                        branch.evaluate_resident_worker(native, state, original, self.key, self.paths, deadline, evidence, slot)?
                    }
                    None => branch.evaluate_native_worker(native, state, original, self.key, self.paths, deadline, evidence)?,
                }
            };
            live()?;
            match result {
                EvaluationOutcome::ApprovalMessage(message) => return Ok(EvaluationProgress::ApprovalMessage(message)),
                // A direct disclosure needs no funded material request, even
                // if the worker is interrupted before staging the candidate.
                EvaluationOutcome::DirectCase { payload, .. } => payload,
                EvaluationOutcome::NeedsOpening { original: target, block } => {
                    if (target, block) != (original, receipt) {
                        return Err(invalid("different QF1 mismatch receipt"));
                    }
                    if !waiting_saved {
                        retain_once(&dir, &waiting, &duty)?;
                    }
                    let bytes;
                    let carrier = if let Some(carrier) = evidence {
                        carrier
                    } else if [LastChunk, End].into_iter().all(|r| state.qf1_public_answer_request(original, r).is_some()) {
                        bytes = branch.read_shared_end(native, state, original, self.max_blocks)?;
                        Qf1TerminalCarrier { relation: Qf1TerminalRelation::End, original_block: receipt, disclosure: &bytes }
                    } else {
                        check()?;
                        return Ok(EvaluationProgress::NeedsOpening { receipt });
                    };
                    if carrier.original_block != receipt {
                        return Err(invalid("different QF1 opening receipt"));
                    }
                    carrier.encode().map_err(|_| invalid("invalid evaluation opening"))?
                }
            }
        };
        let carrier = Qf1TerminalCarrier::decode(&payload).map_err(|_| invalid("invalid evaluation filing"))?;
        let case = branch.resolve_case(native, original, carrier)?;
        check()?;
        if case.outcome != TerminalOutcome::ComputationRefuted {
            if fresh {
                return Ok(EvaluationProgress::NeedsOpening { receipt });
            }
            return Err(invalid("saved evaluation evidence does not refute the claim"));
        }
        if fresh {
            live()?;
            retain_once(&dir, &staged, &payload)?;
        }
        let marker = case.marker();
        if let Some((case, verdict)) = branch.observe_evaluation_case(native, original, receipt, marker, &payload, self.max_blocks)? {
            check()?;
            return observed(
                case,
                verdict,
                state.qf1_terminal_verdict_pending(&verdict, point.daa_score),
                state.qf1_court_outcome(original),
            );
        }
        live()?;
        let [body, reference] =
            native.palw_qf1_evaluation_filing(branch.parent, original, &payload)?.ok_or(io::ErrorKind::WouldBlock)?;
        let reference = Moe2AwardReference::decode(&reference).map_err(|e| invalid(e.reason()))?;
        if body != payload
            || (reference.claim, reference.close, reference.slot, reference.attempt) != (original, close, slot, input.attempt)
        {
            return Err(invalid("different QF1 evaluation filing"));
        }
        live()?;
        let filing = evaluation_filing::filename(receipt);
        if !retained_matches(&dir.join(&filing), &payload)? {
            retain_once(&dir, &filing, &payload)?;
        }
        check()?;
        Ok(EvaluationProgress::Queued { marker })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatch_journal_survives_restart_and_excludes_parallel_writers() {
        let root = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(13);
        let (dir, guard) = claim_lock(root.path(), claim).unwrap();
        assert!(claim_lock(root.path(), claim).is_err());
        retain_once(&dir, "duty.waiting", b"original duty").unwrap();
        drop(guard);
        let (same, _guard) = claim_lock(root.path(), claim).unwrap();
        retain_once(&same, "duty.waiting", b"original duty").unwrap();
        assert!(retain_once(&same, "duty.waiting", b"different draw").is_err());
    }

    #[test]
    fn waiting_and_filing_are_checked_again_without_replacing_the_original() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("duty.waiting");
        assert!(!retained_matches(&path, b"original").unwrap());
        retain_once(root.path(), "duty.waiting", b"original").unwrap();
        assert!(retained_matches(&path, b"original").unwrap());
        assert!(retained_matches(&path, b"modified").is_err());
        assert!(retained_matches(&path, b"orig").is_err());
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(retained_matches(&link, b"original").is_err());
        assert!(retained_matches(root.path(), b"original").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn interrupted_candidate_is_invisible_to_fee_plan_until_handoff() {
        let root = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(1);
        let receipt = Hash64::from_u64_word(2);
        let (dir, _guard) = claim_lock(root.path(), claim).unwrap();
        let payload =
            Qf1TerminalCarrier { relation: Qf1TerminalRelation::Stop, original_block: receipt, disclosure: &[1] }.encode().unwrap();
        let candidate = format!("evaluation-{receipt}.candidate");
        retain_once(&dir, &candidate, &payload).unwrap();
        assert_eq!(evaluation_filing::read(root.path(), claim, receipt).unwrap(), None);
        let saved = evaluation_filing::read_named(root.path(), claim, receipt, &candidate).unwrap().unwrap();
        assert_eq!(saved, payload);
        retain_once(&dir, &evaluation_filing::filename(receipt), &saved).unwrap();
        assert_eq!(evaluation_filing::read(root.path(), claim, receipt).unwrap(), Some(payload));
        assert_eq!(evaluation_filing::read(root.path(), claim, Hash64::from_u64_word(3)).unwrap(), None);
    }

    #[test]
    fn inclusion_alone_cannot_establish_a_court_decision() {
        let block = Hash64::from_u64_word(1);
        let decision = Hash64::from_u64_word(2);
        let mut case =
            PublishedTerminalCase { block, receipt: Hash64::from_u64_word(3), relation: Qf1TerminalRelation::Stop, verdict: None };
        assert_eq!(
            observed(case, [4; 64], true, Some(Qf1CourtOutcome::Pending)).unwrap(),
            EvaluationProgress::CaseAccepted { case: block, verdict_marker: [4; 64] }
        );
        assert!(observed(case, [4; 64], false, Some(Qf1CourtOutcome::Refuted)).is_err());
        case.verdict = Some((decision, TerminalOutcome::ComputationRefuted));
        assert!(observed(case, [4; 64], true, Some(Qf1CourtOutcome::Pending)).is_err());
        assert_eq!(
            observed(case, [4; 64], false, Some(Qf1CourtOutcome::Refuted)).unwrap(),
            EvaluationProgress::Refuted { case: block, decision }
        );
    }
}
