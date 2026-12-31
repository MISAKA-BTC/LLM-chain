//! A pre-randomness job request. This is not an EXEC registration: the
//! preparation and qualified round do not exist yet. Three new-domain consents
//! authorize the input, the native reward reservation and the single Original
//! carrier fee independently. Native admission, not parsing, reserves them.
use super::FastFinalProfileV1;
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_gc2::registration::RegistrationTerms,
    palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    palw_native_carriage_v22::NativeCarrierEnvelopeV22,
    palw_tb1::{
        exec_registration::{DeferredAwardPolicy, ExecRegistration, ExecRegistrationProfile, PostFinalPolicy},
        winner_capacity::{LocalEvidencePolicy, SplitFilingPolicy},
        winner_clock::Policy,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub const TAG: &[u8; 8] = b"FFJOB001";
pub const REVIEW_TAG: &[u8; 8] = b"FFJOB002";
mod wire;

pub fn is_payload(payload: &[u8]) -> bool {
    payload.starts_with(TAG) || payload.starts_with(REVIEW_TAG)
}
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/job-offer/input/v1";
pub const REWARD_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/job-offer/reward-budget/v1";
pub const FEE_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/job-offer/original-fee/v1";
pub const MAX_BODY_BYTES: usize = 16_384;
pub const MAX_PAYLOAD_BYTES: usize = TAG.len() + 4 + MAX_BODY_BYTES + 3 * MLDSA87_SIGNATURE_LEN;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn digest(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value).expect("fixed job offer")).finalize().into(),
    )
}

/// Only the fields that can be known before fresh VSS begins. An exact policy,
/// rather than an arbitrary last-Final timestamp, authorizes the later derived
/// bounds. The opening DAA is authenticated at the actual Ready receipt.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StaticJobV1 {
    /// New-profile terms are signed by all three offer owners before EXEC.
    pub economics: Option<crate::palw_minimal_economics_v1::FrozenJobEconomicsV1>,
    pub accepted_model: Hash64,
    pub descriptor: Hash64,
    pub source: Hash64,
    pub beneficiary: Hash64,
    pub model_root: Hash64,
    pub class_id: Hash64,
    pub tokenizer: Hash64,
    pub job: Hash64,
    pub policy: Hash64,
    pub difficulty: Hash64,
    pub accounting: Hash64,
    pub owner: [u8; MLDSA87_PUBKEY_LEN],
    pub nonce: [u8; 32],
    pub target: [u8; 33],
    pub job_tokens: u32,
    pub vocab: u32,
    pub max_positions: u32,
    pub decode_tokens: u32,
    pub max_leaves: u64,
    pub earliest_open_daa: u64,
    pub latest_open_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub quote: Moe2PreDrawQuote,
    pub court: Policy,
    pub local: LocalEvidencePolicy,
    pub split: SplitFilingPolicy,
    pub post_final: PostFinalPolicy,
    /// original_contract is exactly zero here and is derived from the completed
    /// registration. All other GC2 terms remain part of this signed offer.
    pub gc2: RegistrationTerms,
}

impl StaticJobV1 {
    pub fn from_registration(
        row: &ExecRegistration<'_>,
        policy: PostFinalPolicy,
        earliest_open_daa: u64,
        latest_open_daa: u64,
    ) -> io::Result<Self> {
        let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, source } = row.profile else {
            return Err(invalid("job offer requires a registered real HEX64 job"));
        };
        let mut gc2 = row.gc2_terms.ok_or_else(|| invalid("job offer requires GC2 terms"))?;
        gc2.original_contract = Hash64::default();
        let spec = Self {
            economics: None,
            accepted_model: accepted,
            descriptor,
            source,
            beneficiary: row.beneficiary,
            model_root: row.model_root,
            class_id: row.class_id,
            tokenizer: row.tokenizer,
            job: row.job,
            policy: row.policy,
            difficulty: row.difficulty,
            accounting: row.accounting,
            owner: *row.owner,
            nonce: row.nonce,
            target: row.target,
            job_tokens: row.job_tokens,
            vocab: row.vocab,
            max_positions: row.max_positions,
            decode_tokens: row.decode_tokens,
            max_leaves: row.max_leaves,
            earliest_open_daa,
            latest_open_daa,
            deadline_exclusive_daa: row.deadline_exclusive_daa,
            quote: row.quote.ok_or_else(|| invalid("job offer has no exact reward quote"))?,
            court: row.court_policy.ok_or_else(|| invalid("job offer has no Court policy"))?,
            local: row.local_evidence_policy.ok_or_else(|| invalid("job offer has no evidence policy"))?,
            split: row.split_filing_policy.ok_or_else(|| invalid("job offer has no split policy"))?,
            post_final: policy,
            gc2,
        };
        spec.validate()?;
        Ok(spec)
    }

    pub fn validate(&self) -> io::Result<()> {
        if let Some(economics) = self.economics {
            economics.validate().map_err(invalid)?;
            if economics.model != self.class_id
                || economics.descriptor != self.descriptor
                || economics.target33() != self.target
                || economics.target_snapshot != self.difficulty
                || economics.id() != self.accounting
                || economics.reserved_reward != self.quote.limits.max_reward
            {
                return Err(invalid("signed Job fields differ from their frozen CCU/target/reward terms"));
            }
        }
        if crate::palw_tb1::exec_registration::exec_target_threshold(&self.target).is_none()
            || self.owner.iter().all(|b| *b == 0)
            || self.earliest_open_daa > self.latest_open_daa
            || self.latest_open_daa >= self.deadline_exclusive_daa
            || self.deadline_exclusive_daa == u64::MAX
            || self.earliest_open_daa < self.post_final.from_daa
            || self.quote.valid_from > self.earliest_open_daa
            || self.quote.deadline < self.deadline_exclusive_daa
            || self.quote.deadline == u64::MAX
            || self.quote.limits.max_reward == 0
            || self.quote.model != self.class_id
            || self.quote.artifact_root != self.model_root
            || self.job_tokens == 0
            || self.vocab == 0
            || self.max_positions == 0
            || self.max_leaves == 0
            || !self.court.valid()
            || !self.local.valid()
            || self.gc2.original_contract != Hash64::default()
            || !matches!(self.gc2.version, 1..=4)
            || self.gc2.model_descriptor != self.descriptor
            || [
                self.accepted_model,
                self.descriptor,
                self.source,
                self.beneficiary,
                self.model_root,
                self.class_id,
                self.tokenizer,
                self.job,
                self.policy,
                self.difficulty,
                self.accounting,
                self.quote.policy,
                self.quote.quote_anchor,
                self.gc2.protocol_profile,
                self.gc2.model_descriptor,
                self.gc2.rule,
                self.gc2.decoder,
                self.gc2.runtime_semantics,
                self.gc2.input_generator,
                self.gc2.prompt,
                self.gc2.resource_envelope,
                self.gc2.expiry_policy,
            ]
            .contains(&Hash64::default())
        {
            return Err(invalid("invalid finite static job offer"));
        }
        for open in [self.earliest_open_daa, self.latest_open_daa] {
            let terms = self.post_final.terms(open, self.court, self.quote.limits.max_reward).map_err(invalid)?;
            if !terms.fits(open, self.deadline_exclusive_daa, self.quote.deadline, self.court) {
                return Err(invalid("derived Final and Court bounds leave the signed reward window"));
            }
        }
        Ok(())
    }

    /// Native close additionally authenticates the Ready block, pair, frozen
    /// offer set and actual reservation. No future hash is authorized here.
    pub fn check_registration(&self, row: &ExecRegistration<'_>, params: &Params, close_daa: u64) -> io::Result<()> {
        self.validate()?;
        if let Some(economics) = self.economics {
            // The stored native offer, not a newer global snapshot, supplies the
            // terms of this trial. accounting signs the entire frozen record.
            if row.target != economics.target33() || row.difficulty != economics.target_snapshot || row.accounting != economics.id() {
                return Err(invalid("registration changes its pre-EXEC model target or reward snapshot"));
            }
        } else {
            let (snapshot, target) = params
                .palw_paid_registration_target(close_daa)
                .ok_or_else(|| invalid("no adopted natural target for completed registration"))?;
            if row.target != target || row.difficulty != snapshot {
                return Err(invalid("cycle cadence cannot change the original natural Ticket target"));
            }
        }
        if !(self.earliest_open_daa..=self.latest_open_daa).contains(&row.open_daa)
            || params.palw_post_final_policy_at(close_daa) != Some(self.post_final)
            || !row.ticket_qualified_panel
            || row.fast_final.is_none()
        {
            return Err(invalid("completed registration leaves the original offer policy or opening envelope"));
        }
        let mut projected = Self::from_registration(row, self.post_final, self.earliest_open_daa, self.latest_open_daa)?;
        // The inner accounting commitment above authenticates this exact
        // extension; native close also checks the already reserved offer ID.
        projected.economics = self.economics;
        projected.validate()?;
        if projected != *self {
            return Err(invalid("completed registration changes a signed static job field"));
        }
        let expected = self.post_final.terms(row.open_daa, self.court, self.quote.limits.max_reward).map_err(invalid)?;
        let award = self
            .post_final
            .deferred_award
            .map(|policy| {
                policy.signed_terms(
                    params,
                    close_daa,
                    self.court,
                    expected,
                    self.quote.deadline,
                    params.palw_tb1_stage_capacity_policy().filter(|p| p.original_window).map(|p| p.id()),
                )
            })
            .transpose()
            .map_err(invalid)?;
        if row.post_final != Some(expected) || row.deferred_award != award {
            return Err(invalid("completed registration changes the deterministic Final or economic terms"));
        }
        Ok(())
    }

    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/FastFinal600/static-job/v1", self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct OriginalFeeV1 {
    pub payer_key: [u8; MLDSA87_PUBKEY_LEN],
    pub input: TransactionOutpoint,
    pub maximum_fee: u64,
    pub envelope: NativeCarrierEnvelopeV22,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobOfferV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub lease: Hash64,
    pub source_anchor: Hash64,
    pub cycle_sequence: u64,
    pub job: StaticJobV1,
    pub original_fee: OriginalFeeV1,
    /// V2-only pre-EXEC candidate, role-cost and liability commitment. V1 wire
    /// bytes omit this field entirely and retain the original signature domains.
    pub review: Option<crate::palw_minimal_review_v1::MinimalReviewJobTermsV1>,
}

impl JobOfferV1 {
    pub fn id(&self) -> Hash64 {
        let domain: &[u8] =
            if self.version == 2 { b"MISAKA/PALW/MinimalGC2/job-offer/id/v2" } else { b"MISAKA/PALW/FastFinal600/job-offer/id/v1" };
        digest(domain, self)
    }
    pub fn signature_domains(&self) -> io::Result<[&'static [u8]; 3]> {
        match (self.version, self.review.is_some()) {
            (1, false) => Ok([OWNER_DOMAIN, REWARD_DOMAIN, FEE_DOMAIN]),
            (2, true) => Ok([
                b"MISAKA/PALW/MinimalGC2/job-offer/input/v2",
                b"MISAKA/PALW/MinimalGC2/job-offer/reward-budget/v2",
                b"MISAKA/PALW/MinimalGC2/job-offer/original-fee/v2",
            ]),
            _ => Err(invalid("job offer version and review contract disagree")),
        }
    }
    pub fn reward_reservation(&self) -> Hash64 {
        digest(b"MISAKA/PALW/FastFinal600/job-offer/reward-reservation/v1", &self.id())
    }
    pub fn fee_reservation(&self) -> Hash64 {
        digest(b"MISAKA/PALW/FastFinal600/job-offer/fee-reservation/v1", &self.id())
    }
    pub fn registration_set(&self) -> Hash64 {
        digest(b"MISAKA/PALW/FastFinal600/frozen-job-offers/v1", &(self.lease, self.profile, self.cycle_sequence, [self.id()]))
    }
    pub fn validate(&self, profile: &FastFinalProfileV1) -> io::Result<()> {
        profile.validate().map_err(invalid)?;
        self.job.validate()?;
        match (profile.economics, self.job.economics) {
            (Some(policy), Some(economics)) => {
                economics.check_policy(&policy).map_err(invalid)?;
                if economics.network != self.network || economics.profile != self.profile {
                    return Err(invalid("economic snapshot belongs to a different network/profile"));
                }
            }
            (None, None) => {}
            _ => return Err(invalid("missing or unexpected new-profile economic snapshot")),
        }
        self.signature_domains()?;
        match (profile.review, self.review.as_ref()) {
            (None, None) if self.version == 1 && matches!(self.job.gc2.version, 1..=3) => {}
            (Some(policy), Some(review)) if self.version == 2 => {
                review.validate()?;
                review.check_policy(&policy)?;
                if self.job.post_final.deferred_award.is_none()
                    || self.job.gc2.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION
                    || self.job.gc2.expiry_policy
                        != super::registration::minimal_expiry_commitment(
                            self.profile,
                            self.job.deadline_exclusive_daa,
                            &self.job.quote,
                            self.job.court,
                            self.job.local,
                            self.job.split,
                        )
                {
                    return Err(invalid(
                        "minimal review requires the signed pre-EXEC expiry contract and finite original award policy",
                    ));
                }
                for open in [self.job.earliest_open_daa, self.job.latest_open_daa] {
                    let terms = self.job.post_final.terms(open, self.job.court, self.job.quote.limits.max_reward).map_err(invalid)?;
                    let end = terms
                        .notice_until(terms.last_final_daa)
                        .ok_or_else(|| invalid("original award deadline overflow"))?
                        .min(self.job.quote.deadline);
                    if review.original_deadline_daa > terms.last_final_daa || review.fee_finalization_daa >= end {
                        return Err(invalid("review and fee deadlines must leave the original signed Final and award windows"));
                    }
                }
                if review.fee_input == self.original_fee.input || review.fee_input == self.job.quote.funding_bond.0 {
                    return Err(invalid("review service fees reuse the Original or reward responsibility source"));
                }
                if review.policy != policy.id()
                    || review.snapshot_parent != self.source_anchor
                    || review.role_liability_sompi != policy.role_liability_sompi
                    || review.role_fee_cap_sompi != policy.role_fee_cap_sompi
                    || review.original_deadline_daa > self.job.deadline_exclusive_daa
                    || review.fee_finalization_daa >= self.job.quote.deadline
                    || review.original_deadline_ms <= profile.cycle_start(self.cycle_sequence).map_err(invalid)?
                {
                    return Err(invalid("review offer changes the adopted policy, prior parent, role budget or deadline"));
                }
            }
            _ => return Err(invalid("minimal review requires an explicit version-2 offer and profile")),
        }
        if self.profile != profile.id()
            || self.network != profile.network
            || [self.lease, self.source_anchor].contains(&Hash64::default())
            || self.job.class_id != profile.job_class
            || self.job.gc2.resource_envelope != profile.capacity_commitment
            || self.job.quote.quote_anchor != self.source_anchor
            || self.original_fee.payer_key.iter().all(|b| *b == 0)
            || self.original_fee.input.transaction_id == Hash64::default()
            || self.original_fee.maximum_fee == 0
            || self.original_fee.envelope.max_inputs != 1
            || self.original_fee.envelope.max_outputs != 1
            || self.original_fee.envelope.max_payload_bytes == 0
            || self.original_fee.envelope.max_payload_bytes > profile.max_payload_bytes
            || self.original_fee.input == self.job.quote.funding_bond.0
        {
            return Err(invalid("job offer differs from its finite profile or independent fee source"));
        }
        profile.cycle_start(self.cycle_sequence).map_err(invalid)?;
        Ok(())
    }
    pub fn message(&self) -> io::Result<Vec<u8>> {
        let body = borsh::to_vec(self)?;
        if body.len() > MAX_BODY_BYTES {
            return Err(invalid("job offer exceeds its fixed body limit"));
        }
        self.signature_domains()?;
        let tag = if self.version == 2 { REVIEW_TAG } else { TAG };
        let mut message = Vec::with_capacity(tag.len() + 4 + body.len());
        message.extend_from_slice(tag);
        message.extend_from_slice(&(body.len() as u32).to_le_bytes());
        message.extend_from_slice(&body);
        Ok(message)
    }
    pub fn payload(&self, signatures: [&[u8; MLDSA87_SIGNATURE_LEN]; 3]) -> io::Result<Vec<u8>> {
        let mut message = self.message()?;
        for proof in signatures {
            message.extend_from_slice(proof);
        }
        Ok(message)
    }
}

/// Verification uses the quote bond owner's key from the selected native
/// state. A peer-supplied funder key is never accepted as ownership evidence.
pub fn decode_and_verify(
    payload: &[u8],
    profile: &FastFinalProfileV1,
    quote_owner: impl FnOnce(&crate::palw_state_v2::PalwBondKeyV2) -> Option<[u8; MLDSA87_PUBKEY_LEN]>,
) -> io::Result<JobOfferV1> {
    use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
    let (tag, version) = if payload.starts_with(REVIEW_TAG) { (REVIEW_TAG, 2) } else { (TAG, 1) };
    let bytes = payload
        .strip_prefix(tag)
        .filter(|_| payload.len() <= MAX_PAYLOAD_BYTES)
        .ok_or_else(|| invalid("invalid job offer prefix or size"))?;
    let (size, rest) = bytes.split_first_chunk::<4>().ok_or_else(|| invalid("short job offer"))?;
    let len = u32::from_le_bytes(*size) as usize;
    if len == 0 || len > MAX_BODY_BYTES || rest.len() != len + 3 * MLDSA87_SIGNATURE_LEN {
        return Err(invalid("invalid job offer frame"));
    }
    let body: JobOfferV1 = borsh::from_slice(&rest[..len])?;
    if body.version != version {
        return Err(invalid("job offer tag and body version disagree"));
    }
    body.validate(profile)?;
    let funder = quote_owner(&body.job.quote.funding_bond).ok_or_else(|| invalid("job offer reward owner is unavailable"))?;
    let signed = &payload[..TAG.len() + 4 + len];
    let domains = body.signature_domains()?;
    for (i, (key, domain)) in [body.job.owner, funder, body.original_fee.payer_key].into_iter().zip(domains).enumerate() {
        let sig = rest[len + i * MLDSA87_SIGNATURE_LEN..len + (i + 1) * MLDSA87_SIGNATURE_LEN]
            .try_into()
            .map_err(|_| invalid("invalid job offer proof width"))?;
        ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(key), signed, domain, &MLDSA87Signature::new(sig))
            .map_err(|_| invalid("invalid job offer ML-DSA-87 consent"))?;
    }
    Ok(body)
}

crate::palw_native_resource_v1::native_struct!(DeferredAwardPolicy;from_daa,economic_depth,court_marker_period);
crate::palw_native_resource_v1::wire::wire_struct!(DeferredAwardPolicy;u64,u64,u8);
crate::palw_native_resource_v1::native_struct!(PostFinalPolicy;from_daa,notice_width_daa,miner_liability_sompi,panel_liability_sompi,max_reward_sompi,deferred_award);
crate::palw_native_resource_v1::wire::wire_struct!(PostFinalPolicy;u64,u64,u64,u64,u64,Option<DeferredAwardPolicy>);
crate::palw_native_resource_v1::native_struct!(StaticJobV1;economics,accepted_model,descriptor,source,beneficiary,model_root,class_id,tokenizer,job,policy,difficulty,accounting,owner,nonce,target,job_tokens,vocab,max_positions,decode_tokens,max_leaves,earliest_open_daa,latest_open_daa,deadline_exclusive_daa,quote,court,local,split,post_final,gc2);
crate::palw_native_resource_v1::wire::wire_struct!(StaticJobV1;Option<crate::palw_minimal_economics_v1::FrozenJobEconomicsV1>,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,[u8;MLDSA87_PUBKEY_LEN],[u8;32],[u8;33],u32,u32,u32,u32,u64,u64,u64,u64,Moe2PreDrawQuote,Policy,LocalEvidencePolicy,SplitFilingPolicy,PostFinalPolicy,RegistrationTerms);
crate::palw_native_resource_v1::native_struct!(OriginalFeeV1;payer_key,input,maximum_fee,envelope);
crate::palw_native_resource_v1::wire::wire_struct!(OriginalFeeV1;[u8;MLDSA87_PUBKEY_LEN],TransactionOutpoint,u64,NativeCarrierEnvelopeV22);
crate::palw_native_resource_v1::native_struct!(JobOfferV1;version,network,profile,lease,source_anchor,cycle_sequence,job,original_fee,review);
// The version-aware scanner is implemented alongside the unchanged V1 codec in wire.rs.

crate::palw_native_resource_v1::wire::wire_struct!(RegistrationTerms;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64);
