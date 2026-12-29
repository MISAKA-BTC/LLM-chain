//! Model-free reader for the existing private EXEC registration preimage.
//! Branch membership, tokenizer evaluation and mining admissibility are
//! checked by the owning protocol after reading the signed fields.
use crate::palw_model_market_v1::moe2::settlement::{Moe2ExecSlot, Moe2PreDrawQuote};
use crate::{Hash64, palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1};
use libcrux_ml_dsa::{
    ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey},
};
use sha3::{Digest, Sha3_512};
use std::collections::{BTreeMap, BTreeSet};

pub const REGISTRATION_DOMAIN: &[u8] = b"MISAKA/private/FOW1/input-owner/v2";
pub const QF1_LOCAL_CONTEXT_DOMAIN: &[u8] = b"MISAKA/private/FOW1/QF1-Q3-8B-A16-8K-v1/local-inference/context/v1";
pub const QF1_PRIVATE_PAID_CONTEXT_DOMAIN: &[u8] = b"MISAKA/private/FOW1/QF1-Q3-8B-A16-8K-v1/isolated-paid/v1";
pub const HEX64_PAID_CONTEXT_DOMAIN: &[u8] = b"MISAKA/PALW/FOW1/registered-hex64/paid/v1";
/// Signed EXEC registration policy for winner-only G14 intake.
pub const HEX64_COURT_CONTEXT_DOMAIN: &[u8] = b"MISAKA/PALW/FOW1/registered-hex64/paid/v3";
pub const HEX64_POST_FINAL_DOMAIN: &[u8] = b"MISAKA/PALW/FOW1/registered-hex64/paid/v4";
pub const HEX64_DEFERRED_AWARD_DOMAIN: &[u8] = b"MISAKA/PALW/FOW1/registered-hex64/paid/v5";

/// Additional signed bytes for the contract that separates award from spending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeferredAwardTerms {
    pub policy_digest: Hash64,
    pub last_award_daa: u64,
    pub economic_depth: u64,
}

impl DeferredAwardTerms {
    pub const WIRE_BYTES: usize = 64 + 8 + 8;

    pub fn from_policy(policy_digest: Hash64, post_final: PostFinalTerms, quote_deadline: u64, economic_depth: u64) -> Option<Self> {
        let last_award_daa = post_final.notice_until(post_final.last_final_daa)?.min(quote_deadline);
        if economic_depth == 0 || policy_digest == Hash64::default() || last_award_daa <= post_final.last_final_daa || last_award_daa == u64::MAX {
            return None;
        }
        Some(Self { policy_digest, last_award_daa, economic_depth })
    }

    pub fn last_award_at(self, post_final: PostFinalTerms, final_daa: u64) -> Option<u64> {
        let end = self.last_award_daa.min(post_final.notice_until(final_daa)?);
        (end > final_daa).then_some(end)
    }

    pub fn wire_bytes(self) -> [u8; Self::WIRE_BYTES] {
        let mut out = [0; Self::WIRE_BYTES];
        out[..64].copy_from_slice(self.policy_digest.as_byte_slice());
        out[64..72].copy_from_slice(&self.last_award_daa.to_be_bytes());
        out[72..].copy_from_slice(&self.economic_depth.to_be_bytes());
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct DeferredAwardPolicy {
    pub from_daa: u64,
    pub economic_depth: u64,
    pub court_marker_period: u8,
}

impl DeferredAwardPolicy {
    pub fn signed_terms(
        self, params: &crate::config::params::Params, close_daa: u64, clock: super::winner_clock::Policy,
        post_final: PostFinalTerms, quote_deadline: u64, original_capacity_id: Option<Hash64>,
    ) -> Result<DeferredAwardTerms, &'static str> {
        if close_daa < self.from_daa { return Err("deferred award before activation"); }
        let calendar = self.marker_calendar(params, clock)?;
        let local = params.palw_local_evidence_policy_at(close_daa).ok_or("missing shared Court evidence bounds")?;
        let split = params.palw_split_filing_policy_at(close_daa).ok_or("missing shared Court split bounds")?;
        let capacity = params.palw_winner_service_capacity_at(close_daa).ok_or("missing shared Court service capacity")?;
        let schedule_policy = params.palw_tb1_stage_capacity_policy().filter(|policy| policy.original_window && Some(policy.id()) == original_capacity_id);
        if schedule_policy.is_some() {
            super::winner_capacity::check_periodic_deadlines(clock, local, split, calendar.0, calendar.1)?;
            let stages = super::winner_capacity::PeriodicCourtStages::from_signed(clock, local, split, post_final)?;
            let first_hard = close_daa.checked_add(clock.hard).ok_or("Court hard deadline overflow")?;
            for phase in 0..calendar.0 {
                stages.placement((calendar.0, phase, calendar.1), first_hard)?;
            }
        }
        let policy = borsh::to_vec(&(self.from_daa, self.economic_depth, calendar, clock, local, split, capacity))
            .map_err(|_| "invalid deferred award policy encoding")?;
        let hash = match schedule_policy {
            Some(schedule) => Sha3_512::new().chain_update(b"MISAKA/PALW/deferred-award/policy/v2")
                .chain_update(schedule.id().as_byte_slice()),
            None => Sha3_512::new().chain_update(b"MISAKA/PALW/deferred-award/policy/v1"),
        };
        let digest = hash.chain_update(params.genesis.hash.as_byte_slice()).chain_update(policy).finalize().into();
        DeferredAwardTerms::from_policy(Hash64::from_bytes(digest), post_final, quote_deadline, self.economic_depth)
            .ok_or("no funded interval for a deferred award")
    }

    pub fn marker_calendar(
        self, params: &crate::config::params::Params, clock: super::winner_clock::Policy,
    ) -> Result<(u8, u64), &'static str> {
        // The signed Court clock identifies the prospective calendar. A close
        // after the fence must not reinterpret an earlier opening's old clock.
        let profile = params.isolated_gc2_profile();
        let prospective = profile.and_then(|p| p.capacity())
            .filter(|capacity| clock == capacity.rules.court)
            .map(|capacity| (capacity.period, capacity.width))
            .or_else(|| profile.and_then(|p| p.public_activation())
                .filter(|a| a.adoption_v2.is_some() && clock == a.rules.court)
                .map(|a| a.calendar()));
        let (period, width) = prospective.unwrap_or((self.court_marker_period, params.mergeset_size_limit_history().upper_bound()));
        check_marker_clock(params, clock, (period, width))?;
        Ok((period, width))
    }
}

pub(crate) fn check_marker_clock(
    params: &crate::config::params::Params, clock: super::winner_clock::Policy, (period, width): (u8, u64),
) -> Result<(), &'static str> {
    if !(2..=16).contains(&period) { return Err("invalid shared Court marker period"); }
    // A selected-chain DAA step cannot exceed the ordinary merge-set bound.
    // Round lane members are excluded from both the bound and the DAA score.
    if width != params.mergeset_size_limit_history().upper_bound() { return Err("Court marker width differs from native DAA bound"); }
    let span = width.checked_mul(u64::from(period)).filter(|span| *span > 0)
        .ok_or("Court marker cycle overflow")?;
    let delay = params.palw_qf1_supplier_attribution.map_or(0, |terms| terms.inclusion_delay_daa);
    if clock.daa_per_service_unit < span.checked_add(delay).ok_or("Court marker inclusion margin overflow")?
        || clock.inclusion < span || clock.filing < span || clock.notice < span
    {
        return Err("signed Court stages cannot fit their shared marker windows");
    }
    Ok(())
}

/// Validate the signed public Court grid at adoption, before a configuration
/// with permanently unreachable filing/decision windows can be installed.
pub(crate) fn check_public_court_calendar(
    params: &crate::config::params::Params, clock: super::winner_clock::Policy, grid: (u8, u64),
) -> Result<(), &'static str> {
    check_marker_clock(params, clock, grid)?;
    let local = params.palw_local_evidence_policy_at(clock.from_daa).ok_or("missing public Court evidence bounds")?;
    let split = params.palw_split_filing_policy_at(clock.from_daa).ok_or("missing public Court filing bounds")?;
    super::winner_capacity::check_periodic_deadlines(clock, local, split, grid.0, grid.1)
}

/// Network-adopted bounds for new paid registrations. Existing work retains its signed terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PostFinalPolicy {
    pub from_daa: u64,
    pub notice_width_daa: u64,
    pub miner_liability_sompi: u64,
    pub panel_liability_sompi: u64,
    pub max_reward_sompi: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_award: Option<DeferredAwardPolicy>,
}

impl PostFinalPolicy {
    pub fn terms(self, open: u64, clock: super::winner_clock::Policy, reward: u64) -> Result<PostFinalTerms, &'static str> {
        if open < self.from_daa || reward == 0 || reward > self.max_reward_sompi || self.notice_width_daa == 0
            || self.miner_liability_sompi == 0 || self.panel_liability_sompi == 0 {
            return Err("post-Final registration outside adopted funding or activation bounds");
        }
        // Even the earliest Original must reserve a full notice window for the latest Final.
        let final_window = clock.notice.checked_sub(self.notice_width_daa).filter(|width| *width > 0)
            .ok_or("no funded interval for G14 before the post-Final notice window")?;
        Ok(PostFinalTerms {
            last_final_daa: open.checked_add(final_window).ok_or("post-Final deadline overflow")?,
            notice_width_daa: self.notice_width_daa,
            miner_liability_sompi: self.miner_liability_sompi,
            panel_liability_sompi: self.panel_liability_sompi,
        })
    }
}

/// Per-registration bounds authenticated by both the owner and the quote consent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct PostFinalTerms {
    pub last_final_daa: u64,
    pub notice_width_daa: u64,
    pub miner_liability_sompi: u64,
    pub panel_liability_sompi: u64,
}

impl PostFinalTerms {
    pub const WIRE_BYTES: usize = 4 * 8;

    pub fn notice_until(self, final_daa: u64) -> Option<u64> {
        if final_daa > self.last_final_daa || self.notice_width_daa == 0 { return None; }
        final_daa.checked_add(self.notice_width_daa)
    }

    pub fn latest_adjudication_daa(self, clock: super::winner_clock::Policy) -> Option<u64> {
        let tail = clock.hard.checked_sub(clock.notice)?;
        self.notice_until(self.last_final_daa)?.checked_add(tail)
    }

    pub fn fits(self, open: u64, end: u64, funded_until: u64, clock: super::winner_clock::Policy) -> bool {
        if self.last_final_daa < open || self.last_final_daa >= end
            || self.miner_liability_sompi == 0 || self.panel_liability_sompi == 0 { return false; }
        // Reserve every promised service stage even for a notice filed on the last permitted DAA.
        self.latest_adjudication_daa(clock)
            .is_some_and(|hard| hard < u64::MAX && hard <= funded_until)
    }
}

pub const HEX64_TICKET_QUALIFIED_DOMAIN: &[u8] = b"MISAKA/PALW/FOW1/registered-hex64/paid/v2";
pub const QF1_BALLOT_CONTEXT_DOMAIN: &[u8] = b"MISAKA/private/FOW1/QF1-Q3-8B-A16-8K-v1/mining-intent/mad2/v1";
pub const TIR_CONTEXT_DOMAIN: &[u8] = b"MISAKA/private/FOW1/TIR-input/012-byte3/v2";
pub const SPLIT_FILING_TAG: &[u8; 8] = b"G14SPLT1";
pub const LOCAL_EVIDENCE_TAG: &[u8; 8] = b"G14LEVP1";
pub const MOE2_QUOTE_DOMAIN: &[u8] = b"MISAKA/private/FOW1/MOE2/pre-draw-quote/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecRegistrationProfile {
    TirByte3,
    PrivatePaidQf1 { accepted: Hash64, descriptor: Hash64, source: Hash64 },
    RegisteredPaidHex64 { accepted: Hash64, descriptor: Hash64, source: Hash64 },
    Qf1Local { descriptor: Hash64, source: Hash64 },
    Qf1BallotIntent { accepted: Hash64, descriptor: Hash64, source: Hash64 },
}

pub const QF1_MINING_INTENT_HOLD: &str = "QF1 mining intent remains on REVIEW_HOLD";

impl ExecRegistrationProfile {
    /// Classify the owner-signed input before checking its branch. The two
    /// identifiers still require the original schedule, model and checker.
    /// A signed quote alone cannot turn a local evaluation into paid work.
    pub fn paid_input(self) -> Result<(Hash64, Hash64), &'static str> {
        match self {
            Self::PrivatePaidQf1 { accepted, descriptor, .. }
            | Self::RegisteredPaidHex64 { accepted, descriptor, .. } => Ok((accepted, descriptor)),
            Self::Qf1BallotIntent { .. } => Err(QF1_MINING_INTENT_HOLD),
            Self::Qf1Local { .. } => Err("local QF1 inference cannot reserve a mining reward"),
            Self::TirByte3 => Err("TIR input has no admitted FOW1 mining profile"),
        }
    }
}

/// Immutable fields authenticated by the EXEC owner. The caller still
/// establishes the provenance of hashes, positions and registered model data.
pub struct ExecRegistration<'a> {
    pub key: [u8; 64],
    pub(super) context_bytes: usize,
    pub profile: ExecRegistrationProfile,
    pub court_v3: Option<&'a [u8]>,
    pub gc2_terms: Option<crate::palw_gc2::registration::RegistrationTerms>,
    pub fast_final: Option<crate::palw_fast_final600::CycleTermsV1>,
    pub ticket_qualified_panel: bool,
    pub post_final: Option<PostFinalTerms>,
    pub deferred_award: Option<DeferredAwardTerms>,
    pub split_filing_policy: Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy>,
    pub local_evidence_policy: Option<crate::palw_tb1::winner_capacity::LocalEvidencePolicy>,
    pub court_policy: Option<super::winner_clock::Policy>,
    pub preparation: Hash64,
    pub qualified_rounds: Hash64,
    pub registration_anchor: Hash64,
    pub candidate_set: Hash64,
    pub beneficiary: Hash64,
    pub model_root: Hash64,
    pub class_id: Hash64,
    pub tokenizer: Hash64,
    pub job: Hash64,
    pub policy: Hash64,
    pub difficulty: Hash64,
    pub accounting: Hash64,
    pub owner: &'a [u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
    pub nonce: [u8; 32],
    pub target: [u8; 33],
    pub job_tokens: u32,
    pub vocab: u32,
    pub max_positions: u32,
    pub decode_tokens: u32,
    pub max_leaves: u64,
    pub open_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub quote: Option<Moe2PreDrawQuote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecRegistrationError {
    Encoding,
    Terms,
    OwnerSignature,
    FundingReference,
    FunderKey,
    FunderSignature,
    Count,
    Context,
    Duplicate,
    InputSetRoot,
}

fn take<'a, const N: usize>(bytes: &mut &'a [u8]) -> Result<&'a [u8; N], ExecRegistrationError> {
    let (field, rest) = bytes.split_first_chunk::<N>().ok_or(ExecRegistrationError::Encoding)?;
    *bytes = rest;
    Ok(field)
}

/// Decode the strict big-endian threshold carried in a signed EXEC context.
pub fn exec_target_threshold(target: &[u8; 33]) -> Option<An1TargetThreshold257V1> {
    let [high, low @ ..] = target;
    match high {
        0 => Some(An1TargetThreshold257V1::BelowTwoPow256(*low)),
        1 if *low == [0; 32] => Some(An1TargetThreshold257V1::MaxTwoPow256),
        _ => None,
    }
}

impl<'a> ExecRegistration<'a> {
    /// Registration cutoff applies only to paid mining; other profiles have their own admission rules.
    pub(super) fn accepts_mining_policy(
        &self, winner_only: bool, post_final: Option<PostFinalPolicy>, expected_award: Option<DeferredAwardTerms>,
    ) -> bool {
        if self.deferred_award != expected_award { return false; }
        match self.profile {
            ExecRegistrationProfile::PrivatePaidQf1 { .. } => !winner_only,
            ExecRegistrationProfile::RegisteredPaidHex64 { .. } => {
                if self.ticket_qualified_panel != winner_only { return false; }
                match post_final {
                    None => self.post_final.is_none(),
                    Some(policy) => winner_only && self.court_policy.zip(self.quote).is_some_and(|(clock, quote)| {
                        policy.terms(self.open_daa, clock, quote.limits.max_reward).is_ok_and(|terms| self.post_final == Some(terms))
                    }),
                }
            },
            _ => true,
        }
    }

    /// Compare the canonical execution ticket to the threshold signed by the owner.
    pub fn ticket_qualifies(&self, ticket: &[u8; 32]) -> Result<bool, &'static str> {
        let target = exec_target_threshold(&self.target).ok_or("invalid private EXEC target")?;
        Ok(target.admits_ticket_be(ticket))
    }

    /// Parse signed-context terms without granting signature, reservation or model authority.
    pub fn inspect_context(bytes: &'a [u8]) -> Result<Self, ExecRegistrationError> {
        Self::decode(bytes, registration_key(bytes))
    }

    pub(super) fn decode(mut bytes: &'a [u8], key: [u8; 64]) -> Result<Self, ExecRegistrationError> {
        use ExecRegistrationError::{Encoding, Terms};
        let context_bytes = bytes.len();
        if let Some((base, signed)) = crate::palw_gc2::court_v3::registration::split(bytes).map_err(|_| Encoding)? {
            let mut row = Self::decode(base, key)?;
            if row.fast_final.is_some() || row.court_v3.is_some() || row.gc2_terms.is_none() { return Err(Terms); }
            row.court_v3 = Some(signed);
            row.context_bytes = context_bytes;
            return Ok(row);
        }
        if let Some((base, terms)) = crate::palw_fast_final600::registration::split_wrapper(bytes).map_err(|_| Encoding)? {
            let mut row = Self::decode(base, key)?;
            if row.court_v3.is_some() { return Err(Terms); }
            crate::palw_fast_final600::registration::check_inner(&row, terms).map_err(|_| Terms)?;
            row.fast_final = Some(terms);
            row.context_bytes = context_bytes;
            return Ok(row);
        }
        if let Some((base, terms)) = crate::palw_gc2::registration::split_wrapper(bytes).map_err(|_| Encoding)? {
            let mut row = Self::decode(base, key)?;
            if !matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } if descriptor == terms.model_descriptor) {
                return Err(Terms);
            }
            row.gc2_terms = Some(terms);
            row.context_bytes = context_bytes;
            return Ok(row);
        }
        let deferred_award_domain = bytes.starts_with(HEX64_DEFERRED_AWARD_DOMAIN);
        let post_final_domain = deferred_award_domain || bytes.starts_with(HEX64_POST_FINAL_DOMAIN);
        let timed = post_final_domain || bytes.starts_with(HEX64_COURT_CONTEXT_DOMAIN);
        let ticket_qualified_panel = timed || bytes.starts_with(HEX64_TICKET_QUALIFIED_DOMAIN);
        let profile = if let Some(rest) = bytes.strip_prefix(QF1_LOCAL_CONTEXT_DOMAIN) {
            bytes = rest;
            ExecRegistrationProfile::Qf1Local {
                descriptor: Hash64::from_bytes(*take(&mut bytes)?),
                source: Hash64::from_bytes(*take(&mut bytes)?),
            }
        } else if let Some(rest) = bytes.strip_prefix(QF1_PRIVATE_PAID_CONTEXT_DOMAIN) {
            bytes = rest;
            ExecRegistrationProfile::PrivatePaidQf1 {
                accepted: Hash64::from_bytes(*take(&mut bytes)?),
                descriptor: Hash64::from_bytes(*take(&mut bytes)?),
                source: Hash64::from_bytes(*take(&mut bytes)?),
            }
        } else if let Some(rest) = bytes.strip_prefix(HEX64_PAID_CONTEXT_DOMAIN).or_else(|| bytes.strip_prefix(HEX64_TICKET_QUALIFIED_DOMAIN)).or_else(|| bytes.strip_prefix(HEX64_COURT_CONTEXT_DOMAIN)).or_else(|| bytes.strip_prefix(HEX64_POST_FINAL_DOMAIN)).or_else(|| bytes.strip_prefix(HEX64_DEFERRED_AWARD_DOMAIN)) {
            bytes = rest;
            ExecRegistrationProfile::RegisteredPaidHex64 {
                accepted: Hash64::from_bytes(*take(&mut bytes)?),
                descriptor: Hash64::from_bytes(*take(&mut bytes)?),
                source: Hash64::from_bytes(*take(&mut bytes)?),
            }
        } else if let Some(rest) = bytes.strip_prefix(QF1_BALLOT_CONTEXT_DOMAIN) {
            bytes = rest;
            ExecRegistrationProfile::Qf1BallotIntent {
                accepted: Hash64::from_bytes(*take(&mut bytes)?),
                descriptor: Hash64::from_bytes(*take(&mut bytes)?),
                source: Hash64::from_bytes(*take(&mut bytes)?),
            }
        } else {
            bytes = bytes.strip_prefix(TIR_CONTEXT_DOMAIN).ok_or(Encoding)?;
            ExecRegistrationProfile::TirByte3
        };
        let mut hash = || take(&mut bytes).map(|value| Hash64::from_bytes(*value));
        let preparation = hash()?;
        let qualified_rounds = hash()?;
        let registration_anchor = hash()?;
        let candidate_set = hash()?;
        let beneficiary = hash()?;
        let model_root = hash()?;
        let class_id = hash()?;
        let tokenizer = hash()?;
        let job = hash()?;
        let policy = hash()?;
        let difficulty = hash()?;
        let accounting = hash()?;
        let owner = take(&mut bytes)?;
        let nonce = *take(&mut bytes)?;
        let target = *take::<33>(&mut bytes)?;
        let job_tokens = u32::from_be_bytes(*take(&mut bytes)?);
        let vocab = u32::from_be_bytes(*take(&mut bytes)?);
        let max_positions = u32::from_be_bytes(*take(&mut bytes)?);
        let decode_tokens = u32::from_be_bytes(*take(&mut bytes)?);
        let max_leaves = u64::from_be_bytes(*take(&mut bytes)?);
        let open_daa = u64::from_be_bytes(*take(&mut bytes)?);
        let deadline_exclusive_daa = u64::from_be_bytes(*take(&mut bytes)?);
        let court_policy = if timed {
            let terms = borsh::from_slice::<super::winner_clock::Policy>(take::<{super::winner_clock::POLICY_BYTES}>(&mut bytes)?).map_err(|_| Encoding)?;
            if !terms.valid() { return Err(Terms); }
            Some(terms)
        } else { None };
        let local_evidence_policy = if timed && bytes.starts_with(LOCAL_EVIDENCE_TAG) {
            bytes = &bytes[LOCAL_EVIDENCE_TAG.len()..];
            let policy = borsh::from_slice::<crate::palw_tb1::winner_capacity::LocalEvidencePolicy>(take::<24>(&mut bytes)?).map_err(|_| Encoding)?;
            if !policy.valid() { return Err(Terms); }
            Some(policy)
        } else { None };
        let split_filing_policy = if local_evidence_policy.is_some() && bytes.starts_with(SPLIT_FILING_TAG) {
            bytes = &bytes[SPLIT_FILING_TAG.len()..];
            let policy = borsh::from_slice::<crate::palw_tb1::winner_capacity::SplitFilingPolicy>(take::<{ crate::palw_tb1::winner_capacity::SplitFilingPolicy::WIRE_BYTES }>(&mut bytes)?).map_err(|_| Encoding)?;
            if !policy.valid() { return Err(Terms); }
            Some(policy)
        } else { None };
        let post_final = if post_final_domain {
            if split_filing_policy.is_none() { return Err(Terms); }
            Some(borsh::from_slice::<PostFinalTerms>(take::<{PostFinalTerms::WIRE_BYTES}>(&mut bytes)?).map_err(|_| Encoding)?)
        } else { None };
        let deferred_award = if deferred_award_domain {
            Some(DeferredAwardTerms {
                policy_digest: Hash64::from_bytes(*take(&mut bytes)?),
                last_award_daa: u64::from_be_bytes(*take(&mut bytes)?),
                economic_depth: u64::from_be_bytes(*take(&mut bytes)?),
            })
        } else {
            None
        };
        let quote = if bytes.is_empty() {
            None
        } else {
            let bytes = bytes.strip_prefix(MOE2_QUOTE_DOMAIN).ok_or(Encoding)?;
            let quote = borsh::from_slice::<Moe2PreDrawQuote>(bytes).map_err(|_| Encoding)?;
            if quote.model != class_id
                || quote.artifact_root != model_root
                || quote.deadline == u64::MAX
                || quote.deadline < quote.valid_from
                || quote.price_limits.max_output_slippage_bps > 10_000
                || quote.limits.min_out > quote.limits.max_purchase_units
            {
                return Err(Terms);
            }
            Some(quote)
        };
        if let Some(terms) = post_final {
            let deadline = quote.as_ref().ok_or(Terms)?.deadline;
            if !terms.fits(open_daa, deadline_exclusive_daa, deadline, court_policy.ok_or(Terms)?) {
                return Err(Terms);
            }
            if let Some(award) = deferred_award
                && DeferredAwardTerms::from_policy(award.policy_digest, terms, deadline, award.economic_depth) != Some(award)
            {
                return Err(Terms);
            }
        }
        if exec_target_threshold(&target).is_none()
            || vocab < 259
            || max_positions == 0
            || decode_tokens == 0
            || max_leaves == 0
            || open_daa >= deadline_exclusive_daa
        {
            return Err(Terms);
        }
        match profile {
            ExecRegistrationProfile::RegisteredPaidHex64 { .. } if quote.is_none() || job_tokens == 0 => return Err(Terms),
            ExecRegistrationProfile::TirByte3
                if job_tokens == 0
                    || job_tokens.checked_add(34).and_then(|n| n.checked_add(decode_tokens)).is_none_or(|n| n > max_positions) =>
            {
                return Err(Terms);
            }
            ExecRegistrationProfile::Qf1BallotIntent { .. } | ExecRegistrationProfile::PrivatePaidQf1 { .. } if quote.is_none() => return Err(Terms),
            ExecRegistrationProfile::Qf1Local { .. } | ExecRegistrationProfile::Qf1BallotIntent { .. } | ExecRegistrationProfile::PrivatePaidQf1 { .. }
                if vocab != crate::palw_qf1::VOCAB
                    || max_positions != crate::palw_qf1::CONTEXT
                    || decode_tokens > crate::palw_qf1::MAX_NEW =>
            {
                return Err(Terms);
            }
            _ => {}
        }
        Ok(Self {
            key,
            context_bytes,
            profile,
            gc2_terms: None,
            court_v3: None,
            fast_final: None,
            ticket_qualified_panel,
            post_final,
            deferred_award,
            court_policy,
            local_evidence_policy,
            split_filing_policy,
            preparation,
            qualified_rounds,
            registration_anchor,
            candidate_set,
            beneficiary,
            model_root,
            class_id,
            tokenizer,
            job,
            policy,
            difficulty,
            accounting,
            owner,
            nonce,
            target,
            job_tokens,
            vocab,
            max_positions,
            decode_tokens,
            max_leaves,
            open_daa,
            deadline_exclusive_daa,
            quote,
        })
    }

    /// Read exactly one preimage and authenticate it. Neither of the existing
    /// private context domains supplies authority for a mining reservation.
    pub fn verify(bytes: &'a [u8], signature: &MLDSA87Signature) -> Result<(Self, [u8; 64]), ExecRegistrationError> {
        let key = registration_key(bytes);
        let row = Self::decode(bytes, key)?;
        let domain = if row.fast_final.is_some() {
            crate::palw_fast_final600::registration::SIGNATURE_DOMAIN
        } else if row.gc2_terms.is_some() {
            crate::palw_gc2::registration::SIGNATURE_DOMAIN
        } else {
            REGISTRATION_DOMAIN
        };
        misaka_pq_auth::ml87::verify_portable(&MLDSA87VerificationKey::new(*row.owner), &key, domain, signature)
            .map_err(|_| ExecRegistrationError::OwnerSignature)?;
        Ok((row, key))
    }
}

pub fn registration_key(bytes: &[u8]) -> [u8; 64] {
    Sha3_512::new().chain_update(b"MISAKA/private/FOW1/reg-key/v1").chain_update(bytes).finalize().into()
}

/// Beneficiary commitment for an opt-in, bonded private FOW1 Final. The
/// owner signs this field inside the EXEC preimage before the beacon draw.
pub fn bonded_beneficiary(bond: &crate::palw_state_v2::PalwBondKeyV2, payout: Hash64) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new()
        .chain_update(b"MISAKA/private/FOW1/bonded-beneficiary/v1")
        .chain_update(crate::palw_kernel_route_v1::palw_kernel_bond_id_v1(bond))
        .chain_update(payout.as_bytes())
        .finalize().into())
}

pub const PRODUCER_CONSENT_DOMAIN: &[u8] = b"MISAKA/private/FOW1/producer-consent/v1";

pub fn producer_consent_message(chain: &[u8; 64], registration: &[u8; 64], slot: u64) -> [u8; 64] {
    Sha3_512::new().chain_update(PRODUCER_CONSENT_DOMAIN).chain_update(chain)
        .chain_update(registration).chain_update(slot.to_be_bytes()).finalize().into()
}

pub(super) const PRODUCER_TAG: &[u8; 8] = b"FOW1PR01";

/// Optional lifecycle payload in the admitted Original's own block.
pub fn producer_consent_payload(bond: &crate::palw_state_v2::PalwBondKeyV2, signature: &MLDSA87Signature) -> Vec<u8> {
    let mut payload = PRODUCER_TAG.to_vec();
    borsh::to_writer(&mut payload, bond).expect("fixed producer bond outpoint");
    payload.extend_from_slice(signature.as_ref());
    payload
}

/// Verify the unique Original producer consent against the selected bond and
/// registered beneficiary. Absence is explicit. A winner must require Some and
/// still check the bond's eligibility for new work at the candidate point.
pub fn original_producer(
    txs: &[crate::tx::Transaction],
    parent: &crate::palw_state_v2::PalwChainStateV2,
    beneficiary: Hash64,
    message: &[u8; 64],
) -> Result<Option<crate::palw_state_v2::PalwBondKeyV2>, &'static str> {
    use borsh::BorshDeserialize;
    use crate::palw_state_v2::PalwBondKeyV2;
    let mut found=None;
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE) {
        let payload=super::fast_court_consent::legacy_payload(&tx.payload)?;
        if let Some(wire)=payload.strip_prefix(PRODUCER_TAG) {
            if found.replace(wire).is_some() {return Err("duplicate FOW1 producer consent");}
        }
    }
    let Some(mut wire)=found else {return Ok(None)};
    let key = PalwBondKeyV2::deserialize(&mut wire).map_err(|_| "invalid FOW1 producer outpoint")?;
    let signature = MLDSA87Signature::new(wire.try_into().map_err(|_| "invalid FOW1 producer signature length")?);
    let bond = parent.bond(&key).ok_or("unknown FOW1 producer bond")?;
    if bonded_beneficiary(&key, bond.payout_payload) != beneficiary {
        return Err("FOW1 Original producer differs from registered beneficiary");
    }
    let public = MLDSA87VerificationKey::new(bond.pubkey.as_slice().try_into().map_err(|_| "invalid FOW1 producer key")?);
    misaka_pq_auth::ml87::verify_portable(&public, message, PRODUCER_CONSENT_DOMAIN, &signature).map_err(|_| "invalid FOW1 Original producer consent")?;
    Ok(Some(key))
}

pub fn verify_quote_consent(
    key: [u8; 64],
    slot: u64,
    funding_ref: [u8; 64],
    registered_funder: &[u8],
    signature: &MLDSA87Signature,
) -> Result<(), ExecRegistrationError> {
    let expected = Moe2ExecSlot::consent_ref(key, slot);
    if expected != funding_ref {
        return Err(ExecRegistrationError::FundingReference);
    }
    let funder = MLDSA87VerificationKey::new(registered_funder.try_into().map_err(|_| ExecRegistrationError::FunderKey)?);
    misaka_pq_auth::ml87::verify_portable(&funder, &expected, Moe2ExecSlot::CONSENT_DOMAIN, signature).map_err(|_| ExecRegistrationError::FunderSignature)
}

/// Commit to the complete verified allocation sequence in numerical slot order.
pub fn input_set_root(
    preparation: Hash64,
    qualified_rounds: [u8; 64],
    allocations: &BTreeMap<u64, ([u8; 64], [u8; 64])>,
) -> Result<[u8; 64], ExecRegistrationError> {
    let count = u32::try_from(allocations.len()).map_err(|_| ExecRegistrationError::Count)?;
    let mut h = Sha3_512::new()
        .chain_update(b"MISAKA/private/FOW1/exec-input-set/v2")
        .chain_update(qualified_rounds)
        .chain_update(preparation.as_bytes())
        .chain_update(count.to_be_bytes());
    for (&slot, (key, funding)) in allocations {
        h.update(slot.to_be_bytes());
        h.update(key);
        h.update(funding);
    }
    Ok(h.finalize().into())
}

/// Preimages supplied for an existing EXEC close commitment. A block reader
/// must bound the outer carrier before borrowing these fixed-format records.
pub struct SignedExecRegistration<'a> {
    pub context: &'a [u8],
    pub owner_signature: &'a MLDSA87Signature,
    pub slot: u64,
    pub funding_ref: [u8; 64],
    pub quote_consent: Option<&'a MLDSA87Signature>,
}

pub struct ExecInputSetBinding {
    pub preparation: Hash64,
    pub qualified_rounds: Hash64,
    pub consumer_set_root: [u8; 64],
}

impl ExecInputSetBinding {
    /// Reconstruct the committed set from signed preimages without consulting
    /// a model or the current tip. Obtain funder keys from the authenticated
    /// preparation state. Other branch, timing and eligibility rules still
    /// apply before the owning block fold can reserve any of these slots.
    pub fn verify<'a, 'state>(
        &self,
        witnesses: &[SignedExecRegistration<'a>],
        max_records: usize,
        mut funder_at_preparation: impl FnMut(&Moe2PreDrawQuote) -> Option<&'state [u8]>,
    ) -> Result<BTreeMap<u64, ExecRegistration<'a>>, ExecRegistrationError> {
        use ExecRegistrationError::*;
        if witnesses.len() > max_records {
            return Err(Count);
        }
        let mut rows = BTreeMap::new();
        let mut allocations = BTreeMap::new();
        let mut keys = BTreeSet::new();
        for witness in witnesses {
            let (row, key) = ExecRegistration::verify(witness.context, witness.owner_signature)?;
            if row.preparation != self.preparation || row.qualified_rounds != self.qualified_rounds {
                return Err(Context);
            }
            if !keys.insert(key) || allocations.insert(witness.slot, (key, witness.funding_ref)).is_some() {
                return Err(Duplicate);
            }
            match (&row.quote, witness.quote_consent) {
                (Some(quote), Some(consent)) => {
                    let funder = funder_at_preparation(quote).ok_or(FunderKey)?;
                    verify_quote_consent(key, witness.slot, witness.funding_ref, funder, consent)?;
                }
                (None, None) => {}
                _ => return Err(FundingReference),
            }
            rows.insert(witness.slot, row);
        }
        if input_set_root(self.preparation, self.qualified_rounds.as_bytes(), &allocations)? != self.consumer_set_root {
            return Err(InputSetRoot);
        }
        Ok(rows)
    }
}


#[cfg(all(test, feature = "private-integration-config"))]
mod capacity_calendar_tests {
    use super::*;

    #[test]
    fn signed_clock_keeps_old_calendar_and_requires_eighty_daa_for_the_new_one() {
        let (profile, capacity) = crate::palw_gc2::capacity_v1::fixture();
        let mut params = crate::config::params::DEVNET_PARAMS;
        params.blockrate.mergeset_size_limit = 10;
        params.palw_dag_width_schedule_v1 = None;
        params.palw_qf1_supplier_attribution = None;
        params.isolated_gc2 = Some(profile);
        let award = DeferredAwardPolicy { from_daa: 1, economic_depth: 2, court_marker_period: 4 };
        let mut old = capacity.rules.court;
        old.from_daa = 1;
        old.daa_per_service_unit = 41;
        old.inclusion = 40;
        let before = award.marker_calendar(&params, old).unwrap();
        assert_eq!(before, (4, 10));
        params.isolated_gc2 = Some(profile.with_capacity(capacity).unwrap());
        assert_eq!(award.marker_calendar(&params, old).unwrap(), before);
        assert_eq!(award.marker_calendar(&params, capacity.rules.court).unwrap(), (8, 10));
        assert_eq!(capacity.rules.court.inclusion, 80);
        let eight = DeferredAwardPolicy { court_marker_period: 8, ..award };
        assert!(eight.marker_calendar(&params, old).is_err());
        params.blockrate.mergeset_size_limit = 11;
        assert!(award.marker_calendar(&params, capacity.rules.court).is_err());
    }
}
