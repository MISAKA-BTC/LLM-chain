//! One bounded outer frame. The original GC2 and paid registration bytes remain
//! intact, and old readers reject the new prefix instead of upgrading a contract.
use super::CycleTermsV1;
use crate::palw_gc2::registration::{self as gc2, RegistrationError};
use crate::palw_tb1::exec_registration::{ExecRegistration, ExecRegistrationProfile};

pub const CONTEXT_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600Court6h/exec-registration/v1";
pub const SIGNATURE_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600Court6h/exec-registration-signature/v1";
pub const WRAPPER_OVERHEAD: usize = CONTEXT_DOMAIN.len() + 4 + CycleTermsV1::WIRE_BYTES;
pub const MAX_INNER_BYTES: usize = gc2::MAX_BASE_CONTEXT_BYTES + gc2::WRAPPER_OVERHEAD;

pub fn split_wrapper(bytes: &[u8]) -> Result<Option<(&[u8], CycleTermsV1)>, RegistrationError> {
    let Some(bytes) = bytes.strip_prefix(CONTEXT_DOMAIN) else {
        return Ok(None);
    };
    let (raw_len, bytes) = bytes.split_first_chunk::<4>().ok_or(RegistrationError::Encoding)?;
    let len = usize::try_from(u32::from_le_bytes(*raw_len)).map_err(|_| RegistrationError::Encoding)?;
    if !(1..=MAX_INNER_BYTES).contains(&len) || len.checked_add(CycleTermsV1::WIRE_BYTES) != Some(bytes.len()) {
        return Err(RegistrationError::Encoding);
    }
    let (inner, raw_terms) = bytes.split_at(len);
    // Exactly one GC2 wrapper is required. Recursive fast/GC2 framing is rejected.
    if gc2::split_wrapper(inner)?.is_none() {
        return Err(RegistrationError::BaseContract);
    }
    let terms: CycleTermsV1 = borsh::from_slice(raw_terms).map_err(|_| RegistrationError::Encoding)?;
    terms.validate().map_err(|_| RegistrationError::Terms)?;
    Ok(Some((inner, terms)))
}

/// Framing/identity checks only. New-contract native admission checks profile,
/// frozen registration set, independent releases, one slot and funded capacity.
pub fn check_inner(row: &ExecRegistration<'_>, terms: CycleTermsV1) -> Result<(), RegistrationError> {
    terms.validate().map_err(|_| RegistrationError::Terms)?;
    let gc2 = row.gc2_terms.ok_or(RegistrationError::BaseContract)?;
    if row.fast_final.is_some()
        || crate::palw_tb1::exec_registration::exec_target_threshold(&row.target).is_none()
        || !row.ticket_qualified_panel
        || row.court_policy.is_none()
        || row.post_final.is_none()
        || row.quote.is_none()
        || !matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })
        || row.class_id != terms.job_class
        || gc2.resource_envelope != terms.resource_envelope
    {
        return Err(RegistrationError::BaseContract);
    }
    Ok(())
}

pub fn wrap(inner: &[u8], terms: CycleTermsV1) -> Result<Vec<u8>, RegistrationError> {
    if !(1..=MAX_INNER_BYTES).contains(&inner.len()) || gc2::split_wrapper(inner)?.is_none() {
        return Err(RegistrationError::BaseContract);
    }
    let row = ExecRegistration::inspect_context(inner).map_err(|_| RegistrationError::BaseContract)?;
    check_inner(&row, terms)?;
    let mut bytes = Vec::with_capacity(inner.len() + WRAPPER_OVERHEAD);
    bytes.extend_from_slice(CONTEXT_DOMAIN);
    bytes.extend_from_slice(&(inner.len() as u32).to_le_bytes());
    bytes.extend_from_slice(inner);
    bytes.extend(borsh::to_vec(&terms).map_err(|_| RegistrationError::Encoding)?);
    Ok(bytes)
}


/// V4 freezes the service/deadline envelope before VSS. The completed base
/// contract separately commits the actual Ready DAA; it cannot be guessed in
/// a pre-randomness offer or fed back into its own hash.
pub fn minimal_expiry_commitment(
    profile: crate::Hash64, deadline: u64, quote: &crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    court: crate::palw_tb1::winner_clock::Policy,
    local: crate::palw_tb1::winner_capacity::LocalEvidencePolicy,
    split: crate::palw_tb1::winner_capacity::SplitFilingPolicy,
) -> crate::Hash64 {
    use sha3::{Digest, Sha3_512};
    crate::Hash64::from_bytes(Sha3_512::new()
        .chain_update(b"MISAKA/PALW/MinimalGC2/pre-EXEC-expiry/v4")
        .chain_update(borsh::to_vec(&(profile, deadline, quote.valid_from, quote.deadline, court, local, split))
            .expect("fixed expiry envelope"))
        .finalize().into())
}

/// Keep the complete GC2 resource commitment in the individually signed
/// pre-EXEC contract. The outer cycle envelope remains common to the queue.
pub(crate) fn bind_job_resources(expiry: crate::Hash64, resources: crate::Hash64) -> crate::Hash64 {
    crate::palw_canonical_ccu_v1::digest(b"MISAKA/PALW/MinimalGC2/pre-EXEC-resources/v2", &(expiry, resources))
}

impl super::offer::StaticJobV1 {
    pub fn pre_exec_expiry(&self, profile: crate::Hash64, individual: bool) -> crate::Hash64 {
        let expiry = minimal_expiry_commitment(profile, self.deadline_exclusive_daa, &self.quote, self.court, self.local, self.split);
        if !individual { return expiry; }
        let geometry = (crate::palw_gc2::runtime::SEED_TOKENS, self.job_tokens, self.vocab,
                        self.max_positions, self.decode_tokens, self.max_leaves);
        let resources = crate::palw_canonical_ccu_v1::digest(b"MISAKA/PALW/GC2/resource-envelope/v1",
            &(geometry, Some(self.court), Some(self.local), Some(self.split), self.quote.limits));
        bind_job_resources(expiry, resources)
    }
}

impl super::offer::JobOfferV1 {
    /// Both live drafting and recovery start with the same signed template.
    /// Preserve its encoding when filling the native reward. Admission checks
    /// the selected profile independently of the template's encoding.
    pub fn freeze_economics(&mut self, economics: crate::palw_minimal_economics_v1::FrozenJobEconomicsV1) {
        let individual = self.version == 2 && self.job.gc2.expiry_policy == self.job.pre_exec_expiry(self.profile, true);
        self.job.economics = Some(economics);
        self.job.target = economics.target33();
        self.job.difficulty = economics.target_snapshot;
        self.job.accounting = economics.id();
        self.job.quote.limits.max_reward = economics.reserved_reward;
        if self.version == 2 {
            self.job.gc2.expiry_policy = self.job.pre_exec_expiry(self.profile, individual);
        }
    }
}

/// Deterministic projection of an already accepted, three-owner-signed Job.
/// The result is a context, never a forged legacy owner/funder signature.
pub fn from_frozen_offer(
    params: &crate::config::params::Params,
    offer: &super::offer::JobOfferV1,
    terms: CycleTermsV1,
    ready: &crate::palw_state_v2::fast_vss::CycleReadyReceiptV1,
    close_daa: u64,
) -> std::io::Result<Vec<u8>> {
    use crate::palw_tb1::exec_registration as e;
    let bad = |s| std::io::Error::new(std::io::ErrorKind::InvalidData, s);
    let job = &offer.job;
    job.validate()?;
    if offer.version != 2 || offer.review.is_none() || job.gc2.version != gc2::MINIMAL_REVIEW_VERSION
        || ready.lease != offer.lease || ready.cycle_sequence != offer.cycle_sequence
        || !(job.earliest_open_daa..=job.latest_open_daa).contains(&ready.accepted.daa_score)
        || terms.funding_reservation != offer.reward_reservation()
        || job.gc2.expiry_policy != job.pre_exec_expiry(offer.profile,
            params.palw_fast_final600_at(ready.accepted.daa_score)
                .is_some_and(|p| p.id() == offer.profile && p.uses_job_resources()))
    { return Err(bad("new EXEC context differs from its pre-randomness Job authority")); }
    let post = job.post_final.terms(ready.accepted.daa_score, job.court, job.quote.limits.max_reward).map_err(bad)?;
    let award = job.post_final.deferred_award.map(|policy| policy.signed_terms(
        params, close_daa, job.court, post, job.quote.deadline,
        params.palw_tb1_stage_capacity_policy().filter(|p|p.original_window).map(|p|p.id()),
    )).transpose().map_err(bad)?;
    let mut base = if award.is_some() { e::HEX64_DEFERRED_AWARD_DOMAIN } else { e::HEX64_POST_FINAL_DOMAIN }.to_vec();
    for value in [job.accepted_model,job.descriptor,job.source,ready.accepted.block,ready.id(),
        ready.accepted.block,terms.registration_set,job.beneficiary,job.model_root,job.class_id,
        job.tokenizer,job.job,job.policy,job.difficulty,job.accounting] {
        base.extend_from_slice(value.as_byte_slice());
    }
    base.extend_from_slice(&job.owner);
    base.extend_from_slice(&job.nonce);
    base.extend_from_slice(&job.target);
    for value in [job.job_tokens,job.vocab,job.max_positions,job.decode_tokens] { base.extend(value.to_be_bytes()); }
    for value in [job.max_leaves,ready.accepted.daa_score,job.deadline_exclusive_daa] { base.extend(value.to_be_bytes()); }
    base.extend(borsh::to_vec(&job.court)?);
    base.extend_from_slice(e::LOCAL_EVIDENCE_TAG);
    base.extend(borsh::to_vec(&job.local)?);
    base.extend_from_slice(e::SPLIT_FILING_TAG);
    base.extend(borsh::to_vec(&job.split)?);
    base.extend(borsh::to_vec(&post)?);
    if let Some(award) = award { base.extend(award.wire_bytes()); }
    base.extend_from_slice(e::MOE2_QUOTE_DOMAIN);
    base.extend(borsh::to_vec(&job.quote)?);
    let mut gc2_terms = job.gc2;
    gc2_terms.original_contract = gc2::RegistrationTerms::original_contract(gc2_terms.protocol_profile,&base);
    let inner = gc2::wrap(&base,gc2_terms).map_err(|_|bad("invalid derived GC2 wrapper"))?;
    let context = wrap(&inner,terms).map_err(|_|bad("invalid derived native EXEC wrapper"))?;
    let row = ExecRegistration::inspect_context(&context).map_err(|_|bad("invalid derived EXEC fields"))?;
    job.check_registration(&row,params,close_daa)?;
    Ok(context)
}
