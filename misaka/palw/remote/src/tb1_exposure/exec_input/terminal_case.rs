//! Common case and verdict inclusion checks for the private terminal relations.
use super::{
    original::{decode_published_qf1_original, read_published_qf1_original},
    stop_case::StopWitness,
    *,
};
use kaspa_consensus_core::{
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    palw_qf1::{input_court::ExecInputBinding, readout_court::ReadoutRegistration, terminal::Qf1TerminalContext},
    palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
};

pub use kaspa_consensus_core::palw_qf1::terminal::TerminalOutcome;
mod observation;
pub(super) use observation::{body as read_accepted_block, history};

pub struct LocalTerminalCase<'i, 't> {
    pub(super) input: &'i DerivedExecInput<'t>,
    pub(super) receipt: Hash64,
    pub(super) marker: [u8; 64],
    pub(super) verdict_domain: &'static [u8],
    pub(super) outcome: TerminalOutcome,
}

impl LocalTerminalCase<'_, '_> {
    pub fn marker(&self) -> [u8; 64] {
        self.marker
    }
    fn included(&self, native: &dyn ConsensusApi, tip: Hash64, previous: Hash64, block: Hash64, marker: [u8; 64]) -> io::Result<()> {
        let daa = observation::header(native, block)?.daa_score;
        if !(self.input.terms.open_daa..self.input.terms.deadline_exclusive_daa).contains(&daa) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "local terminal evidence outside original window"));
        }
        let parent = native.get_ghostdag_data(block).map_err(history)?.selected_parent;
        if !native.is_chain_ancestor_of(previous, parent).map_err(history)?
            || !native.is_chain_ancestor_of(block, tip).map_err(history)?
            || !native.palw_coinbase_commits_to(self.input.chain, block, &marker).map_err(history)?
        {
            return Err(invalid("local terminal case outside committed history"));
        }
        Ok(())
    }
    pub fn verdict_marker(&self, native: &dyn ConsensusApi, case: Hash64) -> io::Result<[u8; 64]> {
        let tip = native.get_sink();
        self.input.check_live(native)?;
        self.included(native, tip, self.receipt, case, self.marker)?;
        self.input.check_live(native)?;
        if native.get_sink() != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(self.recorded_verdict_marker(case))
    }

    fn recorded_verdict_marker(&self, case: Hash64) -> [u8; 64] {
        let verdict = match self.outcome {
            TerminalOutcome::ChallengeNotEstablished => 0,
            TerminalOutcome::ComputationRefuted => 1,
        };
        Sha3_512::new()
            .chain_update(self.verdict_domain)
            .chain_update(case.as_bytes())
            .chain_update(self.marker)
            .chain_update([verdict])
            .finalize()
            .into()
    }
    pub fn read_verdict(&self, native: &dyn ConsensusApi, case: Hash64, verdict: Hash64) -> io::Result<TerminalOutcome> {
        let (_, tip) = self.input.check_selected(native)?;
        let outcome = self.read_verdict_on_branch(native, tip, case, verdict)?;
        if self.input.check_selected(native)?.1 != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(outcome)
    }

    fn read_verdict_on_branch(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        case: Hash64,
        verdict: Hash64,
    ) -> io::Result<TerminalOutcome> {
        self.included(native, tip, self.receipt, case, self.marker)?;
        self.included(native, tip, case, verdict, self.recorded_verdict_marker(case))?;
        Ok(self.outcome)
    }
}

impl BranchExecInput<'_> {
    /// Prepare the evidence and original funding reference for ordinary paid
    /// transactions. Anyone with the opening can file it on the selected branch.
    pub fn public_terminal_refutation(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        relation: Qf1TerminalRelation,
        disclosure: &[u8],
    ) -> io::Result<[Vec<u8>; 2]> {
        self.check_public_terminal_relation(native, state, original, relation, disclosure)?
            .ok_or_else(|| invalid("opening establishes no public refutation"))
    }

    pub(super) fn check_public_terminal_relation(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        relation: Qf1TerminalRelation,
        disclosure: &[u8],
    ) -> io::Result<Option<[Vec<u8>; 2]>> {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if !self.native_certificate || point.block != self.parent || native.get_sink() != self.parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (block, deadline) = state.qf1_original_receipt(original).ok_or_else(|| invalid("missing QF1 Original receipt"))?;
        if point.daa_score >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let carrier = Qf1TerminalCarrier { relation, original_block: block, disclosure };
        let payload = carrier.encode().map_err(|_| invalid("invalid QF1 disclosure length"))?;
        let source = read_accepted_block(native, block)?;
        let reference = Moe2AwardReference::from_transactions(source.transactions.iter()).map_err(|why| invalid(why.reason()))?;
        let (body, signature) = decode_published_qf1_original(&source)?;
        if reference.claim != original || reference.attempt != self.input.attempt || reference.close != self.input.close
            || reference.slot != self.input.slot || self.input.verify_original_signature(&body, &signature)? != original
        {
            return Err(invalid("QF1 evidence differs from the signed Original or funding reference"));
        }
        self.input.verify_original_block(native, self.parent, block, original)?;
        let outcome = self.judge_terminal_carrier(native, original, &body, carrier)?.outcome;
        if native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((outcome == TerminalOutcome::ComputationRefuted).then(|| [payload, reference.encode().to_vec()]))
    }

    /// Mode zero reconstructs the Input root entirely from the certified job.
    pub(super) fn public_input_root_case(
        &self, native: &dyn ConsensusApi, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
    ) -> io::Result<Option<[Vec<u8>; 2]>> {
        let job = self.input.terms.job_tokens;
        let size = job.len().checked_mul(4).and_then(|n| n.checked_add(1))
            .filter(|&n| n <= Qf1TerminalRelation::ExecInput.max_disclosure_bytes())
            .ok_or_else(|| invalid("certified job exceeds QF1 input evidence limit"))?;
        let mut disclosure = Vec::with_capacity(size);
        disclosure.push(0);
        for token in job {
            disclosure.extend_from_slice(&token.to_le_bytes());
        }
        self.check_public_terminal_relation(native, state, original, Qf1TerminalRelation::ExecInput, &disclosure)
    }

    /// Check the signed trace length using the registered program. This local
    /// relation needs neither a producer opening nor a supplied fault position.
    pub fn public_trace_geometry_case(
        &self, native: &dyn ConsensusApi, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64, model: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> io::Result<Option<[Vec<u8>; 2]>> {
        self.input.check_qf1_instance_binding(model).map_err(io::Error::other)?;
        let disclosure = model.program_disclosure().map_err(io::Error::other)?;
        self.check_public_terminal_relation(native, state, original, Qf1TerminalRelation::TraceGeometry, &disclosure)
    }

    /// Reconstruct a refuting verdict from the accepted evidence. The caller
    /// can pay for its inclusion without access to the block producer.
    pub fn public_terminal_verdict_request(
        &self, native: &dyn ConsensusApi, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64, case_block: Hash64,
    ) -> io::Result<Vec<u8>> {
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if !self.native_certificate || point.block != self.parent || native.get_sink() != self.parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let case = read_accepted_block(native, case_block)?;
        let carrier = Qf1TerminalCarrier::from_block(&case).map_err(|_| invalid("missing accepted QF1 case"))?;
        let (block, _) = state.qf1_original_receipt(original).ok_or_else(|| invalid("missing accepted QF1 Original"))?;
        let (body, signature) = read_published_qf1_original(native, block)?;
        if carrier.original_block != block || self.input.verify_original_signature(&body, &signature)? != original {
            return Err(invalid("case belongs to another signed Original"));
        }
        self.input.verify_original_block(native, self.parent, block, original)?;
        let checked = self.judge_terminal_carrier(native, original, &body, carrier)?;
        let marker = checked.verdict_marker(native, case_block)?;
        if checked.outcome != TerminalOutcome::ComputationRefuted || !state.qf1_terminal_verdict_pending(&marker, point.daa_score) {
            return Err(invalid("no pending public refutation at this parent"));
        }
        if native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::encode_verdict_request(marker))
    }

    /// Prepare the selected seat's notice from an authenticated contradictory opening.
    /// The case marker identifies the evidence that the Court can later adjudicate.
    pub fn signed_panel_mismatch(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        carrier: Qf1TerminalCarrier<'_>,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
        entropy: [u8; 32],
    ) -> io::Result<(Vec<u8>, [u8; 64])> {
        use kaspa_consensus_core::palw_tb1::{
            panel_mismatch::{PANEL_MISMATCH_DOMAIN, encode_panel_mismatch, panel_mismatch_message},
            panel_reply_carrier::actor_id,
        };
        let point = state.last_point().ok_or_else(|| invalid("missing native PANEL parent"))?;
        if point.block != self.parent || native.get_sink() != self.parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let actor = actor_id(&key.verification_key);
        let draw = state.qf1_panel_draw(original).ok_or_else(|| invalid("missing native PANEL draw"))?;
        if !self.native_certificate || draw.chain != self.input.chain || draw.original != original
            || draw.original_block != carrier.original_block || !draw.selected.contains(&actor)
            || state.qf1_original_receipt(original) != Some((carrier.original_block, draw.deadline))
            || !native.is_chain_ancestor_of(draw.certificate, self.parent).map_err(history)?
            || !matches!(carrier.relation, Qf1TerminalRelation::Stop | Qf1TerminalRelation::End | Qf1TerminalRelation::EarlyEos)
        {
            return Err(invalid("disclosure or signer differs from native PANEL duty"));
        }
        if point.daa_score >= draw.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let (body, signature) = read_published_qf1_original(native, carrier.original_block)?;
        if self.input.verify_original_signature(&body, &signature)? != original {
            return Err(invalid("different signed QF1 Original"));
        }
        self.input.verify_original_block(native, self.parent, carrier.original_block, original)?;
        let case = self.judge_terminal_carrier(native, original, &body, carrier)?;
        if case.outcome != TerminalOutcome::ComputationRefuted {
            return Err(invalid("opening establishes no PANEL mismatch"));
        }
        let observation = Hash64::from_bytes(case.marker());
        let marker = panel_mismatch_message(&draw, actor, carrier.relation, observation);
        let signature = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &marker, PANEL_MISMATCH_DOMAIN, entropy)
            .map_err(|_| invalid("PANEL mismatch signing failed"))?;
        if native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((encode_panel_mismatch(&key.verification_key, carrier.relation, observation, &signature), marker))
    }

    /// Reconstruct a named terminal decision from the selected parent's own
    /// blocks. A failed challenge establishes only this individual relation.
    pub fn read_published_terminal_verdict(
        &self,
        native: &dyn ConsensusApi,
        expected_original: Hash64,
        case: Hash64,
        verdict: Hash64,
    ) -> io::Result<TerminalOutcome> {
        observation::published(native, self.parent, || {
            let source = read_accepted_block(native, case)?;
            let carrier = Qf1TerminalCarrier::from_block(&source)
                .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("QF1 terminal case carrier: {why:?}")))?;
            let resolved = self.resolve_case(native, expected_original, carrier)?;
            let decision = read_accepted_block(native, verdict)?;
            let outcome = resolved.read_verdict_on_branch(native, self.parent, case, verdict)?;
            for (block, expected) in [(&source, resolved.marker()), (&decision, resolved.recorded_verdict_marker(case))] {
                if observation::marker(block)? != Some(expected) {
                    return Err(invalid("QF1 terminal marker differs from authenticated body"));
                }
            }
            Ok(outcome)
        })
    }

    pub(super) fn resolve_case(
        &self,
        native: &dyn ConsensusApi,
        expected_original: Hash64,
        carrier: Qf1TerminalCarrier<'_>,
    ) -> io::Result<LocalTerminalCase<'_, '_>> {
        let receipt = carrier.original_block;
        let source = read_accepted_block(native, receipt)?;
        if !(self.input.terms.open_daa..self.input.terms.deadline_exclusive_daa).contains(&source.header.daa_score) {
            return Err(invalid("QF1 terminal receipt outside the original window"));
        }
        if observation::marker(&source)? != Some(expected_original.as_bytes()) {
            return Err(invalid("QF1 terminal receipt marker differs from Original"));
        }
        let (body, signature) = decode_published_qf1_original(&source)?;
        let original = if carrier.relation == Qf1TerminalRelation::ExecInput {
            let original = self.input.verify_original_signature(&body, &signature)?;
            self.input.verify_original_block(native, self.parent, receipt, original)?;
            original
        } else {
            self.input.read_qf1_original_on_branch(native, self.parent, receipt, &body, &signature)?
        };
        if original != expected_original {
            return Err(invalid("QF1 terminal case belongs to a different Original"));
        }
        self.judge_terminal_carrier(native, original, &body, carrier)
    }
}

impl<'t> BranchExecInput<'t> {
    fn judge_terminal_carrier(
        &self,
        native: &dyn ConsensusApi,
        original: Hash64,
        body: &LocalOriginalBody,
        carrier: Qf1TerminalCarrier<'_>,
    ) -> io::Result<LocalTerminalCase<'_, 't>> {
        self.input.judge_disclosure(native, original, body, carrier, self.native_certificate)
    }
}

impl<'t> DerivedExecInput<'t> {
    // The private PANEL can check Stop and End without certifying the EXEC.
    // The other relations require the selected native certificate.
    pub(super) fn judge_disclosure(
        &self,
        native: &dyn ConsensusApi,
        original: Hash64,
        body: &LocalOriginalBody,
        carrier: Qf1TerminalCarrier<'_>,
        native_certificate: bool,
    ) -> io::Result<LocalTerminalCase<'_, 't>> {
        let input = self;
        let receipt = carrier.original_block;
        match carrier.relation {
            Qf1TerminalRelation::Stop => {
                let witness = StopWitness::decode(body, carrier.disclosure)?;
                input.judge_stop_case(receipt, original, body, &witness)
            }
            Qf1TerminalRelation::End => input.judge_end_case(receipt, original, body, carrier.disclosure),
            relation => {
                if !native_certificate {
                    return Err(invalid("QF1 case requires a certified EXEC Original"));
                }
                let (case_domain, verdict_domain) = relation.certified_case_domains().expect("certified relation domains");
                let terminal = Qf1TerminalContext {
                    attempt: input.attempt,
                    counts: body.counts,
                    roots: &body.roots,
                    decode_limit: input.terms.decode_tokens,
                };
                let terms = input.terms;
                let outcome = match relation {
                    Qf1TerminalRelation::EarlyEos => terminal.judge_early_eos(carrier.disclosure)?,
                    Qf1TerminalRelation::ExecInput => {
                        let frame = terms.qf1.ok_or_else(|| invalid("missing QF1 input descriptor"))?.admitted()?;
                        let job = prompt_token_ids_root_v1(terms.job_tokens).map_err(|_| invalid("invalid signed QF1 job"))?;
                        ExecInputBinding {
                            tokenizer: terms.tokenizer,
                            descriptor: frame.instance_descriptor,
                            context_digest: input.context_digest,
                            job,
                            job_tokens: terms.job_tokens.len().try_into().map_err(|_| invalid("QF1 job length overflow"))?,
                            max_leaves: terms.max_leaves,
                        }
                        .judge(&terminal, carrier.disclosure)
                        .map_err(invalid)?
                    }
                    _ => {
                        let frame = terms.qf1.ok_or_else(|| invalid("missing QF1 Readout descriptor"))?.admitted()?;
                        let record = native
                            .palw_tir_class_record_v1(terms.class_id)
                            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "missing QF1 Readout class"))?;
                        let registration = ReadoutRegistration {
                            class: terms.class_id,
                            artifact: terms.model_root,
                            tokenizer: terms.tokenizer,
                            descriptor: frame.instance_descriptor,
                            max_leaves: terms.max_leaves,
                        };
                        match relation {
                            Qf1TerminalRelation::TirLane => registration.judge_tir(&terminal, &record, carrier.disclosure),
                            Qf1TerminalRelation::DecodeDecision => registration.judge_decision(&terminal, &record, carrier.disclosure),
                            Qf1TerminalRelation::ReadoutChunk => registration.judge(&terminal, &record, carrier.disclosure),
                            Qf1TerminalRelation::TraceGeometry => {
                                registration.judge_trace_geometry(&terminal, &record, carrier.disclosure)
                            }
                            _ => unreachable!("terminal-only relations handled above"),
                        }
                        .map_err(invalid)?
                    }
                };
                let marker = Sha3_512::new()
                    .chain_update(case_domain)
                    .chain_update(input.chain)
                    .chain_update(receipt.as_bytes())
                    .chain_update(original.as_bytes())
                    .chain_update(carrier.disclosure)
                    .finalize()
                    .into();
                Ok(LocalTerminalCase { input, receipt, marker, verdict_domain, outcome })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublishedTerminalCase {
    pub block: Hash64,
    pub receipt: Hash64,
    pub relation: Qf1TerminalRelation,
    pub verdict: Option<(Hash64, TerminalOutcome)>,
}

/// Complete read of the terminal relations in the original case window
/// on a pinned parent. Other Court relations and approvals are separate inputs.
#[derive(Debug, PartialEq, Eq)]
pub struct BranchTerminalCourt {
    parent: Hash64,
    original: Hash64,
    window_elapsed: bool,
    cases: Vec<PublishedTerminalCase>,
}

impl BranchTerminalCourt {
    pub fn parent(&self) -> Hash64 {
        self.parent
    }

    pub fn original(&self) -> Hash64 {
        self.original
    }

    pub fn cases(&self) -> &[PublishedTerminalCase] {
        &self.cases
    }

    /// A clear terminal window alone cannot authorize Final. Verify the
    /// original Claim's other Court obligations and its assigned approvals.
    /// Ordinary G14 has no independent Gate C duty.
    pub fn blocks_success(&self) -> bool {
        !self.window_elapsed
            || self.cases.iter().any(|case| !matches!(case.verdict, Some((_, TerminalOutcome::ChallengeNotEstablished))))
    }
}

impl BranchExecInput<'_> {
    /// Scan from the EXEC certificate to the selected parent. Starting at the
    /// Panel's chosen receipt could omit a case against an earlier publication
    /// of the same Original. An exhausted budget or missing body leaves no
    /// usable result. Walk selected parents only, even during a reorg.
    pub fn read_terminal_court_at_parent(
        &self,
        native: &dyn ConsensusApi,
        expected_original: Hash64,
        original_block: Hash64,
        max_blocks: usize,
    ) -> io::Result<BranchTerminalCourt> {
        observation::published(native, self.parent, || {
            self.read_court_history(native, expected_original, original_block, max_blocks)
        })
    }

    fn read_court_history(
        &self,
        native: &dyn ConsensusApi,
        expected_original: Hash64,
        original_block: Hash64,
        max_blocks: usize,
    ) -> io::Result<BranchTerminalCourt> {
        let (body, signature) = decode_published_qf1_original(&read_accepted_block(native, original_block)?)?;
        let original = self.input.read_qf1_original_on_branch(native, self.parent, original_block, &body, &signature)?;
        if original != expected_original {
            return Err(invalid("QF1 terminal history belongs to a different Original"));
        }
        let parent_header = observation::header(native, self.parent)?;
        let timely = self.timely_blocks(native, self.input.certificate, max_blocks)?;
        let mut receipts = BTreeSet::new();
        let mut pending: BTreeMap<[u8; 64], (usize, TerminalOutcome)> = BTreeMap::new();
        let mut cases: Vec<PublishedTerminalCase> = Vec::new();
        for block in timely.into_iter().rev() {
            let source = read_accepted_block(native, block)?;
            let Some(marker) = observation::marker(&source)? else { continue };
            if let Some((i, outcome)) = pending.remove(&marker) {
                cases[i].verdict = Some((block, outcome));
                continue;
            }
            if marker == original.as_bytes() {
                if block == original_block
                    || decode_published_qf1_original(&source).is_ok_and(|(copy, sig)| {
                        copy == body && self.input.verify_original_body(&copy, &sig).is_ok_and(|id| id == original)
                    })
                {
                    receipts.insert(block);
                }
                continue;
            }
            // Only a well-formed, attached disclosure opens a terminal case.
            // Invalid or unrelated traffic cannot place a claim on hold.
            let Ok(carrier) = Qf1TerminalCarrier::from_block(&source) else { continue };
            if !receipts.contains(&carrier.original_block) {
                continue;
            }
            let resolved = match self.judge_terminal_carrier(native, original, &body, carrier) {
                Ok(resolved) => resolved,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Err(error),
                Err(_) => continue,
            };
            if resolved.marker != marker {
                continue;
            }
            pending.insert(resolved.recorded_verdict_marker(block), (cases.len(), resolved.outcome));
            cases.push(PublishedTerminalCase { block, receipt: carrier.original_block, relation: carrier.relation, verdict: None });
        }
        if !receipts.contains(&original_block) {
            return Err(invalid("missing original receipt in QF1 terminal history"));
        }
        Ok(BranchTerminalCourt {
            parent: self.parent, original, window_elapsed: parent_header.daa_score >= self.input.terms.deadline_exclusive_daa, cases,
        })
    }
}
