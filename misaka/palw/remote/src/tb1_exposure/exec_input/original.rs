//! Private model-free Original readback and the independent replay check.
//! The isolated envelope creates no entitlement or assessment result.
use super::*;
use super::{panel_cut::PublishedPanelApproval, terminal_case::BranchTerminalCourt};
use kaspa_consensus_core::{
    palw_artifact::PalwArtifactOpeningV1,
    palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot},
    palw_qf1::{ReadoutMetadata, TreeKind, TreeRoot, WorkInput, readout_chunks::record_count, ticket},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES,
    palw_tir_class_v1::PalwTirClassV1,
};
use misaka_palw_tir_exec::node::qf1::{LocalTrace, RetainedOriginal, RetainedTrace};

pub use super::material_request::LOCAL_ORIGINAL_DOMAIN;

fn invalid_work(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub use super::material_request::LocalOriginalBody;
pub(super) use super::material_request::{decode_published_qf1_original, read_accepted_block};

pub(super) fn read_published_qf1_original(
    native: &dyn ConsensusApi,
    block: Hash64,
) -> io::Result<(LocalOriginalBody, MLDSA87Signature)> {
    let source = read_accepted_block(native, block)?;
    decode_published_qf1_original(&source)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Qf1AwardPreparationError {
    #[error("QF1 claim {claim} on {parent} did not meet its signed EXEC target")]
    TicketLost { claim: Hash64, parent: Hash64 },
    #[error("QF1 claim {claim} on {parent} has already settled this work")]
    WorkAlreadyConsumed { claim: Hash64, parent: Hash64 },
}

impl From<Qf1AwardPreparationError> for io::Error {
    fn from(error: Qf1AwardPreparationError) -> Self {
        Self::new(io::ErrorKind::InvalidData, error)
    }
}

/// The envelope, target evaluation and numerical work identity on a
/// candidate branch. Reward eligibility depends on the original Claim's
/// replay, Court and settlement contract.
pub struct BranchQf1Execution {
    pub(super) close: Hash64,
    pub(super) registration: [u8; 64],
    pub(super) slot: u64,
    pub(super) quote: Option<Moe2PreDrawQuote>,
    parent: Hash64,
    original: Hash64,
    original_block: Hash64,
    work: Hash64,
    trace_root: TreeRoot,
    attempt: [u8; 32],
    ticket: [u8; 32],
    ticket_meets_target: bool,
}

/// A target-meeting execution and its complete replay approval on the same
/// selected parent. Check mining eligibility and any additional certification
/// required by the original contract separately.
pub struct PanelApprovedQf1Execution {
    execution: BranchQf1Execution,
    approval: PublishedPanelApproval,
}

impl PanelApprovedQf1Execution {
    pub fn execution(&self) -> &BranchQf1Execution {
        &self.execution
    }

    pub fn approval(&self) -> PublishedPanelApproval {
        self.approval
    }

    /// Match the terminal Court read, signed quote and replay indexes against
    /// the selected parent's reservation. Pricing and any applicable independent
    /// certification have their own reads.
    pub fn bind_moe2_funding(
        &self,
        native: &dyn ConsensusApi,
        reference: &Moe2AwardReference,
        parent: &PalwChainStateV2,
        terminal_court: &BranchTerminalCourt,
        daa: u64,
    ) -> io::Result<Moe2ExecSlot> {
        let execution = &self.execution;
        let point = parent.last_point().ok_or_else(|| invalid("MOE2 award has no selected parent state"))?;
        if point.block != execution.parent || point.daa_score > daa {
            return Err(invalid("MOE2 award funding belongs to a different selected parent"));
        }
        if (terminal_court.parent(), terminal_court.original()) != (execution.parent, execution.original) {
            return Err(invalid("terminal Court belongs to a different selected parent or Original"));
        }
        if terminal_court.blocks_success() {
            return Err(invalid("terminal Court does not permit this MOE2 award"));
        }
        let quote = execution.quote.ok_or_else(|| invalid("approved EXEC input carries no signed MOE2 quote"))?;
        let close = native.get_header(execution.close).map_err(io::Error::other)?;
        if close.hash != execution.close {
            return Err(invalid("MOE2 EXEC close hash differs from the approved execution"));
        }
        let slot = Moe2ExecSlot {
            registration: execution.registration,
            slot: execution.slot,
            close: execution.close,
            close_daa: close.daa_score,
            quote,
        };
        reference
            .check_execution_slot(execution.original, execution.attempt, &slot)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        reference.check_parent_reservation(parent, daa).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        reference.check_parent_unspent(parent).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if parent.private_moe2_work_claim(&execution.work).is_some() {
            return Err(Qf1AwardPreparationError::WorkAlreadyConsumed { claim: execution.original, parent: execution.parent }.into());
        }
        Ok(slot)
    }
}

impl BranchQf1Execution {
    /// Open local material against the owner's Original authenticated on this branch.
    pub fn retained_trace(&self, generation: &std::path::Path) -> io::Result<RetainedTrace> {
        RetainedTrace::open(generation, self.trace_root)
    }

    pub fn retained_original(&self, generation: &std::path::Path) -> io::Result<RetainedOriginal> {
        RetainedOriginal::open(generation, self.trace_root, self.ticket)
    }

    pub fn parent(&self) -> Hash64 {
        self.parent
    }

    pub fn original(&self) -> Hash64 {
        self.original
    }

    pub fn original_block(&self) -> Hash64 {
        self.original_block
    }

    pub fn attempt(&self) -> &[u8; 32] {
        &self.attempt
    }

    pub fn work(&self) -> Hash64 {
        self.work
    }

    pub fn ticket(&self) -> &[u8; 32] {
        &self.ticket
    }

    pub fn ticket_meets_target(&self) -> bool {
        self.ticket_meets_target
    }
}

impl BranchExecInput<'_> {
    /// Read the Original named by this branch's verified Panel approval.
    pub fn read_panel_approved_qf1_execution(
        &self,
        native: &dyn ConsensusApi,
        approval: PublishedPanelApproval,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<PanelApprovedQf1Execution> {
        self.read_approved_qf1(native, approval, |input| input.local_work_key(instance).map_err(invalid_work))
    }

    /// Recover an approved Original using the signed class and Readout
    /// preimages and a single ordinary artifact opening. No weight file or
    /// model execution is needed for this work-identity read.
    pub fn read_panel_approved_qf1_execution_with_metadata(
        &self,
        native: &dyn ConsensusApi,
        approval: PublishedPanelApproval,
        class: &PalwTirClassV1,
        readout: &ReadoutMetadata,
        opening: &PalwArtifactOpeningV1,
    ) -> io::Result<PanelApprovedQf1Execution> {
        self.read_approved_qf1(native, approval, |input| {
            let terms = input.terms;
            let frame = terms.qf1.ok_or_else(|| invalid("signed EXEC input has no QF1 frame"))?.admitted()?;
            let model = readout
                .open_work_model(class, terms.model_root, terms.class_id, terms.tokenizer, frame.instance_descriptor, opening)
                .map_err(invalid_work)?;
            let work_input = WorkInput::new(&input.tokens, terms.decode_tokens).map_err(invalid_work)?;
            Ok(model.work_key(work_input))
        })
    }

    /// Bind the publication payload to a target-meeting, Panel-approved Original
    /// on this parent, using the job from its signed EXEC registration.
    pub fn read_panel_approved_qf1_publication(
        &self,
        native: &dyn ConsensusApi,
        approval: PublishedPanelApproval,
        class: &PalwTirClassV1,
        readout: &ReadoutMetadata,
        opening: &PalwArtifactOpeningV1,
    ) -> io::Result<(PanelApprovedQf1Execution, Vec<u8>)> {
        let approved = self.read_panel_approved_qf1_execution_with_metadata(native, approval, class, readout, opening)?;
        let payload = kaspa_consensus_core::palw_tb1::qf1_work_carrier::disclosure_payload(
            &class.layout,
            readout,
            self.derived().terms().job_tokens,
            opening,
        )
        .map_err(invalid)?;
        Ok((approved, payload))
    }

    /// Prepare the three lifecycle payloads for a Final candidate. The marker
    /// is produced again by the block template from its actual selected state.
    pub fn fow1_final_payloads(
        &self,
        native: &dyn ConsensusApi,
        approval: PublishedPanelApproval,
        class: &PalwTirClassV1,
        readout: &ReadoutMetadata,
        opening: &PalwArtifactOpeningV1,
        parent: &PalwChainStateV2,
        candidate_daa: u64,
        config: &kaspa_consensus_core::config::params::Params,
    ) -> io::Result<[Vec<u8>; 3]> {
        use crate::tb1_exposure::stable_import_epoch;
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
            palw_state_v2::Qf1TerminalUpdate,
            palw_tb1::qf1_work_carrier::{FINAL_TAG, TAG, resolve_final_work},
        };
        let moved = || io::Error::new(io::ErrorKind::WouldBlock, "FOW1 Final parent changed");
        let epoch = stable_import_epoch(native)?;
        if native.get_sink() != self.parent || parent.last_point().is_none_or(|p| p.block != self.parent) {
            return Err(moved());
        }
        let (approved, disclosure) = self.read_panel_approved_qf1_publication(native, approval, class, readout, opening)?;
        let execution = approved.execution();
        let original = read_accepted_block(native, execution.original_block)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        source.reference.check_parent_reservation(parent, candidate_daa).map_err(invalid)?;
        let close = read_accepted_block(native, execution.close)?;
        let work = resolve_final_work(&self.input.chain, parent, source, &close, &original, &disclosure[TAG.len()..])
            .map_err(|why| io::Error::other(format!("FOW1 Final work unavailable: {why:?}")))?;
        if work.key() != execution.work
            || Qf1TerminalUpdate::fow1_final_marker(parent, self.parent, candidate_daa, &work, config.palw_current_protocol_cut())
                .is_none()
        {
            return Err(invalid("FOW1 Final is unavailable for this candidate"));
        }
        if stable_import_epoch(native)? != epoch || native.get_sink() != self.parent {
            return Err(moved());
        }
        Ok([FINAL_TAG.to_vec(), source.reference.encode().to_vec(), disclosure])
    }

    fn read_approved_qf1(
        &self,
        native: &dyn ConsensusApi,
        approval: PublishedPanelApproval,
        work: impl FnOnce(&DerivedExecInput<'_>) -> io::Result<Hash64>,
    ) -> io::Result<PanelApprovedQf1Execution> {
        if approval.selected_parent() != self.parent {
            return Err(invalid("PANEL approval belongs to a different selected parent"));
        }
        let execution = self.read_published_qf1_execution(native, approval.original_block(), approval.original(), work)?;
        if !execution.ticket_meets_target() {
            return Err(Qf1AwardPreparationError::TicketLost { claim: execution.original, parent: self.parent }.into());
        }
        Ok(PanelApprovedQf1Execution { execution, approval })
    }

    /// Recover the owner-signed Original from the source block on this branch.
    /// The award's expected claim must equal the Original derived from EXEC.
    pub fn read_qf1_execution_from_block(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        expected_original: Hash64,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<BranchQf1Execution> {
        self.read_published_qf1_execution(native, block, expected_original, |input| {
            input.local_work_key(instance).map_err(invalid_work)
        })
    }

    fn read_published_qf1_execution(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        expected_original: Hash64,
        work: impl FnOnce(&DerivedExecInput<'_>) -> io::Result<Hash64>,
    ) -> io::Result<BranchQf1Execution> {
        let (body, signature) = read_published_qf1_original(native, block)?;
        if body.signing_id(&self.input) != expected_original {
            return Err(invalid("QF1 Original differs from the expected claim"));
        }
        self.read_qf1_execution_with_work(native, block, &body, &signature, work)
    }

    /// Bind a recorded Original and its numerical work. This reads the
    /// envelope and the candidate branch's commitment without model replay.
    pub fn read_qf1_execution(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        body: &LocalOriginalBody,
        sig: &MLDSA87Signature,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<BranchQf1Execution> {
        self.read_qf1_execution_with_work(native, block, body, sig, |input| input.local_work_key(instance).map_err(invalid_work))
    }

    fn read_qf1_execution_with_work(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        body: &LocalOriginalBody,
        sig: &MLDSA87Signature,
        work: impl FnOnce(&DerivedExecInput<'_>) -> io::Result<Hash64>,
    ) -> io::Result<BranchQf1Execution> {
        let input = &self.input;
        let original = input.read_qf1_original_on_branch(native, self.parent, block, body, sig)?;
        let work = work(input)?;
        Ok(BranchQf1Execution {
            close: input.close,
            registration: input.registration_key,
            slot: input.slot,
            // Preserve historical local quotes as evidence only.
            quote: match input.terms.qf1 {
                Some(crate::tb1_exposure::qf1::Qf1Use::PrivatePaid { .. }) => input.terms.moe2_quote,
                _ => None,
            },
            parent: self.parent,
            original,
            original_block: block,
            work,
            trace_root: TreeRoot::from_claimed_digest(*input.attempt(), TreeKind::Trace, body.counts[3], body.roots[3].as_bytes())
                .map_err(invalid)?,
            attempt: *input.attempt(),
            ticket: body.ticket,
            ticket_meets_target: input.terms.threshold()?.admits_ticket_be(&body.ticket),
        })
    }
}

impl LocalOriginalBody {
    pub(crate) fn from_trace(trace: &LocalTrace) -> Self {
        Self { counts: trace.roots.map(|r| r.count()), roots: trace.roots.map(|r| Hash64::from_bytes(r.digest)), ticket: trace.ticket }
    }

    /// Canonical signature message for the received fields and this EXEC instance.
    pub fn signing_id(&self, input: &DerivedExecInput<'_>) -> Hash64 {
        let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
        borsh::BorshSerialize::serialize(self, &mut body.as_mut_slice()).expect("fixed-size QF1 Original body");
        kaspa_consensus_core::palw_tb1::qf1_original_carrier::signing_id(
            &input.chain,
            &input.registration_key,
            input.slot,
            &input.attempt,
            &body,
        )
    }
}

/// The body produced by numerical execution and the optional disclosure are
/// immutable together. Signature randomness and disclosure coordinates do not enter the ID.
pub struct LocalOriginal<'i, 't> {
    pub(super) input: &'i DerivedExecInput<'t>,
    pub(super) trace: LocalTrace,
}

impl LocalOriginal<'_, '_> {
    pub fn trace(&self) -> &LocalTrace {
        &self.trace
    }
    pub(super) fn retained_material(&self) -> io::Result<Option<RetainedOriginal>> {
        self.trace
            .retained_generation
            .as_deref()
            .map(|path| RetainedOriginal::open(path, self.trace.roots[3], self.trace.ticket))
            .transpose()
    }
    pub fn body(&self) -> LocalOriginalBody {
        LocalOriginalBody::from_trace(&self.trace)
    }
    /// Numerical comparison with the target signed before EXEC release.
    /// Local inference carries no entitlement, including on a matching ticket.
    pub fn ticket_meets_target(&self) -> io::Result<bool> {
        Ok(self.input.terms.threshold()?.admits_ticket_be(&self.trace.ticket))
    }
    pub fn id(&self) -> Hash64 {
        self.body().signing_id(self.input)
    }

    /// Verify the received owner's body by complete numerical replay.
    pub fn verify(&self, native: &dyn ConsensusApi, body: &LocalOriginalBody, sig: &MLDSA87Signature) -> io::Result<()> {
        if body != &self.body() {
            return Err(invalid("different replayed local QF1 Original"));
        }
        self.input.verify_qf1_body(native, body, sig)?;
        Ok(())
    }
}

impl DerivedExecInput<'_> {
    /// Bounded envelope checks only. X comes from the selected EXEC history.
    /// The signature commits Y/Z/TRACE; their numerical origin is checked by replay.
    pub fn verify_qf1_body(&self, native: &dyn ConsensusApi, body: &LocalOriginalBody, sig: &MLDSA87Signature) -> io::Result<Hash64> {
        self.check_live(native)?;
        let id = self.verify_original_body(body, sig)?;
        self.check_live(native)?;
        Ok(id)
    }

    pub(super) fn verify_original_body(&self, body: &LocalOriginalBody, sig: &MLDSA87Signature) -> io::Result<Hash64> {
        self.checked_qf1_roots(body)?;
        self.verify_original_signature(body, sig)
    }

    pub(super) fn checked_qf1_roots(&self, body: &LocalOriginalBody) -> io::Result<[TreeRoot; 4]> {
        self.terms.qf1.ok_or_else(|| invalid("registration has no QF1 frame"))?.admitted()?;
        let [x, t, z, records] = body.counts;
        if x != self.tokens.len() as u64
            || !(1..=u64::from(self.terms.decode_tokens)).contains(&t)
            || z != 1
            || records > self.terms.max_leaves
            || records < t + u64::from(record_count(t as u32).map_err(invalid)?) + 3
        {
            return Err(invalid("local QF1 Original counts outside registration"));
        }
        let claimed = |kind, idx: usize| {
            TreeRoot::from_claimed_digest(self.attempt, kind, body.counts[idx], body.roots[idx].as_bytes()).map_err(invalid)
        };
        let rx = misaka_palw_tir_exec::node::qf1::input_root(self.attempt, &self.tokens).map_err(invalid)?;
        if rx.digest != body.roots[0].as_bytes() {
            return Err(invalid("local Original differs from derived EXEC input"));
        }
        let roots = [rx, claimed(TreeKind::Answer, 1)?, claimed(TreeKind::Readout, 2)?, claimed(TreeKind::Trace, 3)?];
        if ticket(roots.each_ref()).map_err(invalid)? != body.ticket {
            return Err(invalid("local Original ticket mismatch"));
        }
        Ok(roots)
    }

    pub(super) fn verify_original_signature(&self, body: &LocalOriginalBody, sig: &MLDSA87Signature) -> io::Result<Hash64> {
        let original = body.signing_id(self);
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(self.owner, original.as_byte_slice(), LOCAL_ORIGINAL_DOMAIN, sig)
            .map_err(|_| invalid("invalid local Original owner signature"))?;
        Ok(original)
    }

    /// Read the private receipt from the actual selected block after EXEC
    /// publication. An off-chain signed packet alone cannot open the PANEL cut.
    pub fn read_qf1_original(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        body: &LocalOriginalBody,
        sig: &MLDSA87Signature,
    ) -> io::Result<Hash64> {
        self.check_live(native)?;
        let id = self.read_recorded_qf1_original(native, block, body, sig)?;
        self.check_live(native)?;
        Ok(id)
    }

    pub(super) fn read_recorded_qf1_original(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        body: &LocalOriginalBody,
        sig: &MLDSA87Signature,
    ) -> io::Result<Hash64> {
        let (_, tip) = self.check_selected(native)?;
        let original = self.read_qf1_original_on_branch(native, tip, block, body, sig)?;
        if self.check_selected(native)?.1 != tip {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "local Original view moved"));
        }
        Ok(original)
    }

    pub(super) fn read_qf1_original_on_branch(
        &self,
        native: &dyn ConsensusApi,
        selected_parent: Hash64,
        block: Hash64,
        body: &LocalOriginalBody,
        sig: &MLDSA87Signature,
    ) -> io::Result<Hash64> {
        let original = self.verify_original_body(body, sig)?;
        self.verify_original_block(native, selected_parent, block, original)?;
        Ok(original)
    }

    pub(super) fn verify_original_block(
        &self,
        native: &dyn ConsensusApi,
        selected_parent: Hash64,
        block: Hash64,
        original: Hash64,
    ) -> io::Result<()> {
        let header = native.get_header(block).map_err(io::Error::other)?;
        let parent = native.get_ghostdag_data(block).map_err(io::Error::other)?.selected_parent;
        if !(self.terms.open_daa..self.terms.deadline_exclusive_daa).contains(&header.daa_score)
            || !native.is_chain_ancestor_of(self.certificate, parent).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(block, selected_parent).map_err(io::Error::other)?
            || !native.palw_coinbase_commits_to(self.chain, block, &original.as_bytes()).map_err(io::Error::other)?
        {
            return Err(invalid("local Original outside committed EXEC history"));
        }
        Ok(())
    }
}

/// Local monitoring result. Only a checked relation carries Court payloads.
#[derive(Debug)]
pub enum PublicOriginalAudit {
    AlreadyRefuted,
    Matches,
    TirLane { filing: [Vec<u8>; 2] },
    ExecInput { filing: [Vec<u8>; 2] },
    TraceGeometry { filing: [Vec<u8>; 2] },
    End { filing: [Vec<u8>; 2] },
    RequestEndMaterial { request: [Vec<u8>; 2], follow_up: PublicEndFollowUp },
    MismatchNeedsOpenings,
}

/// The accepted publication whose replay disagreed and whose geometry was consistent.
#[derive(Clone, Copy, Debug)]
pub struct PublicEndFollowUp {
    pub(super) original: Hash64,
    pub(super) block: Hash64,
}

impl PublicEndFollowUp {
    /// Recheck the original receipt and its EXEC reference at the current tip
    /// before consuming newly published responses. Model replay is unnecessary
    /// while the exact same publication remains on the selected history.
    pub fn resume(
        self,
        inputs: &ExecInputBatch<'_>,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        max_close_bytes: usize,
        max_reply_blocks: usize,
    ) -> io::Result<PublicOriginalAudit> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let (block, branch) = inputs.live_original_branch(native, state, self.original, max_close_bytes)?;
        if block != self.block {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let audit = if state.qf1_court_outcome(self.original) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted) {
            PublicOriginalAudit::AlreadyRefuted
        } else {
            branch.audit_public_end(native, state, self, max_reply_blocks)?
        };
        if native.get_sink() != branch.parent() || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(audit)
    }
}

impl<'a> ExecInputBatch<'a> {
    /// Audit a live Original discovered on the selected ledger. The signed
    /// publication identifies the EXEC slot. The caller needs no PANEL key.
    pub fn replay_live_original(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        max_close_bytes: usize,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<(LocalOriginalBody, LocalOriginalBody)> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let (block, branch) = self.live_original_branch(native, state, original, max_close_bytes)?;
        let result = branch.replay_accepted_original(native, block, original, instance)?;
        super::check_audit_view(native, state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block, epoch)?;
        Ok(result)
    }

    /// Independently replay a discovered claim and localize a signed geometry
    /// violation or inspect published terminal openings. Unlocalized mismatches stay unresolved.
    pub fn audit_live_original(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        max_close_bytes: usize,
        model: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<PublicOriginalAudit> {
        self.audit_live_original_with_budget(native, state, original, max_close_bytes, model, 64)
    }

    /// Limit the number of selected block bodies read to recover shared openings.
    pub fn audit_live_original_with_budget(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        max_close_bytes: usize,
        model: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        max_reply_blocks: usize,
    ) -> io::Result<PublicOriginalAudit> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let (block, branch) = self.live_original_branch(native, state, original, max_close_bytes)?;
        if state.qf1_court_outcome(original) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted) {
            return Ok(PublicOriginalAudit::AlreadyRefuted);
        }
        let mut generation = self.audit_material_directory.as_ref().map(|dir| dir.join(original.to_string()));
        if let Some(path) = &generation
            && !path.join("manifest").try_exists()?
        {
            generation = None;
        }
        let scratch = generation.as_ref().map(|_| model.temporary_audit_job()).transpose()?;
        let replay_model = scratch.as_ref().map_or(model, |(job, _)| job);
        let (claimed, trace) = branch.replay_accepted_trace(native, block, original, replay_model, scratch.is_some())?;
        let actual = LocalOriginalBody::from_trace(&trace);
        let result = if claimed == actual {
            PublicOriginalAudit::Matches
        } else if (claimed.counts[0], claimed.roots[0]) != (actual.counts[0], actual.roots[0])
            && let Some(filing) = branch.public_input_root_case(native, state, original)?
        {
            PublicOriginalAudit::ExecInput { filing }
        } else if claimed.counts == actual.counts
            && claimed.roots[3] == actual.roots[3]
            && let Some(filing) = branch.check_public_terminal_relation(
                native,
                state,
                original,
                kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation::End,
                &super::end_case::encode_end(&trace.end_openings)?,
            )?
        {
            PublicOriginalAudit::End { filing }
        } else if let Some(filing) = branch.public_trace_geometry_case(native, state, original, model)? {
            PublicOriginalAudit::TraceGeometry { filing }
        } else if let (Some(generation), Some(local)) = (generation.as_deref(), trace.retained_generation.as_deref())
            && let Some(filing) =
                branch.public_retained_tir_case(native, state, original, model, &claimed, generation, &trace, local)?
        {
            PublicOriginalAudit::TirLane { filing }
        } else {
            branch.audit_public_end(native, state, PublicEndFollowUp { original, block }, max_reply_blocks)?
        };
        if native.get_sink() != branch.parent() || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(result)
    }

    /// Resolve the live receipt and its published EXEC reference at one selected tip.
    pub fn live_original_branch(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        max_close_bytes: usize,
    ) -> io::Result<(Hash64, BranchExecInput<'a>)> {
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        if native.get_sink() != point.block {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (block, _) = state.qf1_original_receipt(original).ok_or(io::ErrorKind::NotFound)?;
        state.qf1_filing_end(original).ok_or(io::ErrorKind::InvalidData)?;
        if !state.qf1_filing_open_at(original, point.daa_score) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let source = read_accepted_block(native, block)?;
        let reference = Moe2AwardReference::from_transactions(source.transactions.iter()).map_err(|why| invalid(why.reason()))?;
        if reference.claim != original {
            return Err(invalid("public replay reference differs from the selected Original"));
        }
        let branch = self.derive_native_at_parent(native, state, reference.close, reference.slot, max_close_bytes)?;
        if native.get_sink() != point.block || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((block, branch))
    }
}

impl BranchExecInput<'_> {
    /// Independently determine Stop before rebuilding the trace. The producer's
    /// signed length is part of the comparison, including when it is wrong.
    pub fn replay_accepted_original(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        original: Hash64,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<(LocalOriginalBody, LocalOriginalBody)> {
        let (body, trace) = self.replay_accepted_trace(native, block, original, instance, false)?;
        Ok((body, LocalOriginalBody::from_trace(&trace)))
    }

    fn public_retained_tir_case(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        model: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        claimed: &LocalOriginalBody,
        generation: &std::path::Path,
        trace: &LocalTrace,
        local: &std::path::Path,
    ) -> io::Result<Option<[Vec<u8>; 2]>> {
        let root = TreeRoot::from_claimed_digest(self.input.attempt, TreeKind::Trace, claimed.counts[3], claimed.roots[3].as_bytes())
            .map_err(invalid)?;
        let material = RetainedOriginal::open(generation, root, claimed.ticket)?;
        let replay = RetainedOriginal::open(local, trace.roots[3], trace.ticket)?;
        let Some(wire) = model.retained_tir_refutation(&material, &replay).map_err(io::Error::other)? else { return Ok(None) };
        self.check_public_terminal_relation(
            native,
            state,
            original,
            kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation::TirLane,
            &wire,
        )
    }

    fn replay_accepted_trace(
        &self,
        native: &dyn ConsensusApi,
        block: Hash64,
        original: Hash64,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        retain: bool,
    ) -> io::Result<(LocalOriginalBody, LocalTrace)> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let check_view = || {
            if native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "QF1 replay parent changed"));
            }
            Ok(())
        };
        check_view()?;
        let (body, owner) = read_published_qf1_original(native, block)?;
        if self.input.read_qf1_original_on_branch(native, self.parent, block, &body, &owner)? != original {
            return Err(invalid("different native replay Original"));
        }
        let input = &self.input;
        input.check_qf1_instance_binding(instance).map_err(io::Error::other)?;
        let declared = u32::try_from(body.counts[1]).map_err(|_| invalid("answer length overflow"))?;
        let job = Hash64::from_bytes(input.registration_key);
        let trace = if retain {
            instance.produce_trace(
                &input.tokens,
                input.terms.decode_tokens,
                input.terms.max_leaves,
                job,
                input.attempt,
                input.context_digest,
                None,
            )
        } else {
            instance.replay_attestation_trace(
                &input.tokens,
                input.terms.decode_tokens,
                input.terms.max_leaves,
                job,
                input.attempt,
                input.context_digest,
                declared,
            )
        }
        .map_err(io::Error::other)?;
        check_view()?;
        Ok((body, trace))
    }
}
