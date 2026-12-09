//! Producer facts are separately signed and bound to the actual winning
//! Original. This supporting carrier does not create an Original by itself.
use super::*;
use crate::{
    block::Block,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_gc2::original::VerifiedOriginalInput,
    palw_state_v2::{PalwChainStateV2, fast_jobs::JobPhaseV1},
    palw_tb1::exec_registration::{ExecRegistration, ExecRegistrationProfile},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
pub const TAG: &[u8; 8] = b"CCUFACT1";
pub const SIGNATURE_DOMAIN: &[u8] = b"MISAKA/CanonicalCCU/Original-facts/v1";
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CanonicalFactsStatementV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub registration: Hash64,
    pub claim: Hash64,
    pub attempt: Hash64,
    pub work_key: Hash64,
    pub model: Hash64,
    pub model_version: Hash64,
    pub execution_contract: Hash64,
    pub economics: Hash64,
    pub review: crate::palw_minimal_review_v1::MinimalReviewTermsV1,
    pub work: WorkAccountingBindingV1,
    pub counts: [u64; 4],
    pub four_roots: [Hash64; 4],
    pub ticket: [u8; 32],
    pub facts: CanonicalExecutionFactsV1,
}
impl CanonicalFactsStatementV1 {
    pub fn signing_id(&self) -> Hash64 {
        digest(SIGNATURE_DOMAIN, self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct SignedCanonicalFactsV1 {
    pub statement: CanonicalFactsStatementV1,
    pub signature: Vec<u8>,
}
impl SignedCanonicalFactsV1 {
    pub fn payload(&self) -> io::Result<Vec<u8>> {
        if self.signature.len() != MLDSA87_SIGNATURE_LEN {
            return Err(invalid("CCU owner signature length differs"));
        }
        let mut out = TAG.to_vec();
        BorshSerialize::serialize(self, &mut out)?;
        Ok(out)
    }
    pub fn verify(&self, owner: &[u8; 2592], policy: &CanonicalMeterPolicyV1) -> io::Result<()> {
        self.statement.facts.check_bounds(policy)?;
        if self.statement.version != VERSION {
            return Err(invalid("unknown CCU facts statement"));
        }
        let signature =
            MLDSA87Signature::new(self.signature.as_slice().try_into().map_err(|_| invalid("CCU owner signature length differs"))?);
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(*owner),
            self.statement.signing_id().as_byte_slice(),
            SIGNATURE_DOMAIN,
            &signature,
        )
        .map_err(|_| invalid("CCU facts owner signature is invalid"))
    }
    fn from_block(block: &Block, policy: &CanonicalMeterPolicyV1) -> io::Result<Option<std::sync::Arc<crate::palw_native_resource_v1::NativeRetainedV1<Self>>>> {
        let mut txs = block
            .transactions
            .iter()
            .filter(|t| t.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG));
        let Some(tx) = txs.next() else { return Ok(None) };
        let cap = usize::try_from(policy.max_facts_bytes)
            .map_err(|_| invalid("CCU fact byte limit"))?
            .checked_add(MLDSA87_SIGNATURE_LEN + 2048)
            .ok_or_else(|| invalid("CCU carrier bound overflows"))?;
        if txs.next().is_some() || tx.payload.len() > cap {
            return Err(invalid("duplicate or oversized CCU facts carrier"));
        }
        use crate::palw_native_resource_v1::{preflight_native_value_v1, reserve_native_pending_requests_v1, NativeRetainedV1, NativeCoverageV1};
        let bytes = &tx.payload[8..];
        // The typed preflight counts every routes/indices/signature allocation.
        // Reserve its actual owner and Arc header before Borsh or Arc allocates.
        let shape = preflight_native_value_v1::<Self>(bytes, bytes.len() as u64)?;
        let extra = (std::mem::size_of::<NativeRetainedV1<Self>>() - std::mem::size_of::<Self>()
            + 2 * std::mem::size_of::<usize>()) as u64;
        let requests = shape.logical_requests_v1().checked_add(extra)
            .ok_or_else(||io::Error::other(NativeCoverageV1::overflow::<Self>("Original facts retained owner")))?;
        let lease = reserve_native_pending_requests_v1(requests).map_err(io::Error::other)?;
        let value:Self = borsh::from_slice(bytes)?;
        Ok(Some(std::sync::Arc::new(NativeRetainedV1::from_owner_reserved_v1(value,lease))))
    }
}
#[derive(Clone, Debug)]
pub struct VerifiedCanonicalOriginalV1 {
    pub(crate) work: VerifiedCanonicalJobWorkV1,
    pub(crate) signed: std::sync::Arc<crate::palw_native_resource_v1::NativeRetainedV1<SignedCanonicalFactsV1>>,
    pub(crate) offer: Hash64,
    pub(crate) model_decision: Hash64,
}
impl VerifiedCanonicalOriginalV1 {
    pub fn work(&self) -> &VerifiedCanonicalJobWorkV1 {
        &self.work
    }
}

/// Sealed input has already passed normal signature, target, EXEC/input and
/// source checks. Bind the additional owner-signed facts before storing it.
pub(crate) fn prepare(
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    input: &VerifiedOriginalInput,
    block: &Block,
    decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
) -> io::Result<Option<VerifiedCanonicalOriginalV1>> {
    verify_source(state, registration, &input.source, block, decoder)
}
pub(crate) fn recheck(
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    claim: Hash64,
    block: &Block,
    decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
) -> io::Result<Option<VerifiedCanonicalOriginalV1>> {
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("CCU receipt lost native Original authority"))?;
    verify_source(state, registration, &source, block, decoder)
}
fn verify_source(
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    source: &crate::palw_state_v2::gc2_original_receipt::OriginalSource,
    block: &Block,
    decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
) -> io::Result<Option<VerifiedCanonicalOriginalV1>> {
    let Some(terms) = registration.fast_final else {
        if block
            .transactions
            .iter()
            .any(|t| t.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG))
        {
            return Err(invalid("CCU facts cannot authorize a legacy Original"));
        }
        return Ok(None);
    };
    let row = state.fast_cycle_offer_for_terms(&terms)?.ok_or_else(|| invalid("CCU Original lacks actual accepted offer"))?;
    let Some(economics) = row.offer.job.economics else {
        if block.transactions.iter().any(|t| t.subnetwork_id==crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG)) {
            return Err(invalid("CCU facts cannot authorize a pre-CCU contract"));
        }
        return Ok(None);
    };
    let review = row.offer.job.review.ok_or_else(|| invalid("CCU Original lacks signed review terms"))?;
    review.validate()?;
    let miner = state.accepted_operator_declaration(review.miner_declaration)?
        .ok_or_else(|| invalid("CCU Original lacks prior co-signed Miner identity"))?;
    let declaration=&miner.receipt().declaration;
    if declaration.profile!=terms.profile || declaration.network!=economics.network
        || declaration.lease!=row.offer.lease || declaration.model!=registration.class_id
        || declaration.model_admission!=row.offer.job.accepted_model
        || declaration.operational_key!=*registration.owner
        || miner.receipt().accepted.blue_score>=row.accepted.blue_score
        || !declaration.covers(crate::palw_minimal_operator_v1::MINER,row.accepted.daa_score,row.accepted_clock_ms,
            review.deadline_daa,review.deadline_ms) {
        return Err(invalid("Miner identity differs from pre-offer scope or original deadlines"));
    }
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else {
        return Err(invalid("CCU Original lacks registered execution"));
    };
    let model = state
        .model_work_for_decision(registration.class_id, accepted)?
        .ok_or_else(|| invalid("CCU Original lacks genuine MAD2 model work authority"))?;
    model.model().check_economics(&economics)?;
    if economics.w_job_max != model.maximum_job_ccu(state, &row.offer.job)? {
        return Err(invalid("CCU Job reservation does not cover exact full decoder geometry"));
    }
    let mut projected = crate::palw_fast_final600::offer::StaticJobV1::from_registration(
        registration,
        row.offer.job.post_final,
        row.offer.job.earliest_open_daa,
        row.offer.job.latest_open_daa,
    )?;
    projected.economics = Some(economics);
    projected.review = Some(review);
    if projected != row.offer.job {
        return Err(invalid("CCU registered Job differs from its signed funded offer"));
    }
    if !matches!(row.phase,JobPhaseV1::ExecBound{close,slot,reservation}
        if close==source.work.execution_anchor&&slot==source.work.exec_slot&&reservation==source.reservation)
        || source.original_block != block.hash()
        || source.work.registration_id != Hash64::from_bytes(registration.key)
        || source.work.model_descriptor != descriptor
        || model.model().artifact != source.work.model_artifact
        || model.model().tokenizer != registration.tokenizer
        || model.model().descriptor != decoder.descriptor
        || economics.profile != terms.profile
        || economics.network != source.work.network_id
        || source.work.ticket_target != economics.target33()
        || registration.accounting != economics.id()
        || registration.difficulty != economics.target_snapshot
    {
        return Err(invalid("CCU Original changes its actual source, model or pre-EXEC contract"));
    }
    let signed =
        SignedCanonicalFactsV1::from_block(block, model.policy())?.ok_or_else(|| invalid("CCU Original lacks owner-signed facts"))?;
    signed.verify(registration.owner, model.policy())?;
    let statement = &signed.statement;
    if statement.network != economics.network
        || statement.profile != terms.profile
        || statement.registration != source.work.registration_id
        || statement.claim != source.subject.original_id
        || statement.attempt != source.subject.attempt
        || statement.work_key != source.subject.work_key
        || statement.model != model.model().model
        || statement.model_version != model.model_version()
        || statement.execution_contract != source.work.original_contract
        || statement.economics != economics.id()
        || statement.review != review
        || statement.counts != source.subject.counts
        || statement.four_roots != source.subject.roots
        || statement.ticket != source.subject.ticket
    {
        return Err(invalid("owner facts signature belongs to another actual Original"));
    }
    statement.facts.check_original_counts(source.subject.counts, decoder)?;
    if statement.facts.input_tokens > model.model().maximum.input_tokens
        || statement.facts.generated_tokens > model.model().maximum.generated_tokens
    {
        return Err(invalid("actual Job exceeds admitted model envelope"));
    }
    let record = state.tir_class_v1(&model.model().model).ok_or_else(|| invalid("CCU Original lost registered program"))?;
    let meter = model.model().check_program(model.policy(), record.program.as_ref())?;
    let ccu = statement.facts.check_meter(&meter)?.ccu()?;
    if ccu == 0 || ccu > economics.w_job_max {
        return Err(invalid("actual CCU exceeds pre-reserved Job maximum"));
    }
    let source_scope = CanonicalJobSourceV1 {
        network: economics.network,
        profile: terms.profile,
        registration_id: source.work.registration_id,
        claim: source.subject.original_id,
        work_key: source.subject.work_key,
        original_block: source.original_block,
        execution_contract: source.work.original_contract,
        model: registration.class_id,
        four_roots: source.subject.roots,
    };
    source_scope.validate()?;
    let binding = WorkAccountingBindingV1 {
        model_version: model.model_version(),
        meter: model.model().meter,
        work_profile: model.model().id(),
        facts: statement.facts.id(),
        ccu,
        job_max: economics.w_job_max,
    };
    if statement.work != binding { return Err(invalid("Miner-signed facts or CCU differ from the Node calculation")); }
    Ok(Some(VerifiedCanonicalOriginalV1 {
        work: VerifiedCanonicalJobWorkV1 { source: source_scope, binding },
        signed,
        offer: row.id(),
        model_decision: accepted,
    }))
}
crate::palw_native_resource_v1::native_struct!(CanonicalFactsStatementV1;version,network,profile,registration,claim,attempt,work_key,model,model_version,execution_contract,economics,review,work,counts,four_roots,ticket,facts);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalFactsStatementV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,crate::palw_minimal_review_v1::MinimalReviewTermsV1,WorkAccountingBindingV1,[u64;4],[Hash64;4],[u8;32],CanonicalExecutionFactsV1);
crate::palw_native_resource_v1::native_struct!(SignedCanonicalFactsV1;statement,signature);
crate::palw_native_resource_v1::wire::wire_struct!(SignedCanonicalFactsV1;CanonicalFactsStatementV1,Vec<u8>);
crate::palw_native_resource_v1::native_struct!(VerifiedCanonicalOriginalV1;work,signed,offer,model_decision);
