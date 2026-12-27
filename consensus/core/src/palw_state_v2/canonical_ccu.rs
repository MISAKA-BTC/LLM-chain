//! Native BFT ownership and historical verification of canonical work terms.
//! An arithmetic profile alone never grants model, Job or reward authority.
use super::*;
use crate::{
    config::params::Params,
    palw_canonical_ccu_v1::{
        CanonicalExecutionFactsV1, CanonicalJobGeometryV1, CanonicalJobSourceV1,
        CanonicalMeterPolicyV1, ModelWorkAdmissionV1,
        VerifiedCanonicalJobWorkV1, VerifiedModelWorkV1, WorkAccountingBindingV1,
        admission::VerifiedModelWorkOpeningV1,
    },
    palw_fast_final600::{FastFinalProfileV1, offer::StaticJobV1},
    palw_native_resource_v1::{
        NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1,
    },
    palw_qf1::decoder_spec::{DecoderSpec, RegisteredDecoder},
    palw_tb1::mad2_admission::AdmissionProposal,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const PREFIX: &[u8] = b"CanonicalCCU/v1/";
const OPENING: &[u8] = b"CanonicalCCU/v1/model-opening/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid native canonical CCU model history");
fn invalid(reason: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, reason) }
fn key(anchor: Hash64) -> Vec<u8> { [OPENING, anchor.as_byte_slice()].concat() }

/// The opening remains immutable after YES/NO, expiry and later generations.
/// The ordinary BFT decision supplies the authority; this row supplies its
/// descriptor preimage and Node-derived meter terms.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct NativeModelWorkOpeningV1 {
    pub accepted: PalwBlockContextV2,
    pub proposal: AdmissionProposal,
    pub body: ModelWorkAdmissionV1,
    pub meter: CanonicalMeterPolicyV1,
    pub registered_hex64: bool,
    pub program_disclosure: Vec<u8>,
}
impl NativeModelWorkOpeningV1 {
    fn validate(&self) -> io::Result<()> {
        self.body.check_proposal(&self.proposal, &self.meter)?;
        if self.accepted.block == Hash64::default()
            || self.accepted.daa_score >= self.proposal.deadline_exclusive
            || self.program_disclosure.len() > crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES
            || self.registered_hex64 == self.program_disclosure.is_empty()
        {
            return Err(invalid("invalid immutable CCU model opening"));
        }
        Ok(())
    }
    fn base_proposal(&self) -> AdmissionProposal {
        let mut base = self.proposal;
        base.registration_ref = self.body.base_registration;
        base
    }
    fn decoder(&self, state: &PalwChainStateV2) -> io::Result<RegisteredDecoder> {
        if !self.registered_hex64 { return Err(io::Error::new(io::ErrorKind::Unsupported, "CCU Job requires a registered decoder contract")); }
        registered_decoder(state, &self.body.model, &self.program_disclosure)
    }
}

fn registered_decoder(
    state: &PalwChainStateV2, model: &crate::palw_canonical_ccu_v1::ModelWorkProfileV1, disclosure: &[u8],
) -> io::Result<RegisteredDecoder> {
    let (layout, base, frame) = crate::palw_tb1::mad2_admission::registration::split_hex64_program(disclosure)
        .ok_or_else(|| invalid("invalid retained decoder disclosure"))?;
    let record = state.tir_class_v1(&model.model).ok_or_else(|| invalid("missing retained TIR model"))?;
    record.check_program_v1().map_err(invalid)?;
    let mut reader = NativeWireReaderV1::new(layout, layout.len() as u64);
    crate::palw_tir_class_v1::PalwTirLayoutV1::scan_native_wire_v1(&mut reader)?;
    if reader.remaining() != 0 { return Err(invalid("trailing decoder layout")); }
    let class = crate::palw_tir_class_v1::PalwTirClassV1 {
        version: crate::palw_tir_class_v1::PALW_TIR_CLASS_VERSION_V1,
        program: record.program.as_ref().clone(),
        layout: borsh::from_slice(layout)?,
        tokenizer_id: record.tokenizer_id,
    };
    if class.layout_digest() != record.layout_digest
        || record.tokenizer_id != model.tokenizer {
        return Err(invalid("retained decoder differs from admitted model layout"));
    }
    DecoderSpec::open_registered(&model.descriptor.as_bytes(), base, frame,
        model.model, model.artifact, &class).map_err(io::Error::other)
}

mod genesis;
pub use genesis::GenesisWorkV1;
pub(super) use genesis::activate as activate_genesis_work;

pub(crate) enum RetainedWork {
    Decision(NativeModelWorkOpeningV1),
    Genesis(GenesisWorkV1, RegisteredDecoder),
}

impl RetainedWork {
    fn decoder(&self, state: &PalwChainStateV2) -> io::Result<RegisteredDecoder> {
        match self {
            Self::Decision(row) => row.decoder(state),
            Self::Genesis(_, decoder) => Ok(decoder.clone()),
        }
    }

    pub(crate) fn disclosure(&self) -> &[u8] {
        match self {
            Self::Decision(row) => &row.program_disclosure,
            Self::Genesis(row, _) => &row.program_disclosure,
        }
    }

}
impl PalwChainStateV2 {
    /// Resolve a CCU-wrapped proposal only through its exact native BFT opening.
    /// Unwrapped historical proposals retain their original registration hash.
    pub(crate) fn canonical_base_registration_ref(&self, proposal: &AdmissionProposal) -> io::Result<Hash64> {
        let anchor: Option<Hash64> = self.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE,
            &super::qf1_terminal_court::key(b'l', &proposal.proposal_id.as_bytes())));
        let Some(anchor) = anchor else { return Ok(proposal.registration_ref); };
        let Some(opening) = self.canonical_model_opening(anchor)? else { return Ok(proposal.registration_ref); };
        if opening.proposal != *proposal { return Err(invalid("CCU proposal differs from its original opening")); }
        Ok(opening.body.base_registration)
    }

    fn canonical_model_opening(&self, anchor: Hash64) -> io::Result<Option<NativeModelWorkOpeningV1>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(anchor)))) else { return Ok(None); };
        let opening: NativeModelWorkOpeningV1 = borsh::from_slice(raw)?;
        opening.validate()?;
        if opening.accepted.block != anchor { return Err(invalid("CCU model opening key differs from native anchor")); }
        Ok(Some(opening))
    }

    /// Authenticate the original YES without requiring it to remain the live
    /// generation. Existing signed contracts retain their original obligations.
    pub(crate) fn retained_model_work(
        &self, model: Hash64, decision: Hash64, profile: &FastFinalProfileV1,
    ) -> io::Result<(VerifiedModelWorkV1, RetainedWork)> {
        if let Some(row) = self.genesis_work(model)? && row.id() == decision {
            row.check_profile(profile)?;
            let decoder = row.check_selected(self)?;
            let verified = VerifiedModelWorkV1 {
                model: row.model, policy: row.meter, decision, generation: 1, opening: row.registration,
            };
            return Ok((verified, RetainedWork::Genesis(row, decoder)));
        }
        let vote = self.common_admission_decision(decision).ok_or_else(|| invalid("missing native CCU BFT decision"))?;
        if !vote.yes || vote.proposal.model != model { return Err(invalid("CCU work requires the original BFT YES")); }
        let opening = self.canonical_model_opening(vote.anchor)?.ok_or_else(|| invalid("BFT decision has no canonical meter opening"))?;
        let policy = profile.meter.ok_or_else(|| invalid("original profile has no canonical meter"))?;
        if opening.proposal != vote.proposal || opening.meter != policy || opening.body.network_profile != profile.id()
            || opening.body.model.network != profile.network
            || self.class(&model).map(|r| r.artifact_root) != Some(opening.body.model.artifact) {
            return Err(invalid("native BFT decision differs from its original CCU contract"));
        }
        let record = self.tir_class_v1(&model).ok_or_else(|| invalid("admitted CCU graph is unavailable"))?;
        if record.tokenizer_id != opening.body.model.tokenizer {
            return Err(invalid("CCU tokenizer differs from admitted model"));
        }
        opening.body.model.check_program(&policy, record.program.as_ref())?;
        let verified = VerifiedModelWorkV1 {
            model: opening.body.model, policy, decision,
            generation: vote.proposal.generation, opening: vote.anchor,
        };
        Ok((verified, RetainedWork::Decision(opening)))
    }

    /// Original immutable model bytes, checked against the retained native BFT
    /// decision and decoder. A later model generation cannot replace these bytes.
    pub fn canonical_model_work_opening(
        &self, model: Hash64, decision: Hash64, profile: &FastFinalProfileV1,
    ) -> io::Result<NativeModelWorkOpeningV1> {
        let (_, RetainedWork::Decision(opening)) = self.retained_model_work(model, decision, profile)? else {
            return Err(invalid("genesis work does not carry a BFT opening"));
        };
        opening.decoder(self)?;
        Ok(opening)
    }

    /// New registrations additionally require the currently effective,
    /// unconflicted model generation and the ordinary mining authorization.
    pub fn verified_model_work(
        &self, params: &Params, model: Hash64, decision: Hash64, daa: u64,
    ) -> io::Result<Option<VerifiedModelWorkV1>> {
        let Some(profile) = params.palw_fast_final600_at(daa).filter(|p| p.meter.is_some()) else { return Ok(None); };
        if let Some(row) = self.genesis_work(model)? {
            if !params.resident_service_v3_active_at(daa) || !row.bound_at(self, daa) || row.id() != decision
                || !self.model_mining_authorized_at_cut(model, daa, params.palw_current_protocol_cut())
                || params.palw_genesis_work_v1.as_ref().is_none_or(|rows| {
                    rows.binary_search_by_key(&model, |entry| entry.model.model).ok().is_none_or(|i| rows[i] != row)
                })
            {
                return Ok(None);
            }
            return self.retained_model_work(model, decision, &profile).map(|(work, _)| Some(work));
        }
        let Some((current, vote)) = self.effective_admission_receipt_at_cut(model, daa, params.palw_current_protocol_cut()) else { return Ok(None); };
        if current != decision || !vote.yes || self.common_admission_conflict(vote.anchor).is_some()
            || !self.model_mining_authorized_at_cut(model, daa, params.palw_current_protocol_cut()) {
            return Ok(None);
        }
        self.retained_model_work(model, decision, &profile).map(|(model, _)| Some(model))
    }

    /// Recompute the exact worst-case Job from its signed input/decode bounds.
    /// A caller cannot lower its reservation by supplying a smaller w_job_max.
    pub(crate) fn canonical_job_maximum(
        &self, job: &StaticJobV1, profile: &FastFinalProfileV1,
    ) -> io::Result<u128> {
        let (model, opening) = self.retained_model_work(job.class_id, job.accepted_model, profile)?;
        let decoder = opening.decoder(self)?;
        if !decoder.accepts_exec(job.vocab, job.max_positions, job.job_tokens, job.decode_tokens)
            || decoder.descriptor != job.descriptor || decoder.class_id != job.class_id
            || model.model().artifact != job.model_root || model.model().tokenizer != job.tokenizer {
            return Err(invalid("Job envelope differs from its original admitted decoder"));
        }
        let geometry = CanonicalJobGeometryV1 {
            input_tokens: decoder.frame_tokens.checked_add(job.job_tokens).ok_or_else(|| invalid("CCU input geometry overflows"))?,
            generated_tokens: job.decode_tokens,
        };
        if geometry.input_tokens > model.model().maximum.input_tokens
            || geometry.generated_tokens > model.model().maximum.generated_tokens
            || job.max_leaves < decoder.required_trace_capacity(job.job_tokens, true) {
            return Err(invalid("Job exceeds its approved model geometry"));
        }
        let record = self.tir_class_v1(&job.class_id).ok_or_else(|| invalid("Job graph unavailable"))?;
        let meter = model.model().check_program(model.policy(), record.program.as_ref())?;
        meter.work(geometry)?.ccu()
    }

    /// Bind checked arithmetic to the accepted Original and its exact signed
    /// offer. This does not claim to prove the semantic truth of replay facts;
    /// independent replay signatures and local Court remain mandatory.
    pub fn verify_canonical_job_work(
        &self, params: &Params, claim: Hash64, facts: &CanonicalExecutionFactsV1,
    ) -> io::Result<VerifiedCanonicalJobWorkV1> {
        let verified = self.verify_retained_canonical_job_work(claim, facts)?;
        let expected = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if verified.source().network != expected { return Err(invalid("canonical Job network mismatch")); }
        Ok(verified)
    }

    /// Recheck an existing obligation against its retained original profile;
    /// later model generations and target retargets cannot change that scope.
    pub fn verify_retained_canonical_job_work(
        &self, claim: Hash64, facts: &CanonicalExecutionFactsV1,
    ) -> io::Result<VerifiedCanonicalJobWorkV1> {
        let (terms, registration_id) = self.fast_final_cycle_terms(claim)?
            .ok_or_else(|| invalid("CCU claim has no native cycle contract"))?;
        let offer = self.fast_cycle_offer_for_terms(&terms)?.ok_or_else(|| invalid("CCU claim lost its signed Job offer"))?;
        let lease = self.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("CCU Job lost its original profile"))?;
        let profile = lease.profile;
        if terms.profile != profile.id() || terms.network != profile.network {
            return Err(invalid("CCU Original differs from the original network/profile"));
        }
        let job = &offer.offer.job;
        let economics = self.verify_retained_fast_job_economics(job, offer.offer.source_anchor, offer.accepted, &profile)?;
        let original = self.gc2_original_source(claim)?.ok_or_else(|| invalid("CCU claim lacks accepted Original source"))?;
        let original_block = original.original_block;
        let (model, opening) = self.retained_model_work(job.class_id, job.accepted_model, &profile)?;
        let decoder = opening.decoder(self)?;
        if original.subject.original_id != claim || original.work.registration_id != registration_id
            || self.qf1_original_receipt(claim).map(|r| r.0) != Some(original_block)
            || original.work.model_artifact != job.model_root || original.work.model_descriptor != job.descriptor
            || original.work.rule != job.gc2.rule
            || original.work.ticket_target != economics.terms().target33()
            || !economics.terms().ticket_wins(&original.subject.ticket).map_err(invalid)?
            || !matches!(offer.phase, super::fast_jobs::JobPhaseV1::ExecBound { close, slot, .. }
                if close == original.work.execution_anchor && slot == original.work.exec_slot) {
            return Err(invalid("CCU Original changes its signed Job or Ticket snapshot"));
        }
        decoder.check_work_counts(job.job_tokens, job.max_leaves, original.subject.counts).map_err(invalid)?;
        facts.check_original_counts(original.subject.counts, &decoder)?;
        let record = self.tir_class_v1(&job.class_id).ok_or_else(|| invalid("CCU model graph unavailable"))?;
        let meter = model.model().check_program(model.policy(), record.program.as_ref())?;
        let ccu = facts.check_meter(&meter)?.ccu()?;
        if ccu == 0 || ccu > economics.terms().w_job_max {
            return Err(invalid("actual canonical CCU exceeds the original Job reservation"));
        }
        let source = CanonicalJobSourceV1 {
            network: profile.network, profile: profile.id(), registration_id: original.work.registration_id,
            claim, work_key: original.subject.work_key, original_block,
            execution_contract: original.work.rule, model: job.class_id,
            four_roots: original.subject.roots,
        };
        source.validate()?;
        let binding = WorkAccountingBindingV1 {
            model_version: model.model_version(), meter: model.model().meter, work_profile: model.model().id(),
            facts: facts.id(), ccu, job_max: economics.terms().w_job_max,
        };
        Ok(VerifiedCanonicalJobWorkV1 { source, binding })
    }

    /// A nominal CCU reward exists only after both authenticated replay
    /// approvals. It uses the original signed economics, never today's subsidy.
    pub fn minimal_review_nominal_reward(&self,claim:Hash64)
        ->io::Result<Option<crate::palw_minimal_economics_v1::JobRewardUseV1>> {
        let Some(offer)=self.minimal_review_original_offer(claim)? else{return Ok(None)};
        if offer.offer.review.is_none(){return Ok(None)}
        let approval=self.verified_minimal_approval(claim)?.ok_or_else(||io::Error::new(
            io::ErrorKind::WouldBlock,"nominal CCU reward awaits both native replay approvals"))?;
        let lease=self.fast_cycle_lease(offer.offer.lease)?.ok_or_else(||invalid("CCU reward lost original profile"))?;
        let checked=self.verify_retained_fast_job_economics(&offer.offer.job,offer.offer.source_anchor,offer.accepted,&lease.profile)?;
        let result=checked.terms().actual_reward(approval.receipt().work.ccu).map_err(invalid)?;
        if result.reserved!=offer.reserved_reward_sompi {
            return Err(invalid("CCU reward differs from original native budget reservation"))
        }
        Ok(Some(result))
    }

    /// Ordinary registration still authenticates the base signed TIR object.
    /// The BFT registration_ref wraps it with CCU; it must be unwrapped only
    /// through this exact previously accepted opening.
    pub(super) fn canonical_registration_matches(
        &self, anchor: Hash64, proposal: &AdmissionProposal, object: &PalwConsensusObjectV2, kernel: Hash64,
    ) -> Result<bool, PalwStateV2Error> {
        let Some(opening) = self.canonical_model_opening(anchor).map_err(|_| INVALID)? else {
            return Ok(proposal.matches_registration(object, kernel));
        };
        if opening.proposal != *proposal || opening.registered_hex64 {
            return Ok(false);
        }
        let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. } = object else { return Ok(false); };
        Ok(opening.base_proposal().matches_registration(object, kernel)
            && opening.body.model.check_program(&opening.meter, &admission.class.program).is_ok())
    }
}

pub(super) fn record_opening(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, proposal: &AdmissionProposal,
    verified: &VerifiedModelWorkOpeningV1,
) -> Result<(), PalwStateV2Error> {
    let opening = NativeModelWorkOpeningV1 {
        accepted: *point, proposal: *proposal, body: verified.body, meter: verified.policy,
        registered_hex64: verified.registered_hex64, program_disclosure: verified.program_disclosure.clone(),
    };
    opening.validate().map_err(|_| INVALID)?;
    if builder.state.common_admission_pending(point.block, point.daa_score) != Some(*proposal)
        || builder.state.canonical_model_opening(point.block).map_err(|_| INVALID)?.is_some() {
        return Err(INVALID);
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(point.block), Some(&opening))
}

pub(super) fn validate_state(state: &PalwChainStateV2) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()); };
    for ((table, k), raw) in &route.aux {
        if !k.starts_with(PREFIX) { continue; }
        if *table == TABLE && genesis::is_row(k) {
            let row = genesis::decode(k, raw)?;
            if state.last_point().is_none_or(|p| p.daa_score < row.activation_daa) {
                return Err(invalid("genesis model work before activation"));
            }
            continue;
        }
        if *table != TABLE || !k.starts_with(OPENING) || k.len() != OPENING.len() + 64 {
            return Err(invalid("unknown canonical CCU state row"));
        }
        let row: NativeModelWorkOpeningV1 = borsh::from_slice(raw)?;
        row.validate()?;
        if *k != key(row.accepted.block) { return Err(invalid("CCU opening key mismatch")); }
        let pending: Option<AdmissionProposal> = route.aux_row(TABLE,
            &super::qf1_terminal_court::key(b'j', &row.accepted.block.as_bytes()));
        // Both pending and decided openings remain bound by the immutable
        // original proposal index even when the live generation has moved on.
        let index: Option<Hash64> = route.aux_row(TABLE,
            &super::qf1_terminal_court::key(b'l', &row.proposal.proposal_id.as_bytes()));
        if index != Some(row.accepted.block) || pending.is_some_and(|p| p != row.proposal) {
            return Err(invalid("CCU row has no matching ordinary BFT opening"));
        }
        if let Some(record) = state.tir_class_v1(&row.proposal.model) {
            if state.class(&row.proposal.model).map(|r| r.artifact_root) != Some(row.body.model.artifact)
                || record.tokenizer_id != row.body.model.tokenizer {
                return Err(invalid("retained CCU model differs from immutable registration"));
            }
            row.body.model.check_program(&row.meter, record.program.as_ref())?;
            if row.registered_hex64 { row.decoder(state)?; }
        } else if row.registered_hex64 {
            return Err(invalid("registered CCU opening lost its model"));
        }
    }
    Ok(())
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = entry else { continue; };
        if !k.starts_with(PREFIX) { continue; }
        if *table != TABLE || old.is_some() { return Err(INVALID); }
        if genesis::is_row(k) {
            let row = genesis::decode(k, new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let mut points = delta.entries.iter().filter_map(|entry| match entry {
                PalwDeltaEntryV2::LastPoint {old,new} => Some((old,new)),
                _ => None,
            });
            let Some((old, new)) = points.next() else { return Err(INVALID); };
            if points.next().is_some() || *new != Some(delta.point) || delta.point.daa_score < row.activation_daa
                || old.is_some_and(|p| p.daa_score >= row.activation_daa) { return Err(INVALID); }
            continue;
        }
        if !k.starts_with(OPENING) { return Err(INVALID); }
        let row: NativeModelWorkOpeningV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
        row.validate().map_err(|_| INVALID)?;
        if *k != key(row.accepted.block) || row.accepted != delta.point { return Err(INVALID); }
    }
    Ok(())
}
pub(crate) fn scan_row<R: io::Read>(key: &[u8], reader: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if genesis::is_row(key) { return genesis::scan(key, reader); }
    if !key.starts_with(OPENING) || key.len() != OPENING.len() + 64 { return Err(invalid("unknown CCU model row")); }
    NativeModelWorkOpeningV1::scan_native_wire_v1(reader)
}
crate::palw_native_resource_v1::native_struct!(NativeModelWorkOpeningV1;accepted,proposal,body,meter,registered_hex64,program_disclosure);
crate::palw_native_resource_v1::wire::wire_struct!(NativeModelWorkOpeningV1;PalwBlockContextV2,AdmissionProposal,ModelWorkAdmissionV1,CanonicalMeterPolicyV1,bool,Vec<u8>);
