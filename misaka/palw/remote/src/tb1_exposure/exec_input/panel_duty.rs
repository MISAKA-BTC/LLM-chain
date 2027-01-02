//! Private PANEL consumers. Candidates and complete-replay duties come from
//! the earlier native close. The dedicated certificate is the only draw input
//! that becomes known after that close. No positive vote grants mining credit.
use super::{original::read_published_qf1_original, *};
pub use kaspa_consensus_core::palw_tb1::panel_reply_carrier::{PublishedPanelApproval, REPLAY_SIGNATURE_DOMAIN, actor_id};
use kaspa_consensus_core::{
    palw_native_settlement_v1::NativeSettlementSnapshotV1,
    palw_tb1::{
        panel_reply_carrier::{
            PANEL_REPLY_KEY_BYTES, PANEL_REPLY_SIGNATURE_BYTES, PanelReplayCut, PanelReplayDuty, encode_panel_replies,
            panel_reply_commitment, replay_message, replay_policy_id,
        },
        releases::Tb1BeaconSeed,
    },
};
use misaka_palw_tir_exec::node::qf1::LocalInstance;

#[path = "evaluation.rs"]
mod evaluation;
pub use evaluation::{EvaluationMismatch, EvaluationOutcome};

/// Look up a signer's accepted replay approval and the first effective
/// computational refutation on the same selected history. The replay identity
/// still requires a separate liability contract before its bond can be debited.
pub fn refuted_panel_approval(
    native: &dyn ConsensusApi,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    original: Hash64,
    signer: Hash64,
) -> io::Result<Option<(PublishedPanelApproval, kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1RefutationReceipt)>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let tip = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
    if native.get_sink() != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let Some(receipt) = state.qf1_first_refutation(original) else { return Ok(None) };
    let Some(approved) = state.qf1_panel_approval_block(original) else { return Ok(None) };
    let draw = state.qf1_panel_draw(original).ok_or_else(|| invalid("missing draw for accepted QF1 approval"))?;
    if draw.original != original || state.qf1_original_receipt(original) != Some((draw.original_block, draw.deadline)) {
        return Err(invalid("QF1 approval differs from the selected Original"));
    }
    if !draw.selected.contains(&signer) {
        return Ok(None);
    }
    let source = super::original::read_accepted_block(native, approved)?;
    let parent = native.get_ghostdag_data(approved).map_err(io::Error::other)?.selected_parent;
    let approval = draw.verify_candidate(native, parent, &source)?;
    if !native.is_chain_ancestor_of(approved, receipt.case).map_err(io::Error::other)?
        || !native.is_chain_ancestor_of(receipt.case, receipt.decision).map_err(io::Error::other)?
        || !native.is_chain_ancestor_of(receipt.decision, tip).map_err(io::Error::other)?
    {
        return Err(invalid("QF1 approval and late refutation do not share the selected history"));
    }
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Some((approval, receipt)))
}

impl BranchExecInput<'_> {
    /// Re-execute the accepted Original for a selected native PANEL actor
    /// before returning the message that actor may sign.
    pub fn replay_native_panel_message(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        instance: &LocalInstance<'_>,
        key: &MLDSA87VerificationKey,
    ) -> io::Result<[u8; 64]> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let point = state.last_point().ok_or_else(|| invalid("missing native PANEL parent"))?;
        let check_tip = || {
            if point.block != self.parent || native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "native PANEL view moved"));
            }
            Ok(())
        };
        check_tip()?;
        let draw = state.qf1_panel_draw(original).ok_or_else(|| invalid("missing native PANEL draw"))?;
        let actor = actor_id(key);
        if draw.original != original
            || draw.chain != self.input.chain
            || !draw.selected.contains(&actor)
            || state.qf1_original_receipt(original) != Some((draw.original_block, draw.deadline))
            || !native.is_chain_ancestor_of(draw.certificate, self.parent).map_err(io::Error::other)?
        {
            return Err(invalid("native PANEL draw differs from selected Original or actor"));
        }
        if point.daa_score >= draw.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if draw.selected.len() == 1 && evaluation::local(&self.input) {
            let result = self.evaluate_native_original(native, state, original, instance, key, None)?;
            check_tip()?;
            return result.message();
        }
        let (claimed, replayed) = self.replay_accepted_original(native, draw.original_block, original, instance)?;
        if claimed != replayed {
            return Err(invalid("different replayed local QF1 Original"));
        }
        check_tip()?;
        Ok(replay_message(&draw.duty, actor))
    }
}

/// Uses the existing integer stake-ticket race with the frozen weights. This
/// private policy commits the seat count and all seats' complete replay duty.
#[derive(Clone, Copy)]
pub struct LocalReplayPolicy {
    seats: u32,
}
impl LocalReplayPolicy {
    pub fn new(seats: u32) -> io::Result<Self> {
        if seats == 0 {
            return Err(invalid("empty local PANEL"));
        }
        Ok(Self { seats })
    }
    /// Private evidence file, in draw order: one ML-DSA-87 public key and
    /// signature per seat. The native receipt authenticates the decoded rows.
    pub fn read_reply_evidence(self, mut input: impl io::Read) -> io::Result<Vec<(MLDSA87VerificationKey, MLDSA87Signature)>> {
        let mut rows = Vec::new();
        for _ in 0..self.seats {
            let mut key = [0; PANEL_REPLY_KEY_BYTES];
            let mut signature = [0; PANEL_REPLY_SIGNATURE_BYTES];
            input.read_exact(&mut key)?;
            input.read_exact(&mut signature)?;
            rows.push((MLDSA87VerificationKey::new(key), MLDSA87Signature::new(signature)));
        }
        if input.read(&mut [0; 1])? != 0 {
            return Err(invalid("extra local PANEL reply evidence"));
        }
        Ok(rows)
    }
    pub fn id(self) -> Hash64 {
        replay_policy_id(self.seats)
    }
}

pub struct LocalReplayDraw {
    chain: [u8; 64],
    original: Hash64,
    receipt: Hash64,
    close: Hash64,
    certificate: Hash64,
    deadline: u64,
    selected: Vec<Hash64>,
    duty: [u8; 64],
}

impl LocalPanelCut {
    #[allow(clippy::too_many_arguments)]
    pub fn draw_replays(
        &self,
        native: &dyn ConsensusApi,
        close: Hash64,
        gate: &NativePublicationGate,
        batch: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
    ) -> io::Result<LocalReplayDraw> {
        let tip = native.get_sink();
        let freeze = self.resolve(native, close, q)?;
        let draw = self.reconstruct_draw(close, gate, certificate, original, policy, freeze, || {
            gate.read_seed(native, batch, certificate, rows, q, limits)
        })?;
        draw.live(native)?;
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(draw)
    }

    /// Draw the live PANEL seats from the shares recorded in the batch block.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_published_replays(
        &self,
        native: &dyn ConsensusApi,
        close: Hash64,
        gate: &NativePublicationGate,
        batch: Hash64,
        certificate: Hash64,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
    ) -> io::Result<LocalReplayDraw> {
        let tip = native.get_sink();
        let freeze = self.resolve(native, close, q)?;
        let draw = self.reconstruct_draw(close, gate, certificate, original, policy, freeze, || {
            gate.read_published_seed(native, batch, certificate, q, limits)
        })?;
        draw.live(native)?;
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(draw)
    }

    /// Recover the private duty after the live signing window. Callers still
    /// have to check the included reply or expiry against this selected branch.
    #[allow(clippy::too_many_arguments)]
    pub fn recorded_draw(
        &self,
        native: &dyn ConsensusApi,
        close: Hash64,
        gate: &NativePublicationGate,
        batch: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
    ) -> io::Result<LocalReplayDraw> {
        let tip = native.get_sink();
        let (freeze, _) = self.resolve_on_selected_branch(native, close, q)?;
        let draw = self.reconstruct_draw(close, gate, certificate, original, policy, freeze, || {
            gate.read_seed(native, batch, certificate, rows, q, limits)
        })?;
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(draw)
    }

    /// Verify a previously included reply set from its retained cut and publication
    /// evidence, including when the original deadline has elapsed.
    #[allow(clippy::too_many_arguments)]
    pub fn read_recorded_replies(
        &self,
        native: &dyn ConsensusApi,
        close: Hash64,
        gate: &NativePublicationGate,
        batch: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
        block: Hash64,
        replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)],
    ) -> io::Result<()> {
        let tip = native.get_sink();
        let draw = self.recorded_draw(native, close, gate, batch, certificate, rows, q, limits, original, policy)?;
        draw.read_replies(native, block, replies)?;
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    /// Reconstruct the draw and verify its published reply set for a
    /// candidate's authenticated selected parent. The accepting block must
    /// be timely even when the candidate follows the original deadline.
    #[allow(clippy::too_many_arguments)]
    pub fn read_published_approval_at_parent(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        close: Hash64,
        gate: &NativePublicationGate,
        batch: Hash64,
        certificate: Hash64,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
        block: Hash64,
    ) -> io::Result<PublishedPanelApproval> {
        let freeze = self.resolve_at_parent(native, close, parent, q)?;
        let draw = self.reconstruct_draw(close, gate, certificate, original, policy, freeze, || {
            gate.read_published_seed_at_parent(native, parent, settlement, batch, certificate, q, limits)
        })?;
        draw.read_published_replies_on_branch(native, parent, block)
    }

    #[allow(clippy::too_many_arguments)]
    fn reconstruct_draw(
        &self,
        close: Hash64,
        gate: &NativePublicationGate,
        certificate: Hash64,
        original: Hash64,
        policy: LocalReplayPolicy,
        freeze: Tb1HolderFreeze,
        read_seed: impl FnOnce() -> io::Result<Tb1BeaconSeed>,
    ) -> io::Result<LocalReplayDraw> {
        let draw = self.replay_cut(close, gate, original, policy, freeze)?.draw(certificate, read_seed()?)?;
        Ok(LocalReplayDraw {
            chain: draw.chain,
            original: draw.original,
            receipt: draw.original_block,
            close,
            certificate: draw.certificate,
            deadline: draw.deadline,
            selected: draw.selected,
            duty: draw.duty,
        })
    }

    fn replay_cut(
        &self,
        close: Hash64,
        gate: &NativePublicationGate,
        original: Hash64,
        policy: LocalReplayPolicy,
        freeze: Tb1HolderFreeze,
    ) -> io::Result<PanelReplayCut<'_>> {
        let receipt = self.receipts.iter().find(|r| r.original == original).ok_or_else(|| invalid("Original outside PANEL cut"))?;
        if !receipt.meets_target
            || policy.id().as_bytes() != self.closure.policy_root
            || gate.holder_freeze().accepting_block != close
            || gate.holder_freeze().freeze_id != freeze.freeze_id
        {
            return Err(invalid("different PANEL policy, Original or publication gate"));
        }
        Ok(PanelReplayCut {
            closure: &self.closure,
            close,
            freeze_id: freeze.freeze_id,
            original,
            original_block: receipt.block,
            deadline: receipt.deadline,
            candidates: &self.candidates,
            seats: policy.seats,
        })
    }

    /// Recover the block-owned draw from an in-flight PANEL certificate.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_replays_in_candidate(
        &self,
        native: &dyn ConsensusApi,
        close: Hash64,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        gate: &NativePublicationGate,
        batch: Hash64,
        candidate: &kaspa_consensus_core::block::Block,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
        original: Hash64,
        policy: LocalReplayPolicy,
    ) -> io::Result<PanelReplayDuty> {
        let freeze = self.resolve_at_parent(native, close, parent, q)?;
        let cut = self.replay_cut(close, gate, original, policy, freeze)?;
        let publication = gate.verify_published_candidate(native, parent, settlement, batch, candidate, q, limits)?;
        cut.draw_for_candidate(&publication)
    }
}
impl LocalReplayDraw {
    pub fn selected(&self) -> &[Hash64] {
        &self.selected
    }
    fn branch(&self, native: &dyn ConsensusApi) -> io::Result<(u64, Hash64)> {
        let (state, daa, tip) = anchor_state(native, self.close)?;
        if !matches!(state, AnchorState::Finalized) || !native.is_chain_ancestor_of(self.certificate, tip).map_err(io::Error::other)? {
            return Err(invalid("local PANEL duty outside live history"));
        }
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((daa, tip))
    }
    fn live(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (daa, _) = self.branch(native)?;
        if daa >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
    fn message(&self, key: &MLDSA87VerificationKey) -> io::Result<[u8; 64]> {
        let actor = actor_id(key);
        if !self.selected.contains(&actor) {
            return Err(invalid("actor not selected for local replay"));
        }
        Ok(replay_message(&self.duty, actor))
    }

    /// Prepare a full replay in the verifier's own worker process. The draw
    /// and published Original supply the expectations before the child starts.
    pub fn published_worker_command(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        key: &MLDSA87VerificationKey,
        paths: &Qf1WorkerPaths<'_>,
        input_json: &std::path::Path,
    ) -> io::Result<std::process::Command> {
        self.message(key)?;
        self.live(native)?;
        if evaluation::local(input) && self.selected.len() == 1 {
            if self.chain != input.chain || self.deadline != input.terms.deadline_exclusive_daa || actor_id(input.owner) == actor_id(key) {
                return Err(invalid("invalid QF1 evaluation worker duty"));
            }
        }
        let (body, owner) = read_published_qf1_original(native, self.receipt)?;
        if input.read_qf1_original(native, self.receipt, &body, &owner)? != self.original {
            return Err(invalid("different PANEL Original"));
        }
        let mut command = input.qf1_worker_command(native, paths, input_json)?;
        command
            .arg("--verify-original")
            .arg(body.counts[1].to_string())
            .arg(faster_hex::hex_string(&body.ticket))
            .arg("--verify-trace-count")
            .arg(body.counts[3].to_string());
        self.live(native)?;
        Ok(command)
    }

    /// Re-execute the assigned Original in the verifier's configured process.
    /// Only the parent checks native authority and releases the signing message.
    pub fn replay_published_worker_message(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        key: &MLDSA87VerificationKey,
        paths: &Qf1WorkerPaths<'_>,
        deadline: std::time::Instant,
    ) -> io::Result<[u8; 64]> {
        if self.selected.len() == 1 && evaluation::local(input) {
            return self.evaluate_published_worker(native, input, key, paths, deadline, None)?.message();
        }
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let tip = native.get_sink();
        let mut tokens = tempfile::NamedTempFile::new()?;
        serde_json::to_writer(tokens.as_file_mut(), input.tokens())?;
        let command = self.published_worker_command(native, input, key, paths, tokens.path())?;
        let replay = worker::replay_body(command, deadline)?;
        let (body, owner) = read_published_qf1_original(native, self.receipt)?;
        if replay != body || input.read_qf1_original(native, self.receipt, &body, &owner)? != self.original {
            return Err(invalid("worker replay differs from published PANEL Original"));
        }
        self.live(native)?;
        crate::tb1_exposure::exec_input::check_audit_view(native, tip, epoch)?;
        if std::time::Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.message(key)
    }

    /// Read the assigned Original from its source block, then independently
    /// rerun the complete execution before producing the replay message.
    pub fn replay_published_message(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        instance: &LocalInstance<'_>,
        key: &MLDSA87VerificationKey,
    ) -> io::Result<[u8; 64]> {
        if self.selected.len() == 1 && evaluation::local(input) {
            return self.evaluate_published_original(native, input, instance, key, None)?.message();
        }
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let tip = native.get_sink();
        self.live(native)?;
        let (body, owner) = read_published_qf1_original(native, self.receipt)?;
        let message = self.replay_message(native, input, instance, &body, &owner, key)?;
        crate::tb1_exposure::exec_input::check_audit_view(native, tip, epoch)?;
        Ok(message)
    }

    /// This producer path executes the selected Original from the registered
    /// model, even if the caller already computed a trace before the draw.
    pub fn replay_message(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        instance: &LocalInstance<'_>,
        body: &LocalOriginalBody,
        owner: &MLDSA87Signature,
        key: &MLDSA87VerificationKey,
    ) -> io::Result<[u8; 64]> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let tip = native.get_sink();
        let msg = self.message(key)?;
        self.live(native)?;
        if input.read_qf1_original(native, self.receipt, body, owner)? != self.original {
            return Err(invalid("different PANEL Original"));
        }
        if self.selected.len() == 1 && evaluation::local(input) {
            let result = self.evaluate_published_original(native, input, instance, key, None)?;
            crate::tb1_exposure::exec_input::check_audit_view(native, tip, epoch)?;
            return result.message();
        }
        let len = u32::try_from(body.counts[1]).map_err(|_| invalid("answer length overflow"))?;
        let expected = misaka_palw_tir_exec::node::qf1::OriginalExpectation { ticket: body.ticket, trace_count: Some(body.counts[3]) };
        let replay = input.replay_qf1_with_expectation(native, instance, len, None, Some(expected)).map_err(io::Error::other)?;
        replay.verify(native, body, owner)?;
        self.live(native)?;
        crate::tb1_exposure::exec_input::check_audit_view(native, tip, epoch)?;
        Ok(msg)
    }
    pub fn verify_reply(&self, native: &dyn ConsensusApi, key: &MLDSA87VerificationKey, sig: &MLDSA87Signature) -> io::Result<()> {
        let msg = self.message(key)?;
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(key, &msg, REPLAY_SIGNATURE_DOMAIN, sig).map_err(|_| invalid("invalid local PANEL reply"))?;
        self.live(native)
    }
}

impl LocalReplayDraw {
    /// All seats, in draw order. An omitted seat or repeated key cannot close the duty batch.
    pub fn reply_commitment(
        &self,
        native: &dyn ConsensusApi,
        replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)],
    ) -> io::Result<[u8; 64]> {
        let (daa, tip) = self.branch(native)?;
        if daa >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let marker = self.replies_marker(replies);
        if self.branch(native)?.1 != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        marker
    }

    /// Prepare the existing commitment and its complete signed reply payload.
    pub fn publish_replies(
        &self,
        native: &dyn ConsensusApi,
        replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)],
    ) -> io::Result<([u8; 64], Vec<u8>)> {
        Ok((self.reply_commitment(native, replies)?, encode_panel_replies(replies)))
    }

    fn replies_marker(&self, replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)]) -> io::Result<[u8; 64]> {
        panel_reply_commitment(&self.duty, &self.selected, replies)
    }
    pub fn read_replies(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)],
    ) -> io::Result<()> {
        let (_, tip) = self.branch(native)?;
        let marker = self.replies_marker(replies)?;
        self.check_reply_block(native, tip, block)?;
        self.check_reply_marker(native, block, &marker)?;
        if self.branch(native)?.1 != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    pub fn read_published_replies(&self, native: &dyn ConsensusApi, block: Hash64) -> io::Result<PublishedPanelApproval> {
        let (_, tip) = self.branch(native)?;
        let approval = self.read_published_replies_on_branch(native, tip, block)?;
        if self.branch(native)?.1 != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(approval)
    }

    fn check_reply_block(&self, native: &dyn ConsensusApi, tip: Hash64, block: Hash64) -> io::Result<()> {
        if native.get_header(block).map_err(io::Error::other)?.daa_score >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let parent = native.get_ghostdag_data(block).map_err(io::Error::other)?.selected_parent;
        if !native.is_chain_ancestor_of(self.certificate, parent).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(block, tip).map_err(io::Error::other)?
        {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        Ok(())
    }

    fn check_reply_marker(&self, native: &dyn ConsensusApi, block: Hash64, marker: &[u8; 64]) -> io::Result<()> {
        if !native.palw_coinbase_commits_to(self.chain, block, marker).map_err(io::Error::other)? {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        Ok(())
    }

    fn read_published_replies_on_branch(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        block: Hash64,
    ) -> io::Result<PublishedPanelApproval> {
        self.replay_duty().verify_published(native, tip, block)
    }

    /// The reconstructed draw retained by the native certificate owner.
    pub fn replay_duty(&self) -> PanelReplayDuty {
        PanelReplayDuty {
            chain: self.chain,
            original: self.original,
            original_block: self.receipt,
            certificate: self.certificate,
            deadline: self.deadline,
            duty: self.duty,
            selected: self.selected.clone(),
        }
    }
}

impl LocalReplayDraw {
    /// Reconstruct expiration from the selected chain when every timely block
    /// has no possible private 64-byte receipt. An opaque commitment can be a
    /// signed reply set: withholding its opening must never establish absence.
    pub fn unverified_expiry_marker(&self, native: &dyn ConsensusApi, boundary: Hash64, scan_limit: usize) -> io::Result<[u8; 64]> {
        let (daa, tip) = self.branch(native)?;
        if daa < self.deadline {
            return Err(Tb1HistoryError::WindowNotOpen { daa, deadline: self.deadline }.into());
        }
        let parent = |block| native.get_ghostdag_data(block).map(|v| v.selected_parent).map_err(io::Error::other);
        let score = |block| native.get_header(block).map(|h| h.daa_score).map_err(io::Error::other);
        let mut cursor = parent(boundary)?;
        if !native.is_chain_ancestor_of(boundary, tip).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(self.certificate, cursor).map_err(io::Error::other)?
            || score(boundary)? < self.deadline
            || score(cursor)? >= self.deadline
        {
            return Err(invalid("wrong local PANEL deadline boundary"));
        }
        let mut budget = HistoryScanBudget::new("panel_deadline", tip, scan_limit);
        while cursor != self.certificate {
            budget.visit(cursor)?;
            if native.palw_coinbase_commitment(cursor).map_err(io::Error::other)?.is_some() {
                return Err(Tb1HistoryError::UnresolvedCommitment { block: cursor }.into());
            }
            cursor = parent(cursor)?;
        }
        if self.branch(native)?.1 != tip {
            return Err(Tb1HistoryError::ViewChanged { parent: tip }.into());
        }
        Ok(Sha3_512::new()
            .chain_update(b"MISAKA/private/TB1/PANEL/unverified-expiry/v1")
            .chain_update(self.duty)
            .chain_update(self.deadline.to_be_bytes())
            .chain_update(boundary.as_bytes())
            .finalize()
            .into())
    }

    /// Accept the negative terminal only on the same branch as the independently
    /// reconstructed boundary and the later block containing its marker.
    pub fn read_unverified_expiry(
        &self,
        native: &dyn ConsensusApi,
        boundary: Hash64,
        terminal: Hash64,
        scan_limit: usize,
    ) -> io::Result<()> {
        let tip = native.get_sink();
        let marker = self.unverified_expiry_marker(native, boundary, scan_limit)?;
        let parent = native.get_ghostdag_data(terminal).map_err(io::Error::other)?.selected_parent;
        if !native.is_chain_ancestor_of(boundary, parent).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(terminal, tip).map_err(io::Error::other)?
            || !native.palw_coinbase_commits_to(self.chain, terminal, &marker).map_err(io::Error::other)?
        {
            return Err(invalid("unverified expiry outside committed PANEL history"));
        }
        if self.branch(native)?.1 != tip {
            return Err(Tb1HistoryError::ViewChanged { parent: tip }.into());
        }
        Ok(())
    }
}
