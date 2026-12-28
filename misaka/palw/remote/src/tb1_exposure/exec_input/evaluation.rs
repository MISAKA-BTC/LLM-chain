//! Non-paying, one-seat replay. A local mismatch is not a Court decision.
//! Only a disclosure authenticated by the existing local relation can be filed.
use super::*;
use std::time::Instant;
use crate::tb1_exposure::{
    exec_input::{check_audit_view, evaluation_worker::ResidentReplay, terminal_case::TerminalOutcome},
    qf1::Qf1Use,
    stable_import_epoch,
};
use kaspa_consensus_core::{
    palw_state_v2::{PalwChainStateV2, Qf1CourtOutcome},
    palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
};

#[derive(Debug, PartialEq, Eq)]
pub enum EvaluationOutcome {
    /// Message for the selected seat, never an award or settlement reference.
    ApprovalMessage([u8; 64]),
    /// Existing case payload and coinbase marker. Inclusion and verdict are separate.
    DirectCase {
        marker: [u8; 64],
        payload: Vec<u8>,
    },
    NeedsOpening {
        original: Hash64,
        block: Hash64,
    },
}

/// The message-only worker API keeps the filing or missing coordinates
/// accessible through io::Error::get_ref without repeating inference.
#[derive(Debug, thiserror::Error)]
#[error("different replayed local QF1 Original, no approval")]
pub struct EvaluationMismatch(pub EvaluationOutcome);

impl EvaluationOutcome {
    pub(super) fn message(self) -> io::Result<[u8; 64]> {
        match self {
            Self::ApprovalMessage(message) => Ok(message),
            Self::DirectCase { .. } => Err(io::Error::new(io::ErrorKind::InvalidData, EvaluationMismatch(self))),
            Self::NeedsOpening { .. } => Err(io::Error::new(io::ErrorKind::WouldBlock, EvaluationMismatch(self))),
        }
    }
}

pub(super) fn local(input: &DerivedExecInput<'_>) -> bool {
    matches!(input.terms.qf1, Some(Qf1Use::LocalInference(_)))
}

fn check_seat(selected: &[Hash64], actor: Hash64, executor: Hash64, producer: Option<Hash64>) -> io::Result<()> {
    if selected != [actor] || actor == executor || producer == Some(actor) {
        return Err(invalid("QF1 evaluation requires one selected non-producing actor"));
    }
    Ok(())
}

fn resolve(
    draw: &PanelReplayDuty,
    actor: Hash64,
    claimed: &LocalOriginalBody,
    replay: &LocalOriginalBody,
    evidence: Option<Qf1TerminalCarrier<'_>>,
    judge: impl FnOnce(Qf1TerminalCarrier<'_>) -> io::Result<(TerminalOutcome, [u8; 64])>,
) -> io::Result<EvaluationOutcome> {
    if let Some(carrier) = evidence {
        if carrier.original_block != draw.original_block {
            return Err(invalid("QF1 evaluation opening from another receipt"));
        }
        let payload = carrier.encode().map_err(|_| invalid("invalid QF1 evaluation disclosure"))?;
        let (verdict, marker) = judge(carrier)?;
        if verdict == TerminalOutcome::ComputationRefuted {
            return Ok(EvaluationOutcome::DirectCase { marker, payload });
        }
    }
    if claimed != replay {
        return Ok(EvaluationOutcome::NeedsOpening { original: draw.original, block: draw.original_block });
    }
    Ok(EvaluationOutcome::ApprovalMessage(replay_message(&draw.duty, actor)))
}

// Neither origin can choose a different actor, deadline, or Original.
enum Replay<'a, 'b> {
    Local(&'a LocalInstance<'b>),
    Worker(&'a Qf1WorkerPaths<'b>, Instant, Option<&'a ResidentReplay>),
}

fn independent_body(mut command: std::process::Command, deadline: Instant) -> io::Result<LocalOriginalBody> {
    // Supplying the producer's length or ticket could cause an early exit
    // on mismatch, before the child has completed its own replay.
    command.arg("--worker-evaluation-body");
    worker::run(command, deadline)
}

impl Replay<'_, '_> {
    fn check_time(&self) -> io::Result<()> {
        if let Self::Worker(_, deadline, _) = self
            && Instant::now() >= *deadline
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }

    fn produce(&self, native: &dyn ConsensusApi, input: &DerivedExecInput<'_>, view: &EvaluationView, draw: &PanelReplayDuty, claimed: &LocalOriginalBody) -> io::Result<LocalOriginalBody> {
        match self {
            Self::Local(instance) => Ok(input.produce_qf1_original(native, instance, None).map_err(io::Error::other)?.body()),
            Self::Worker(paths, deadline, Some(slot)) => {
                let body = slot.request(native, input, view.tip, view.epoch, draw, claimed, paths, *deadline)?;
                input.checked_qf1_roots(&body)?;
                Ok(body)
            }
            Self::Worker(paths, deadline, None) => {
                self.check_time()?;
                let mut tokens = tempfile::NamedTempFile::new()?;
                serde_json::to_writer(tokens.as_file_mut(), input.tokens())?;
                let command = input.qf1_worker_command(native, paths, tokens.path())?;
                view.check(native)?;
                let body = independent_body(command, *deadline)?;
                self.check_time()?;
                input.checked_qf1_roots(&body)?;
                Ok(body)
            }
        }
    }
}

struct EvaluationView {
    tip: Hash64,
    epoch: u64,
    publication: Option<u64>,
}

impl EvaluationView {
    fn capture(native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Self> {
        let publication = native.palw_producer_read_generation_v1();
        let epoch = stable_import_epoch(native)?;
        let view = Self { tip, epoch, publication };
        view.check(native)?;
        Ok(view)
    }

    fn check(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        check_audit_view(native, self.tip, self.epoch)?;
        if self.publication != native.palw_producer_read_generation_v1() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate(
    native: &dyn ConsensusApi,
    input: &DerivedExecInput<'_>,
    draw: &PanelReplayDuty,
    run: &Replay<'_, '_>,
    view: &EvaluationView,
    key: &MLDSA87VerificationKey,
    producer: Option<Hash64>,
    certified: bool,
    evidence: Option<Qf1TerminalCarrier<'_>>,
) -> io::Result<EvaluationOutcome> {
    if !local(input) || draw.chain != input.chain || draw.deadline != input.terms.deadline_exclusive_daa {
        return Err(invalid("QF1 evaluation differs from the signed local registration"));
    }
    let actor = actor_id(key);
    check_seat(&draw.selected, actor, actor_id(input.owner), producer)?;
    let read_claim = || {
        let (body, owner) = read_published_qf1_original(native, draw.original_block)?;
        if input.read_qf1_original(native, draw.original_block, &body, &owner)? != draw.original {
            return Err(invalid("different QF1 evaluation Original"));
        }
        Ok(body)
    };
    let body = read_claim()?;
    view.check(native)?;
    let replay = run.produce(native, input, view, draw, &body)?;
    view.check(native)?;
    if matches!(run, Replay::Worker(..)) && read_claim()? != body {
        return Err(invalid("QF1 evaluation Original changed during worker replay"));
    }
    // Only an authenticated disclosure can establish a direct case. A
    // subprocess returns roots, never Court evidence or a local verdict.
    let program;
    let disclosure = if let Replay::Local(instance) = run
        && evidence.is_none() && certified && body.counts[3] != replay.counts[3]
    {
        program = instance.program_disclosure().map_err(io::Error::other)?;
        Some(Qf1TerminalCarrier {
            relation: Qf1TerminalRelation::TraceGeometry,
            original_block: draw.original_block,
            disclosure: &program,
        })
    } else {
        evidence
    };
    resolve(draw, actor, &body, &replay, disclosure, |carrier| {
        let case = input.judge_disclosure(native, draw.original, &body, carrier, certified)?;
        Ok((case.outcome, case.marker()))
    })
}

impl LocalReplayDraw {
    /// Evaluate the frozen one-seat cut. Stop and End use the producer's
    /// authenticated openings, never the verifier's own replacement trace.
    pub fn evaluate_published_original(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        instance: &LocalInstance<'_>,
        key: &MLDSA87VerificationKey,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        self.evaluate_published(native, input, key, Replay::Local(instance), evidence)
    }

    /// One-seat non-paying evaluation with an operator-configured verifier.
    /// The parent authenticates both the Original and any supplied disclosure.
    pub fn evaluate_published_worker(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        key: &MLDSA87VerificationKey,
        paths: &Qf1WorkerPaths<'_>,
        deadline: Instant,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        self.evaluate_published(native, input, key, Replay::Worker(paths, deadline, None), evidence)
    }

    fn evaluate_published(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        key: &MLDSA87VerificationKey,
        run: Replay<'_, '_>,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        run.check_time()?;
        let view = EvaluationView::capture(native, native.get_sink())?;
        self.live(native)?;
        let result = evaluate(native, input, &self.replay_duty(), &run, &view, key, None, false, evidence)?;
        self.live(native)?;
        view.check(native)?;
        run.check_time()?;
        Ok(result)
    }
}

impl BranchExecInput<'_> {
    /// Reconstruct the native duty on the selected branch, including the
    /// original producer when the receipt recorded a separate bond.
    pub fn evaluate_native_original(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        instance: &LocalInstance<'_>,
        key: &MLDSA87VerificationKey,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        self.evaluate_native(native, state, original, key, Replay::Local(instance), evidence)
    }

    /// Keep the original native draw and Court checks when replay is delegated
    /// to a local child process. Child output alone is never a refutation.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_native_worker(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        key: &MLDSA87VerificationKey,
        paths: &Qf1WorkerPaths<'_>,
        deadline: Instant,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        self.evaluate_native(native, state, original, key, Replay::Worker(paths, deadline, None), evidence)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::tb1_exposure::exec_input) fn evaluate_resident_worker(
        &self, native: &dyn ConsensusApi, state: &PalwChainStateV2, original: Hash64, key: &MLDSA87VerificationKey,
        paths: &Qf1WorkerPaths<'_>, deadline: Instant, evidence: Option<Qf1TerminalCarrier<'_>>, slot: &ResidentReplay,
    ) -> io::Result<EvaluationOutcome> {
        self.evaluate_native(native, state, original, key, Replay::Worker(paths, deadline, Some(slot)), evidence)
    }

    fn evaluate_native(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        key: &MLDSA87VerificationKey,
        run: Replay<'_, '_>,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationOutcome> {
        run.check_time()?;
        let view = EvaluationView::capture(native, self.parent)?;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let draw = state.qf1_panel_draw(original).ok_or(io::ErrorKind::WouldBlock)?;
        if !self.native_certificate
            || point.block != self.parent
            || draw.original != original
            || state.qf1_original_receipt(original) != Some((draw.original_block, draw.deadline))
            || !native.is_chain_ancestor_of(draw.certificate, self.parent).map_err(io::Error::other)?
            || state.qf1_court_outcome(original) != Some(Qf1CourtOutcome::Pending)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if point.daa_score >= draw.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let producer = state
            .qf1_original_producer(original, draw.original_block)
            .map(|bond| {
                let bytes = &state.bond(&bond).ok_or(io::ErrorKind::WouldBlock)?.pubkey;
                let key = bytes.as_slice().try_into().map_err(|_| invalid("invalid QF1 evaluation producer"))?;
                Ok::<_, io::Error>(actor_id(&MLDSA87VerificationKey::new(key)))
            })
            .transpose()?;
        let mut result = evaluate(native, &self.input, &draw, &run, &view, key, producer, true, evidence)?;
        // Use the same bounded selected-chain reader as the public monitor.
        // Do not derive an award reference or a funded request for evaluation.
        use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord::{End, LastChunk};
        // The supervised worker journals the mismatch before doing any history I/O.
        if matches!(run, Replay::Local(_))
            && matches!(result, EvaluationOutcome::NeedsOpening { .. })
            && evidence.is_none()
            && [LastChunk, End].into_iter().all(|record| state.qf1_public_answer_request(original, record).is_some())
        {
            let disclosure = self.read_shared_end(native, state, original, 64)?;
            let carrier = Qf1TerminalCarrier {
                relation: Qf1TerminalRelation::End,
                original_block: draw.original_block,
                disclosure: &disclosure,
            };
            let (body, owner) = read_published_qf1_original(native, draw.original_block)?;
            if self.input.read_qf1_original(native, draw.original_block, &body, &owner)? != original {
                return Err(invalid("different QF1 End receipt"));
            }
            let case = self.input.judge_disclosure(native, original, &body, carrier, self.native_certificate)?;
            if case.outcome == TerminalOutcome::ComputationRefuted {
                result = EvaluationOutcome::DirectCase {
                    marker: case.marker(),
                    payload: carrier.encode().map_err(|_| invalid("invalid QF1 End disclosure"))?,
                };
            }
        }
        if matches!(result, EvaluationOutcome::ApprovalMessage(_)) && !state.qf1_evaluation_reply_open(original) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.input.check_live(native)?;
        view.check(native)?;
        run.check_time()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw() -> PanelReplayDuty {
        PanelReplayDuty {
            chain: [1; 64],
            original: Hash64::from_bytes([2; 64]),
            original_block: Hash64::from_bytes([3; 64]),
            certificate: Hash64::from_bytes([4; 64]),
            deadline: 10,
            duty: [5; 64],
            selected: vec![Hash64::from_bytes([6; 64])],
        }
    }

    fn body() -> LocalOriginalBody {
        LocalOriginalBody { counts: [1, 1, 1, 100], roots: [Hash64::from_bytes([7; 64]); 4], ticket: [8; 32] }
    }

    #[test]
    fn evaluation_rechecks_publication_epoch_and_tip_after_full_replay() {
        use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};

        #[derive(Clone, Copy)]
        struct Branch {
            tip: Hash64,
            epoch: u64,
            publication: Option<u64>,
        }

        impl ConsensusApi for Branch {
            fn get_sink(&self) -> Hash64 {
                self.tip
            }

            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                Ok((PruningImportSessionStateV1 { epoch: self.epoch, ..Default::default() }, true))
            }

            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                self.publication
            }
        }

        let branch = Branch { tip: draw().certificate, epoch: 3, publication: Some(10) };
        let pinned = EvaluationView::capture(&branch, branch.tip).unwrap();
        pinned.check(&branch).unwrap();
        for changed in [
            Branch { publication: Some(12), ..branch },
            Branch { publication: None, ..branch },
            Branch { epoch: 4, ..branch },
            Branch { tip: draw().original_block, ..branch },
        ] {
            assert_eq!(pinned.check(&changed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[cfg(unix)]
    #[test]
    fn worker_mismatch_returns_original_coordinates_but_exit_and_bad_output_do_not() {
        let duty = draw();
        let claimed = body();
        let mut different = claimed.clone();
        different.roots[3] = Hash64::default();
        let run = |value: &str, exit: u8, deadline: Instant| {
            let mut command = std::process::Command::new("/bin/sh");
            command.args([
                "-c",
                r#"test "$#" = 3 && test "$1" = --worker-evaluation-body && test "$2" = --job-timeout-ms || exit 3
                   printf '%s' "$BODY"; exit "$STATUS""#,
                "worker",
            ]);
            command.env("BODY", value).env("STATUS", exit.to_string());
            let replay = independent_body(command, deadline)?;
            resolve(&duty, duty.selected[0], &claimed, &replay, None, |_| unreachable!())
        };
        let end = || Instant::now() + std::time::Duration::from_secs(5);
        let matched = serde_json::to_string(&claimed).unwrap();
        let mismatch = serde_json::to_string(&different).unwrap();
        let outcome = run(&mismatch, 0, end()).unwrap();
        let error = outcome.message().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        let missing = error.get_ref().unwrap().downcast_ref::<EvaluationMismatch>().unwrap();
        assert_eq!(missing.0, EvaluationOutcome::NeedsOpening { original: duty.original, block: duty.original_block });
        assert!(matches!(run(&matched, 0, end()).unwrap(), EvaluationOutcome::ApprovalMessage(_)));
        for failure in [run(&matched, 1, end()), run(&mismatch, 1, end()), run("{", 0, end())] {
            assert!(failure.unwrap_err().get_ref().and_then(|e| e.downcast_ref::<EvaluationMismatch>()).is_none());
        }
        assert_eq!(run(&matched, 0, Instant::now()).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn evaluation_excludes_executor_producer_and_alternate_seats() {
        let duty = draw();
        let actor = duty.selected[0];
        let other = Hash64::from_bytes([9; 64]);
        check_seat(&duty.selected, actor, other, None).unwrap();
        assert!(check_seat(&duty.selected, actor, actor, None).is_err());
        assert!(check_seat(&duty.selected, actor, other, Some(actor)).is_err());
        assert!(check_seat(&duty.selected, other, actor, None).is_err());
        assert!(check_seat(&[actor, other], actor, other, None).is_err());
        assert!(check_seat(&[], actor, other, None).is_err());
    }

    #[test]
    fn evaluation_compares_every_root_count_and_ticket_before_approval() {
        let duty = draw();
        let actor = duty.selected[0];
        let claimed = body();
        let decide = |actual: &LocalOriginalBody| resolve(&duty, actor, &claimed, actual, None, |_| unreachable!()).unwrap();
        assert_eq!(decide(&claimed).message().unwrap(), replay_message(&duty.duty, actor));
        for i in 0..4 {
            let mut changed = claimed.clone();
            changed.roots[i] = Hash64::default();
            assert_eq!(decide(&changed).message().unwrap_err().kind(), io::ErrorKind::WouldBlock);
            let mut changed = claimed.clone();
            changed.counts[i] += 1;
            assert!(matches!(decide(&changed), EvaluationOutcome::NeedsOpening { .. }));
        }
        let mut changed = claimed.clone();
        changed.ticket[0] ^= 1;
        assert!(matches!(decide(&changed), EvaluationOutcome::NeedsOpening { .. }));
    }

    #[test]
    fn evaluation_authenticates_a_premature_stop_before_filing() {
        use crate::tb1_exposure::exec_input::stop_case::StopWitness;
        use kaspa_consensus_core::palw_qf1::{TreeBuilder, TreeKind, TreeRoot, terminal::Qf1TerminalContext};
        let duty = draw();
        let attempt = [3; 32];
        let token = 27u32;
        let mut claimed = body();
        let mut stop = [0u8; 18];
        stop[0] = 3;
        stop[1..5].copy_from_slice(&13u32.to_le_bytes());
        stop[5..9].copy_from_slice(&1u32.to_le_bytes());
        stop[9..13].copy_from_slice(&1u32.to_le_bytes());
        stop[13..17].copy_from_slice(&token.to_le_bytes());
        stop[17] = 1;
        let answer = TreeRoot::build(attempt, TreeKind::Answer, std::iter::once(token.to_le_bytes().as_slice()), 1).unwrap();
        let n = claimed.counts[3];
        let index = claimed.stop_index().unwrap();
        let mut trace = TreeBuilder::new(attempt, TreeKind::Trace, n, n, Some(index)).unwrap();
        for i in 0..n {
            trace.push(if i == index { &stop[..] } else { &[0] }).unwrap();
        }
        let (root, path) = trace.finish().unwrap();
        claimed.roots[1] = Hash64::from_bytes(answer.digest);
        claimed.roots[3] = Hash64::from_bytes(root.digest);
        let witness = StopWitness { token, stop, answer_path: vec![], trace_path: path.into_iter().map(Hash64::from_bytes).collect() };
        let mut disclosure = witness.encode();
        let judge = |wire: &[u8]| {
            let case =
                Qf1TerminalCarrier { relation: Qf1TerminalRelation::Stop, original_block: duty.original_block, disclosure: wire };
            resolve(&duty, duty.selected[0], &claimed, &body(), Some(case), |carrier| {
                let w = StopWitness::decode(&claimed, carrier.disclosure)?;
                let context = Qf1TerminalContext { attempt, counts: claimed.counts, roots: &claimed.roots, decode_limit: 2 };
                Ok((context.judge_stop(w.token, &w.stop, &w.answer_path, &w.trace_path)?, [12; 64]))
            })
        };
        assert!(matches!(judge(&disclosure).unwrap(), EvaluationOutcome::DirectCase { .. }));
        disclosure[0] ^= 1;
        assert!(judge(&disclosure).is_err());
    }

    #[test]
    fn evaluation_only_files_a_refuted_relation_on_its_own_receipt() {
        let duty = draw();
        let actor = duty.selected[0];
        let original = body();
        let mut replay = original.clone();
        replay.roots[3] = Hash64::default();
        let wire = Qf1TerminalCarrier { relation: Qf1TerminalRelation::End, original_block: duty.original_block, disclosure: &[1] };
        let other = Qf1TerminalCarrier { original_block: duty.certificate, ..wire };
        assert!(resolve(&duty, actor, &original, &replay, Some(other), |_| unreachable!()).is_err());
        assert!(resolve(&duty, actor, &original, &replay, Some(wire), |_| Err(invalid("missing path"))).is_err());
        let decide = |verdict| resolve(&duty, actor, &original, &replay, Some(wire), |_| Ok((verdict, [11; 64]))).unwrap();
        assert!(matches!(decide(TerminalOutcome::ChallengeNotEstablished), EvaluationOutcome::NeedsOpening { .. }));
        let result = decide(TerminalOutcome::ComputationRefuted);
        assert_eq!(result, EvaluationOutcome::DirectCase { marker: [11; 64], payload: wire.encode().unwrap() });
        let error = result.message().unwrap_err();
        let mismatch = error.get_ref().unwrap().downcast_ref::<EvaluationMismatch>().unwrap();
        assert_eq!(mismatch.0, decide(TerminalOutcome::ComputationRefuted));
    }
}
