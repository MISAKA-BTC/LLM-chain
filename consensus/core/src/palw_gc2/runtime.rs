//! GC2 runtime commitments and the canonical 512-bit execution input.
//! This module never rewrites the legacy HEX64 descriptor or seed decoder.
use super::{
    CanonicalComputation, CertificationSubject, SeedTokenAlphabet, WorkContext,
    anchor::AnchoredWorkContext,
    profile::Gc2Profile,
    registration::{self, AcceptedForfeitureTerms, RegistrationTerms},
};
use crate::{
    Hash64,
    palw_artifact::PalwArtifactMerkleFrontierV1,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_qf1::{
        decoder_spec::{DecoderSpec, RegisteredDecoder},
        hex64_terminal::hash,
    },
    palw_state_v2::{PalwChainStateV2, gc2_original_receipt::OriginalSource},
    palw_tb1::{
        exec_registration::{ExecRegistration, ExecRegistrationProfile},
        winner_capacity, winner_clock,
    },
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PALW_TIR_LAYOUT_VERSION_V1, PalwTirClassV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

mod proposal;
pub use proposal::{ProposedInput, WorkProposalV1};
mod native;
pub use native::reserve_input_workspace;

pub const SEED_TOKENS: u32 = 64;
pub const ORIGINAL_BINDING_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/original-binding-signature/v1";
// The reference TIR v1 integer primitives define the numerical result. The
// optimized node executor must match them; local CPU/GPU choices are absent.
const RUNTIME_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/tir-v1/byte-seed-prefix64/greedy-lowest/eos-final-carry/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeError {
    Encoding,
    Profile,
    Binding,
    Model,
    Geometry,
    History,
    Input,
    Capacity,
    Ticket,
    Original,
    Signature,
}

fn input_error(error: super::Gc2IdentityError) -> RuntimeError {
    match error {
        super::Gc2IdentityError::AllocationUnavailable => RuntimeError::Capacity,
        _ => RuntimeError::Input,
    }
}

fn digest(domain: &[u8], value: &impl BorshSerialize) -> Result<Hash64, RuntimeError> {
    Ok(Hash64::from_bytes(
        Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value).map_err(|_| RuntimeError::Encoding)?).finalize().into(),
    ))
}

fn authenticated_exec(work: &WorkContext, state: &PalwChainStateV2) -> Result<Hash64, RuntimeError> {
    if let Some(close) = state.fast_exec_close(work.execution_anchor).map_err(|_| RuntimeError::History)? {
        let certificate =
            state.fast_exec_certificate(work.execution_anchor).map_err(|_| RuntimeError::History)?.ok_or(RuntimeError::History)?;
        let cycle = state.fast_vss_cycle(close.close.cycle).map_err(|_| RuntimeError::History)?.ok_or(RuntimeError::History)?;
        let ready = cycle.ready().ok_or(RuntimeError::History)?;
        if close.ready != work.exec_round || ready.id() != work.exec_entropy_commitment {
            return Err(RuntimeError::Binding);
        }
        return digest(
            b"MISAKA/PALW/MinimalGC2/authenticated-exec-entropy/v2",
            &(close.close.round, ready.id(), close.freeze, certificate.seed),
        );
    }
    let close = state.tb1_exec_close_receipt(work.execution_anchor).ok_or(RuntimeError::History)?;
    let certificate = state.tb1_exec_certificate(work.execution_anchor).ok_or(RuntimeError::History)?;
    if certificate.close != work.execution_anchor || close.preparation != work.exec_round || certificate.freeze_id != close.freeze_id {
        return Err(RuntimeError::Binding);
    }
    // Carrier identity and signer subsets never contribute entropy.
    digest(
        b"MISAKA/PALW/GC2/authenticated-exec-entropy/v1",
        &(work.exec_round, work.exec_entropy_commitment, certificate.freeze_id, certificate.seed),
    )
}

pub fn byte_seed_alphabet() -> SeedTokenAlphabet {
    SeedTokenAlphabet { tokens: std::array::from_fn(|index| 3 + index as u32) }
}

fn opened_decoder(
    registration: &ExecRegistration<'_>,
    class: &PalwTirClassV1,
    base: &[u8],
    frame: &[u8],
) -> Result<RegisteredDecoder, RuntimeError> {
    let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile else {
        return Err(RuntimeError::Model);
    };
    if class.version != PALW_TIR_CLASS_VERSION_V1 || class.layout.version != PALW_TIR_LAYOUT_VERSION_V1 {
        return Err(RuntimeError::Model);
    }
    let mut decoder =
        DecoderSpec::open_registered(&descriptor.as_bytes(), base, frame, registration.class_id, registration.model_root, class)
            .map_err(|_| RuntimeError::Model)?;
    if decoder.vocab != registration.vocab
        || decoder.max_positions != registration.max_positions
        || decoder.spec.tokenizer_id != registration.tokenizer.as_bytes()
        || decoder.spec.max_new_tokens != registration.decode_tokens
        || registration.vocab < 259
    {
        return Err(RuntimeError::Model);
    }
    // The original descriptor still authenticates model/readout metadata.
    // Only the explicit GC2 input contract uses this new 64-token geometry.
    decoder.frame_tokens = SEED_TOKENS;
    if !decoder.accepts_exec(registration.vocab, registration.max_positions, registration.job_tokens, registration.decode_tokens)
        || registration.max_leaves < decoder.required_trace_capacity(registration.job_tokens, true)
    {
        return Err(RuntimeError::Geometry);
    }
    Ok(decoder)
}

fn terms_for(
    profile: Gc2Profile,
    version: u16,
    original_contract: Hash64,
    registration: &ExecRegistration<'_>,
    class: &PalwTirClassV1,
    decoder: &RegisteredDecoder,
) -> Result<RegistrationTerms, RuntimeError> {
    let quote = registration.quote.ok_or(RuntimeError::Binding)?;
    let mut terms = RegistrationTerms {
        version,
        protocol_profile: profile.id(),
        original_contract,
        model_descriptor: decoder.descriptor,
        rule: digest(b"MISAKA/PALW/GC2/numerical-rule/v1", &(class.version, class.graph_ir_root(), class.layout_digest()))?,
        decoder: digest(b"MISAKA/PALW/GC2/decoder/v1", &decoder.spec)?,
        runtime_semantics: digest(
            RUNTIME_DOMAIN,
            &(
                class.version,
                PALW_TIR_LAYOUT_VERSION_V1,
                decoder.spec.block,
                decoder.spec.layer,
                decoder.spec.node,
                decoder.spec.slot,
                decoder.spec.width,
                decoder.spec.max_new_tokens,
                decoder.spec.eos,
            ),
        )?,
        input_generator: byte_seed_alphabet().commitment().map_err(|_| RuntimeError::Input)?,
        prompt: SeedTokenAlphabet::prompt_commitment_from_root(registration.job, registration.job_tokens)
            .map_err(|_| RuntimeError::Input)?,
        resource_envelope: digest(
            b"MISAKA/PALW/GC2/resource-envelope/v1",
            &(
                (
                    SEED_TOKENS,
                    registration.job_tokens,
                    registration.vocab,
                    registration.max_positions,
                    registration.decode_tokens,
                    registration.max_leaves,
                ),
                registration.court_policy,
                registration.local_evidence_policy,
                registration.split_filing_policy,
                quote.limits,
            ),
        )?,
        expiry_policy: digest(
            b"MISAKA/PALW/GC2/expiry-policy/v1",
            &(
                (registration.open_daa, registration.deadline_exclusive_daa, quote.valid_from, quote.deadline),
                registration.court_policy,
                registration.post_final,
                registration.deferred_award.map(|award| (award.policy_digest, award.last_award_daa, award.economic_depth)),
            ),
        )?,
    };
    if version == registration::MINIMAL_REVIEW_VERSION {
        let fast = registration.fast_final.ok_or(RuntimeError::Binding)?;
        terms.expiry_policy = crate::palw_fast_final600::registration::minimal_expiry_commitment(
            fast.profile,
            registration.deadline_exclusive_daa,
            &quote,
            registration.court_policy.ok_or(RuntimeError::Binding)?,
            registration.local_evidence_policy.ok_or(RuntimeError::Binding)?,
            registration.split_filing_policy.ok_or(RuntimeError::Binding)?,
        );
        // Never infer the encoding from untrusted Job bytes. Only an explicit
        // activation can reserve a shared cycle and bind per-Job resources.
        let selected = profile.minimal_activation_at(registration.open_daa).map(|a| a.profile)
            .or_else(|| profile.public_minimal_activation_at(registration.open_daa).map(|a| a.profile));
        if let Some(p) = selected.filter(|p| p.uses_job_resources()) {
            fast.check_profile(&p, registration.open_daa).map_err(|_| RuntimeError::Profile)?;
            terms.expiry_policy = crate::palw_fast_final600::registration::bind_job_resources(
                terms.expiry_policy, terms.resource_envelope);
            terms.resource_envelope = p.capacity_commitment;
        }
    }
    if registration::funds_court_fault(version) {
        terms.resource_envelope = digest(
            b"MISAKA/PALW/GC2/funded-court-resources/v2",
            &(terms.resource_envelope, terms.expiry_policy, registration::FAULT_STOCK_BYTES),
        )?;
        terms.expiry_policy = registration::funded_expiry_commitment(
            terms.protocol_profile,
            terms.original_contract,
            terms.resource_envelope,
            registration.open_daa,
            registration.deadline_exclusive_daa,
        );
        if version == registration::TRACE_RETENTION_VERSION {
            let policy = registration::trace_retention_policy(profile.id(), registration.open_daa).ok_or(RuntimeError::Profile)?;
            policy.until_exclusive(registration.deadline_exclusive_daa).ok_or(RuntimeError::Profile)?;
            terms.expiry_policy = policy.expiry_commitment(terms.expiry_policy);
        }
    }
    terms.validate().map_err(|_| RuntimeError::Profile)?;
    if !profile.active_at(registration.open_daa) {
        return Err(RuntimeError::Profile);
    }
    Ok(terms)
}

/// Used before the new outer registration signature. Every term is derived
/// from the actual immutable inner contract and registered program openings.
pub fn derive_terms(
    profile: Gc2Profile,
    base_context: &[u8],
    class: &PalwTirClassV1,
    base: &[u8],
    frame: &[u8],
) -> Result<RegistrationTerms, RuntimeError> {
    if registration::split_wrapper(base_context).map_err(|_| RuntimeError::Encoding)?.is_some() {
        return Err(RuntimeError::Binding);
    }
    let parsed = ExecRegistration::inspect_context(base_context).map_err(|_| RuntimeError::Encoding)?;
    let decoder = opened_decoder(&parsed, class, base, frame)?;
    let version = if profile.manifest().version == registration::FAULT_STOCK_VERSION
        && registration::trace_retention_policy(profile.id(), parsed.open_daa).is_some()
    {
        registration::TRACE_RETENTION_VERSION
    } else {
        profile.manifest().version
    };
    terms_for(profile, version, RegistrationTerms::original_contract(profile.id(), base_context), &parsed, class, &decoder)
}

/// The geometry decoder is deliberately private. Calling the legacy
/// input_tokens(frame, attempt32, job) on GC2 work is not an available method.
pub struct Runtime {
    decoder: RegisteredDecoder,
    terms: RegistrationTerms,
    registration: Hash64,
    preparation: Hash64,
    qualified_rounds: Hash64,
    model: Hash64,
    target: [u8; 33],
    job_tokens: u32,
    max_leaves: u64,
    owner: MLDSA87VerificationKey,
    court: Option<winner_clock::Policy>,
    local: Option<winner_capacity::LocalEvidencePolicy>,
    split: Option<winner_capacity::SplitFilingPolicy>,
    numerical_program_and_artifact: Hash64,
    registration_open_daa: u64,
    registration_deadline: u64,
    accepted_forfeiture: Option<AcceptedForfeitureTerms>,
}

impl Runtime {
    /// The caller supplies the exact signed context from a verified carrier.
    pub fn open(profile: Gc2Profile, context: &[u8], class: &PalwTirClassV1, base: &[u8], frame: &[u8]) -> Result<Self, RuntimeError> {
        let parsed = ExecRegistration::inspect_context(context).map_err(|_| RuntimeError::Encoding)?;
        let wrapped = crate::palw_fast_final600::registration::split_wrapper(context)
            .map_err(|_| RuntimeError::Encoding)?
            .map_or(context, |(inner, _)| inner);
        let (inner, _) = registration::split_wrapper(wrapped).map_err(|_| RuntimeError::Encoding)?.ok_or(RuntimeError::Binding)?;
        let runtime = Self::from_verified_registration(profile, &parsed, class, base, frame)?;
        if runtime.terms.original_contract != RegistrationTerms::original_contract(profile.id(), inner) {
            return Err(RuntimeError::Binding);
        }
        Ok(runtime)
    }

    /// Admission already authenticated this parsed registration and its outer
    /// framing. Recompute every semantic term at each applicable model cut.
    pub fn from_verified_registration(
        profile: Gc2Profile,
        parsed: &ExecRegistration<'_>,
        class: &PalwTirClassV1,
        base: &[u8],
        frame: &[u8],
    ) -> Result<Self, RuntimeError> {
        let stated = parsed.gc2_terms.ok_or(RuntimeError::Binding)?;
        stated.check_profile(profile, parsed).map_err(|_| RuntimeError::Profile)?;
        let decoder = opened_decoder(parsed, class, base, frame)?;
        let expected = terms_for(profile, stated.version, stated.original_contract, parsed, class, &decoder)?;
        if expected != stated {
            return Err(RuntimeError::Binding);
        }
        let numerical_program_and_artifact =
            digest(b"MISAKA/PALW/GC2/numerical-program-artifact/v1", &(class.graph_ir_root(), parsed.model_root))?;
        Ok(Self {
            decoder,
            terms: expected,
            registration: Hash64::from_bytes(parsed.key),
            preparation: parsed.preparation,
            qualified_rounds: parsed.qualified_rounds,
            model: parsed.model_root,
            target: parsed.target,
            job_tokens: parsed.job_tokens,
            max_leaves: parsed.max_leaves,
            owner: MLDSA87VerificationKey::new(*parsed.owner),
            court: parsed.court_policy,
            local: parsed.local_evidence_policy,
            split: parsed.split_filing_policy,
            numerical_program_and_artifact,
            registration_open_daa: parsed.open_daa,
            registration_deadline: parsed.deadline_exclusive_daa,
            accepted_forfeiture: stated.accepted_forfeiture(profile, parsed).map_err(|_| RuntimeError::Binding)?,
        })
    }

    pub fn spec(&self) -> &DecoderSpec {
        &self.decoder.spec
    }
    pub fn registration_open_daa(&self) -> u64 {
        self.registration_open_daa
    }
    pub fn accepted_forfeiture(&self) -> Option<AcceptedForfeitureTerms> {
        self.accepted_forfeiture
    }
    /// Only the authenticated GC2 runtime exposes this 64-token geometry to
    /// core replay. The legacy frame codec and input generator remain unchanged.
    pub(crate) fn decoder(&self) -> &RegisteredDecoder {
        &self.decoder
    }
    pub fn job_input_offset(&self) -> u64 {
        u64::from(SEED_TOKENS)
    }
    pub fn required_trace_capacity(&self) -> u64 {
        self.decoder.required_trace_capacity(self.job_tokens, true)
    }
    pub fn check_work_counts(&self, counts: [u64; 4]) -> Result<(), RuntimeError> {
        self.decoder.check_work_counts(self.job_tokens, self.max_leaves, counts).map_err(|_| RuntimeError::Geometry)
    }
    pub fn maximum_work_material_bytes(&self) -> Result<u64, RuntimeError> {
        self.decoder.maximum_work_material_bytes(self.job_tokens).map_err(|_| RuntimeError::Geometry)
    }
    pub fn winner_storage_policy(&self) -> Result<Option<winner_clock::Policy>, RuntimeError> {
        self.decoder.winner_storage_policy(self.job_tokens, self.court, self.local).map_err(|_| RuntimeError::Geometry)
    }
    pub fn winner_reserved_bytes(&self) -> Result<u64, RuntimeError> {
        let base = self
            .decoder
            .winner_reserved_bytes(self.job_tokens, self.court, self.local, self.split)
            .map_err(|_| RuntimeError::Geometry)?;
        registration::with_fault_stock(base, Some(self.terms)).map_err(|_| RuntimeError::Geometry)
    }

    fn check_context(&self, work: &WorkContext) -> Result<(), RuntimeError> {
        if work.registration_id != self.registration
            || work.exec_round != self.preparation
            || work.exec_entropy_commitment != self.qualified_rounds
            || work.model_artifact != self.model
            || work.ticket_target != self.target
            || work.protocol_profile != self.terms.protocol_profile
            || work.original_contract != self.terms.original_contract
            || work.model_descriptor != self.terms.model_descriptor
            || work.rule != self.terms.rule
            || work.decoder != self.terms.decoder
            || work.runtime_semantics != self.terms.runtime_semantics
            || work.input_generator != self.terms.input_generator
            || work.prompt != self.terms.prompt
            || work.resource_envelope != self.terms.resource_envelope
            || work.expiry_policy != self.terms.expiry_policy
        {
            return Err(RuntimeError::Binding);
        }
        Ok(())
    }

    /// The state must be the caller's authenticated parent view. Neither a raw
    /// seed nor a compatibility label is a public input to this constructor.
    pub fn derive_input(
        &self,
        anchor: &AnchoredWorkContext,
        state: &PalwChainStateV2,
        prompt: &[u32],
    ) -> Result<DerivedInput, RuntimeError> {
        let work = anchor.work();
        self.check_context(work)?;
        let authenticated_exec = authenticated_exec(work, state)?;
        self.input_from_authenticated(work, authenticated_exec, prompt)
    }

    /// Generate candidate work from a public native RPC proposal. The caller
    /// must first pin it with WorkProposalV1::check_selected. This result can
    /// only create a proposed owner declaration; admission derives a new input.
    pub fn propose_input(
        &self,
        proposal: &WorkProposalV1,
        state: &PalwChainStateV2,
        prompt: &[u32],
    ) -> Result<ProposedInput, RuntimeError> {
        let work = proposal.context()?;
        let entropy = authenticated_exec(&work, state)?;
        if entropy != proposal.authenticated_exec {
            return Err(RuntimeError::Binding);
        }
        Ok(ProposedInput { inner: self.input_from_authenticated(&work, entropy, prompt)? })
    }

    pub fn proposed_original_binding(
        &self,
        input: &ProposedInput,
        original: Hash64,
        counts: [u64; 4],
        roots: [Hash64; 4],
        ticket: [u8; 32],
    ) -> Result<OriginalBinding, RuntimeError> {
        self.original_binding(&input.inner, original, counts, roots, ticket)
    }

    /// Recompute a selected Original from its immutable, rooted full-width
    /// source. The caller supplies the actual job IDs and ordinary carrier;
    /// neither a label32 nor a raw context can select another computation.
    pub fn derive_selected_input(
        &self,
        state: &PalwChainStateV2,
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: &crate::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier<'_>,
        prompt: &[u32],
    ) -> Result<DerivedInput, RuntimeError> {
        let source = state.gc2_original_source(reference.claim).map_err(|_| RuntimeError::History)?.ok_or(RuntimeError::History)?;
        self.input_from_selected_source(&source, reference, original_block, original, prompt)
    }

    fn input_from_selected_source(
        &self,
        source: &OriginalSource,
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: &crate::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier<'_>,
        prompt: &[u32],
    ) -> Result<DerivedInput, RuntimeError> {
        if source.original_block != original_block
            || source.open_daa != self.registration_open_daa
            || source.deadline != self.registration_deadline
            || source.forfeiture != self.accepted_forfeiture
            || source.subject.original_id != reference.claim
            || source.work.execution_anchor != reference.close
            || source.work.exec_slot != reference.slot
            || source.reservation != reference.reservation
            || super::container_attempt_label(source.subject.attempt) != reference.attempt
        {
            return Err(RuntimeError::Binding);
        }
        let input = self.input_from_authenticated(&source.work, source.authenticated_exec, prompt)?;
        if source.computation != *input.computation()
            || source.subject
                != self.certification_subject(
                    &input,
                    reference.claim,
                    source.subject.counts,
                    source.subject.roots,
                    source.subject.ticket,
                )?
        {
            return Err(RuntimeError::Binding);
        }
        source.check_carrier(original).map_err(|_| RuntimeError::Original)?;
        let annex = original.gc2.as_ref().ok_or(RuntimeError::Original)?;
        self.verify_original_binding(
            &input,
            reference.claim,
            source.subject.counts,
            source.subject.roots,
            source.subject.ticket,
            &annex.binding,
            annex.signature,
        )?;
        Ok(input)
    }

    fn input_from_authenticated(
        &self,
        work: &WorkContext,
        authenticated_exec: Hash64,
        prompt: &[u32],
    ) -> Result<DerivedInput, RuntimeError> {
        self.check_context(work)?;
        if u32::try_from(prompt.len()).ok() != Some(self.job_tokens) {
            return Err(RuntimeError::Input);
        }
        let max_input = self
            .decoder
            .max_positions
            .checked_sub(self.decoder.spec.max_new_tokens.checked_sub(1).ok_or(RuntimeError::Geometry)?)
            .ok_or(RuntimeError::Geometry)? as usize;
        let tokens = byte_seed_alphabet()
            .canonical_input(work, authenticated_exec, prompt, self.decoder.vocab, max_input)
            .map_err(input_error)?;
        let context = work.execution_context_id().map_err(|_| RuntimeError::Input)?;
        let effective_seed = work.effective_seed(authenticated_exec).map_err(|_| RuntimeError::Input)?;
        let attempt = work.attempt_context_key(authenticated_exec).map_err(|_| RuntimeError::Input)?;
        let computation = CanonicalComputation {
            numerical_program_and_artifact: self.numerical_program_and_artifact,
            input_and_initial_state: prompt_token_ids_root_v1(&tokens).map_err(|_| RuntimeError::Input)?,
            prefix_origin_and_positions: digest(b"MISAKA/PALW/GC2/positions/v1", &(0u64, SEED_TOKENS, tokens.len() as u64))?,
            stop_and_readout_semantics: self.terms.runtime_semantics,
        };
        Ok(DerivedInput {
            registration: self.registration,
            context,
            authenticated_exec,
            effective_seed,
            attempt,
            work_key: computation.work_key().map_err(|_| RuntimeError::Input)?,
            computation,
            tokens,
        })
    }

    /// The ordinary Original owner/replay verifier authenticates the supplied
    /// body. This further binds all of it to the recomputed GC2 attempt and input.
    pub fn certification_subject(
        &self,
        input: &DerivedInput,
        original: Hash64,
        counts: [u64; 4],
        roots: [Hash64; 4],
        ticket: [u8; 32],
    ) -> Result<CertificationSubject, RuntimeError> {
        if input.registration != self.registration {
            return Err(RuntimeError::Binding);
        }
        self.check_work_counts(counts)?;
        if input.input_commitment(self.decoder.descriptor) != (counts[0], roots[0]) {
            return Err(RuntimeError::Original);
        }
        super::work_weight(&self.target, &ticket).map_err(|_| RuntimeError::Ticket)?;
        Ok(CertificationSubject { attempt: input.attempt, work_key: input.work_key, original_id: original, roots, counts, ticket })
    }

    pub fn original_binding(
        &self,
        input: &DerivedInput,
        original: Hash64,
        counts: [u64; 4],
        roots: [Hash64; 4],
        ticket: [u8; 32],
    ) -> Result<OriginalBinding, RuntimeError> {
        let subject = self.certification_subject(input, original, counts, roots, ticket)?;
        Ok(OriginalBinding {
            version: 1,
            execution_context: input.context,
            attempt: input.attempt,
            work_key: input.work_key,
            original,
            body: digest(b"MISAKA/PALW/GC2/original-body/v1", &(subject.counts, subject.roots, subject.ticket))?,
        })
    }

    /// A new GC2 annex must carry this complete binding and this owner's
    /// separate domain signature. A legacy signature over label32 is insufficient.
    #[allow(clippy::too_many_arguments)]
    pub fn verify_original_binding(
        &self,
        input: &DerivedInput,
        original: Hash64,
        counts: [u64; 4],
        roots: [Hash64; 4],
        ticket: [u8; 32],
        binding: &OriginalBinding,
        signature: &[u8],
    ) -> Result<(), RuntimeError> {
        if *binding != self.original_binding(input, original, counts, roots, ticket)? {
            return Err(RuntimeError::Binding);
        }
        let signature = MLDSA87Signature::new(signature.try_into().map_err(|_| RuntimeError::Signature)?);
        misaka_pq_auth::ml87::verify_portable(&self.owner, binding.message()?.as_byte_slice(), ORIGINAL_BINDING_DOMAIN, &signature)
            .map_err(|_| RuntimeError::Signature)
    }
}

/// Full-width authority and the exact numerical input are kept together.
/// The 32-byte label is exposed solely for the explicitly versioned old container.
pub struct DerivedInput {
    registration: Hash64,
    context: Hash64,
    authenticated_exec: Hash64,
    effective_seed: Hash64,
    attempt: Hash64,
    work_key: Hash64,
    computation: CanonicalComputation,
    tokens: Vec<u32>,
}
impl DerivedInput {
    pub fn context_id(&self) -> Hash64 {
        self.context
    }
    pub fn authenticated_exec(&self) -> Hash64 {
        self.authenticated_exec
    }
    pub fn computation(&self) -> &CanonicalComputation {
        &self.computation
    }
    pub fn effective_seed(&self) -> Hash64 {
        self.effective_seed
    }
    pub fn canonical_attempt(&self) -> Hash64 {
        self.attempt
    }
    pub fn work_key(&self) -> Hash64 {
        self.work_key
    }
    pub fn tokens(&self) -> &[u32] {
        &self.tokens
    }
    pub fn container_label(&self) -> [u8; 32] {
        super::container_attempt_label(self.attempt)
    }

    pub fn input_commitment(&self, descriptor: Hash64) -> (u64, Hash64) {
        let mut tree = PalwArtifactMerkleFrontierV1::default();
        for token in &self.tokens {
            tree.push(hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[1], &tree.leaf_count().to_le_bytes(), &token.to_le_bytes()]));
        }
        let count = tree.leaf_count();
        let root = hash(
            b"MISAKA/PALW/TIR/hex64-work/root/v1",
            &[
                descriptor.as_byte_slice(),
                &self.container_label(),
                &[1],
                &count.to_le_bytes(),
                tree.root().expect("GC2 has 64 seed tokens").as_byte_slice(),
            ],
        );
        (count, root)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct OriginalBinding {
    pub version: u16,
    pub execution_context: Hash64,
    pub attempt: Hash64,
    pub work_key: Hash64,
    pub original: Hash64,
    pub body: Hash64,
}
impl OriginalBinding {
    pub const WIRE_BYTES: usize = 2 + 5 * 64;
    pub fn message(&self) -> Result<Hash64, RuntimeError> {
        if self.version != 1 {
            return Err(RuntimeError::Encoding);
        }
        digest(b"MISAKA/PALW/GC2/original-binding/v1", self)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn selected_input_fixture_for_court_v1() -> (RegisteredDecoder, DerivedInput) {
    let (runtime, work, prompt) = tests::fixture();
    let input = runtime.input_from_authenticated(&work, Hash64::from_u64_word(31), &prompt).unwrap();
    (runtime.decoder, input)
}
