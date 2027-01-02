//! Prospective PLAN2 envelope and its native admission opening.
//! Legacy PLAN1 bytes and pending values keep their original interpretation.
use super::{DealerPlan, SLOT_USE, TERMINAL_RECEIPT, digest, invalid, key};
use crate::{
    Hash64,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_native_resource_v1::{
        NativeDecodeErrorV1, NativeRetainedV1, preflight_native_value_v1, retain_native_value_decode_classified_v1,
    },
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2,
        gc2_shared_calendar::{PENDING_FUNDING, PendingFunding},
        qf1_terminal_court::TABLE,
    },
    palw_tb1::publication::gc2::freeze_consent::FREEZE_CONSENT_VERSION,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use std::io;

pub const EVENT_VERSION: u16 = 6;
pub const TAG_V6: &[u8; 8] = b"GC2PLAN6";
pub const SIGNATURE_DOMAIN_V6: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-consent/v6";
const PACKET_DOMAIN_V6: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-packet/v6";

pub const fn uses_selected_funding(version: u16) -> bool {
    matches!(version, SELECTED_VERSION | EVENT_VERSION)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignedAssignment {
    pub version: u16,
    pub commitment: Hash64,
}

impl SignedAssignment {
    pub fn domain(self) -> io::Result<&'static [u8]> {
        if self.commitment == Hash64::default() {
            return Err(invalid("empty GC2 allocation commitment"));
        }
        match self.version {
            SELECTED_VERSION => Ok(SIGNATURE_DOMAIN_V4),
            EVENT_VERSION => Ok(SIGNATURE_DOMAIN_V6),
            _ => Err(invalid("unsupported GC2 allocation version")),
        }
    }
}

pub fn selected_packet_version(packet: &[u8]) -> Option<u16> {
    if packet.starts_with(TAG_V4) {
        Some(SELECTED_VERSION)
    } else if packet.starts_with(TAG_V6) {
        Some(EVENT_VERSION)
    } else {
        None
    }
}

pub const TAG_V4: &[u8; 8] = b"GC2PLAN4";
pub const SELECTED_VERSION: u16 = 4;
pub const SIGNATURE_DOMAIN_V4: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-consent/v4";
pub const PACKET_DOMAIN_V4: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-packet/v4";

pub const fn uses_conditional_funding(version: u16) -> bool {
    version == CONDITIONAL_VERSION || uses_selected_funding(version)
}

pub const TAG_V3: &[u8; 8] = b"GC2PLAN3";
pub const CONDITIONAL_VERSION: u16 = 3;
pub const SIGNATURE_DOMAIN_V3: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-consent/v3";
pub const PACKET_DOMAIN_V3: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-packet/v3";
pub fn packet_domain(packet: &[u8]) -> &'static [u8] {
    if packet.starts_with(TAG_V6) {
        PACKET_DOMAIN_V6
    } else if packet.starts_with(TAG_V4) {
        PACKET_DOMAIN_V4
    } else if packet.starts_with(TAG_V3) {
        PACKET_DOMAIN_V3
    } else {
        PACKET_DOMAIN_V2
    }
}
pub const TAG_V2: &[u8; 8] = b"GC2PLAN2";
pub const SIGNATURE_DOMAIN_V2: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-consent/v2";
pub const PACKET_DOMAIN_V2: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-packet/v2";
pub(in crate::palw_state_v2) const SLOT_USE_V2: &[u8] = b"gc2/native-dealer-plan-used/v2/";
pub(in crate::palw_state_v2) const AUTHORIZATION_KEY: &[u8] = b"gc2/dealer-plan-authorization/v2/";
pub const PLAN_BODY_FIXED_BYTES: usize = 25_452;
pub const PLAN_V1_FIXED_BYTES: usize = 8 + PLAN_BODY_FIXED_BYTES + 5 * MLDSA87_SIGNATURE_LEN;
pub const PLAN_V2_FIXED_BYTES: usize = PLAN_V1_FIXED_BYTES + 66;
pub const PLAN_V4_FIXED_BYTES: usize = PLAN_V2_FIXED_BYTES + 64;
const FEE_COUNT_IN_PLAN: usize = 22_144;
const PENDING_FIXED_BYTES: usize = 22_148;
const OUTPOINT_BYTES: usize = 68;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PlanAuthorizationV2 {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub reservation: Hash64,
    pub grant: Hash64,
    pub transaction: Hash64,
    pub accepted_block: Hash64,
    pub accepted_daa: u64,
    pub packet_commitment: Hash64,
}
impl PlanAuthorizationV2 {
    pub const WIRE_BYTES: usize = 2 + 6 * 64 + 8;
    // New evidence is charged against the existing stock; no policy cap grows.
    // The v2 slot index replaces the equally sized v1 index rather than adding one.
    pub const RETAINED_BYTES: u64 = (1 + AUTHORIZATION_KEY.len() + 64 + Self::WIRE_BYTES) as u64;
    pub fn validate(&self) -> io::Result<()> {
        if (self.version != FREEZE_CONSENT_VERSION && !uses_conditional_funding(self.version))
            || self.accepted_daa == u64::MAX
            || [self.protocol_profile, self.reservation, self.grant, self.transaction, self.accepted_block, self.packet_commitment]
                .contains(&Hash64::default())
        {
            return Err(invalid("invalid PLAN2 native authorization opening"));
        }
        Ok(())
    }
    pub(super) fn from_accepted(
        profile: Hash64,
        plan: &DealerPlan,
        transaction: Hash64,
        point: &PalwBlockContextV2,
        packet: &[u8],
    ) -> io::Result<Self> {
        let opening = Self {
            version: selected_packet_version(packet)
                .unwrap_or_else(|| if packet.starts_with(TAG_V3) { CONDITIONAL_VERSION } else { FREEZE_CONSENT_VERSION }),
            protocol_profile: profile,
            reservation: plan.terms.reservation,
            grant: plan.terms.grant,
            transaction,
            accepted_block: point.block,
            accepted_daa: point.daa_score,
            packet_commitment: digest(packet_domain(packet), &packet)?,
        };
        opening.validate()?;
        Ok(opening)
    }
}

pub fn is_plan_payload(packet: &[u8]) -> bool {
    packet.starts_with(super::TAG)
        || packet.starts_with(TAG_V2)
        || packet.starts_with(TAG_V3)
        || selected_packet_version(packet).is_some()
}

/// Static necessary bounds for a newly signed PLAN2. The ordinary native
/// calendar still checks the original stage fee total and complete carrier
/// Mass/I/O/transport envelope; this never expands that signed envelope.
pub fn check_publication_capacity(policy: &super::super::gc2_dealer_funding::FundingPolicy) -> io::Result<()> {
    policy.check_freeze_consent_capacity()?;
    let minimum = super::super::gc2_dealer_publication::carrier::CERTIFICATE_REFERENCE_BYTES as u64;
    if policy.stage[6].envelope.max_payload_bytes < minimum {
        return Err(invalid("new PLAN2 certificate reference does not fit the original stage-6 envelope"));
    }
    Ok(())
}

pub(super) struct ParsedPlan<'a> {
    pub profile: Option<Hash64>,
    pub conditional: bool,
    pub assignment: Option<SignedAssignment>,
    pub plan: NativeRetainedV1<DealerPlan>,
    pub signatures: &'a [u8],
}
fn pending(reason: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}
fn decode_error(why: NativeDecodeErrorV1<io::Error>) -> io::Error {
    match why {
        NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    }
}

/// Exact extent and the only dynamic count are checked before allocating a Vec.
/// Check the original descriptor, count, assignment, and all signature
/// extents without materializing a DealerPlan or its funding input list.
pub(crate) fn authorization_shape(packet: &[u8]) -> io::Result<(usize, Option<Hash64>, bool, Option<SignedAssignment>)> {
    let selected_version = selected_packet_version(packet);
    let selected = selected_version.is_some();
    let conditional = selected || packet.starts_with(TAG_V3);
    let version = selected_version.unwrap_or(if conditional { CONDITIONAL_VERSION } else { FREEZE_CONSENT_VERSION });
    let (start, fixed, profile, assignment) = if conditional || packet.starts_with(TAG_V2) {
        let start = if selected { 138 } else { 74 };
        if packet.len() < start {
            return Err(invalid("short versioned dealer plan envelope"));
        }
        let profile = Hash64::from_bytes(packet[8..72].try_into().unwrap());
        if profile == Hash64::default() || u16::from_le_bytes(packet[72..74].try_into().unwrap()) != version {
            return Err(invalid("unknown dealer plan profile or version"));
        }
        let assignment = selected_version
            .map(|version| SignedAssignment { version, commitment: Hash64::from_bytes(packet[74..138].try_into().unwrap()) });
        if let Some(binding) = assignment {
            binding.domain()?;
        }
        (start, if selected { PLAN_V4_FIXED_BYTES } else { PLAN_V2_FIXED_BYTES }, Some(profile), assignment)
    } else if packet.starts_with(super::TAG) {
        (8, PLAN_V1_FIXED_BYTES, None, None)
    } else {
        return Err(invalid("unknown GC2 dealer plan envelope"));
    };
    if packet.len() < fixed + OUTPOINT_BYTES || packet.len() > fixed + 64 * OUTPOINT_BYTES {
        return Err(invalid("GC2 dealer plan extent exceeds its original input bound"));
    }
    let count_at = start + FEE_COUNT_IN_PLAN;
    let count = u32::from_le_bytes(packet[count_at..count_at + 4].try_into().unwrap()) as usize;
    if !(1..=64).contains(&count) || packet.len() != fixed + count * OUTPOINT_BYTES {
        return Err(invalid("GC2 dealer plan dynamic count or exact extent differs"));
    }
    let end = packet.len() - 5 * MLDSA87_SIGNATURE_LEN;
    let raw = &packet[start..end];
    preflight_native_value_v1::<DealerPlan>(raw, raw.len() as u64)?;
    Ok((start, profile, conditional, assignment))
}

/// The returned owner keeps the decode reservation through admission/recovery.
pub(super) fn parse(packet: &[u8]) -> io::Result<ParsedPlan<'_>> {
    let (start, profile, conditional, assignment) = authorization_shape(packet)?;
    let end = packet.len() - 5 * MLDSA87_SIGNATURE_LEN;
    let raw = &packet[start..end];
    let plan = retain_native_value_decode_classified_v1(raw, || borsh::from_slice(raw)).map_err(decode_error)?;
    Ok(ParsedPlan { profile, conditional, assignment, plan, signatures: &packet[end..] })
}

/// Reconstruct the PLAN4 payment identity even when restoring a selected reservation.
pub(in crate::palw_state_v2) fn selected_fee_budget_at(
    version: u16,
    base: Hash64,
    origin: Hash64,
    assignment: Hash64,
) -> io::Result<Hash64> {
    if [base, origin, assignment].contains(&Hash64::default()) {
        return Err(invalid("PLAN4 service budget lacks its original base, selected parent or assignment"));
    }
    let domain: &[u8] = match version {
        SELECTED_VERSION => b"MISAKA/PALW/GC2/TB1/dealer-service-budget/v4",
        EVENT_VERSION => b"MISAKA/PALW/GC2/TB1/dealer-service-budget/v6",
        _ => return Err(invalid("unsupported selected service budget version")),
    };
    digest(domain, &(base, origin, assignment))
}

impl DealerPlan {
    pub fn fee_budget(&self, conditional: bool) -> io::Result<Hash64> {
        if !conditional {
            return self.payment_budget_id();
        }
        digest(
            b"MISAKA/PALW/GC2/TB1/dealer-service-budget/v3",
            &(self.funding.grant.round.genesis, self.funding.grant.round.slot, &self.funding.fee_inputs, self.sponsor),
        )
    }
    pub fn fee_budget_for_assignment(&self, conditional: bool, assignment: Option<SignedAssignment>) -> io::Result<Hash64> {
        let Some(assignment) = assignment else {
            return self.fee_budget(conditional);
        };
        if !conditional {
            return Err(invalid("a selected allocation requires PLAN4"));
        }
        selected_fee_budget_at(assignment.version, self.fee_budget(true)?, self.terms.parent, assignment.commitment)
    }

    pub fn message_for_assignment(
        &self,
        profile: Hash64,
        conditional: bool,
        assignment: Option<SignedAssignment>,
    ) -> io::Result<Hash64> {
        let Some(commitment) = assignment else {
            return self.publication_message(profile, conditional);
        };
        let budget = self.fee_budget_for_assignment(conditional, assignment)?;
        if profile == Hash64::default() || self.terms.payment_budget != budget || self.funding.payment_budget != budget {
            return Err(invalid("PLAN4 profile or assignment-bound service budget differs"));
        }
        digest(commitment.domain()?, &(profile, commitment.version, commitment.commitment, self))
    }

    pub fn publication_message(&self, profile: Hash64, conditional: bool) -> io::Result<Hash64> {
        if !conditional {
            return self.message_v2(profile);
        }
        if profile == Hash64::default() {
            return Err(invalid("missing PLAN3 full profile"));
        }
        digest(SIGNATURE_DOMAIN_V3, &(profile, CONDITIONAL_VERSION, self))
    }
    pub fn message_v2(&self, profile: Hash64) -> io::Result<Hash64> {
        if profile == Hash64::default() {
            return Err(invalid("missing PLAN2 full profile"));
        }
        digest(SIGNATURE_DOMAIN_V2, &(profile, FREEZE_CONSENT_VERSION, self))
    }
    pub fn encode_plan_v2(&self, profile: Hash64, signatures: [&[u8; MLDSA87_SIGNATURE_LEN]; 5]) -> io::Result<Vec<u8>> {
        self.encode_publication_plan(profile, false, signatures)
    }
    pub fn encode_publication_plan(
        &self,
        profile: Hash64,
        conditional: bool,
        signatures: [&[u8; MLDSA87_SIGNATURE_LEN]; 5],
    ) -> io::Result<Vec<u8>> {
        self.encode_assignment_plan(profile, conditional, None, signatures)
    }
    pub fn encode_assignment_plan(
        &self,
        profile: Hash64,
        conditional: bool,
        assignment: Option<SignedAssignment>,
        signatures: [&[u8; MLDSA87_SIGNATURE_LEN]; 5],
    ) -> io::Result<Vec<u8>> {
        if profile == Hash64::default() || !(1..=64).contains(&self.funding.fee_inputs.len()) {
            return Err(invalid("invalid PLAN2 envelope inputs"));
        }
        let (tag, version, fixed) = if let Some(binding) = assignment {
            self.message_for_assignment(profile, conditional, assignment)?;
            (if binding.version == EVENT_VERSION { TAG_V6 } else { TAG_V4 }, binding.version, PLAN_V4_FIXED_BYTES)
        } else if conditional {
            (TAG_V3, CONDITIONAL_VERSION, PLAN_V2_FIXED_BYTES)
        } else {
            (TAG_V2, FREEZE_CONSENT_VERSION, PLAN_V2_FIXED_BYTES)
        };
        let expected = fixed + OUTPOINT_BYTES * self.funding.fee_inputs.len();
        let mut packet = Vec::new();
        packet.try_reserve_exact(expected).map_err(|_| pending("PLAN2 packet allocation unavailable"))?;
        packet.extend_from_slice(tag);
        packet.extend_from_slice(profile.as_byte_slice());
        packet.extend_from_slice(&version.to_le_bytes());
        if let Some(commitment) = assignment {
            packet.extend_from_slice(commitment.commitment.as_byte_slice());
        }
        BorshSerialize::serialize(self, &mut packet)?;
        for signature in signatures {
            packet.extend_from_slice(signature);
        }
        if packet.len() != expected {
            return Err(invalid("PLAN2 schema no longer matches its fixed native extent"));
        }
        Ok(packet)
    }
}

#[cfg(test)]
pub(super) fn verify_signatures(plan: &DealerPlan, profile: Option<Hash64>, signatures: &[u8]) -> io::Result<()> {
    verify_publication_signatures(plan, profile, false, signatures)
}
#[cfg(test)]
pub(super) fn verify_publication_signatures(
    plan: &DealerPlan,
    profile: Option<Hash64>,
    conditional: bool,
    signatures: &[u8],
) -> io::Result<()> {
    verify_assignment_signatures(plan, profile, conditional, None, signatures)
}

pub(super) fn verify_assignment_signatures(
    plan: &DealerPlan,
    profile: Option<Hash64>,
    conditional: bool,
    assignment: Option<SignedAssignment>,
    mut signatures: &[u8],
) -> io::Result<()> {
    if signatures.len() != 5 * MLDSA87_SIGNATURE_LEN {
        return Err(invalid("GC2 plan requires exactly five approvals"));
    }
    let (message, domain) = match (profile, assignment) {
        (Some(profile), Some(binding)) => (plan.message_for_assignment(profile, conditional, assignment)?, binding.domain()?),
        (Some(profile), None) => {
            (plan.publication_message(profile, conditional)?, if conditional { SIGNATURE_DOMAIN_V3 } else { SIGNATURE_DOMAIN_V2 })
        }
        (None, None) => (plan.message()?, super::SIGNATURE_DOMAIN),
        (None, Some(_)) => return Err(invalid("PLAN4 consent requires the complete profile")),
    };
    let sponsor = MLDSA87VerificationKey::new(plan.sponsor);
    let dealers = plan.funding.grant.holder_verification_keys();
    for key in dealers.iter().chain(std::iter::once(&sponsor)) {
        let (signature, rest) =
            signatures.split_first_chunk::<MLDSA87_SIGNATURE_LEN>().ok_or_else(|| invalid("short GC2 plan approval"))?;
        signatures = rest;
        misaka_pq_auth::ml87::verify_portable(key, message.as_byte_slice(), domain, &MLDSA87Signature::new(*signature))
            .map_err(|_| invalid("invalid GC2 dealer or sponsor plan approval"))?;
    }
    Ok(())
}

fn fixed_hash(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid("invalid GC2 plan index width"))?))
}
pub(in crate::palw_state_v2) fn slot_reservation(route: &PalwKernelRouteStateV1, slot: Hash64) -> io::Result<Option<(Hash64, bool)>> {
    let old = route.aux.get(&(TABLE, key(SLOT_USE, slot))).map(|raw| fixed_hash(raw)).transpose()?;
    let new = route.aux.get(&(TABLE, key(SLOT_USE_V2, slot))).map(|raw| fixed_hash(raw)).transpose()?;
    match (old, new) {
        (Some(_), Some(_)) => Err(invalid("GC2 slot has conflicting PLAN1 and PLAN2 ownership")),
        (Some(id), None) if id != Hash64::default() => Ok(Some((id, false))),
        (None, Some(id)) if id != Hash64::default() => Ok(Some((id, true))),
        (None, None) => Ok(None),
        _ => Err(invalid("GC2 plan index has zero reservation")),
    }
}
pub(in crate::palw_state_v2) fn read_pending(
    route: &PalwKernelRouteStateV1,
    reservation: Hash64,
) -> io::Result<Option<NativeRetainedV1<PendingFunding>>> {
    let Some(raw) = route.aux.get(&(TABLE, key(PENDING_FUNDING, reservation))) else { return Ok(None) };
    if raw.len() < PENDING_FIXED_BYTES + OUTPOINT_BYTES || raw.len() > PENDING_FIXED_BYTES + 64 * OUTPOINT_BYTES {
        return Err(invalid("GC2 pending plan exceeds its original input extent"));
    }
    let count = u32::from_le_bytes(raw[FEE_COUNT_IN_PLAN..FEE_COUNT_IN_PLAN + 4].try_into().unwrap()) as usize;
    if !(1..=64).contains(&count) || raw.len() != PENDING_FIXED_BYTES + count * OUTPOINT_BYTES {
        return Err(invalid("GC2 pending plan count differs from its exact extent"));
    }
    preflight_native_value_v1::<PendingFunding>(raw.as_slice(), raw.len() as u64)?;
    retain_native_value_decode_classified_v1(raw, || borsh::from_slice(raw)).map(Some).map_err(decode_error)
}

/// Check the stored format link. This is still data, not a signing capability.
pub(in crate::palw_state_v2) fn opening(
    route: &PalwKernelRouteStateV1,
    pending: &PendingFunding,
) -> io::Result<Option<PlanAuthorizationV2>> {
    let reservation = pending.grant.reserved_capacity;
    let raw = route.aux.get(&(TABLE, key(AUTHORIZATION_KEY, reservation)));
    // A legacy pending value does not acquire a new index requirement.
    // Either prospective marker is sufficient to prohibit legacy fallback.
    if !route.aux.contains_key(&(TABLE, key(SLOT_USE_V2, pending.grant.round.slot))) {
        if raw.is_some() {
            return Err(invalid("PLAN2 authorization has lost its prospective slot"));
        }
        return Ok(None);
    }
    if slot_reservation(route, pending.grant.round.slot)? != Some((reservation, true)) {
        return Err(invalid("PLAN2 slot changes original reservation or conflicts with PLAN1"));
    }
    let raw = raw.ok_or_else(|| invalid("PLAN2 opening is missing; legacy fallback is forbidden"))?;
    if raw.len() != PlanAuthorizationV2::WIRE_BYTES {
        return Err(invalid("PLAN2 opening has invalid fixed width"));
    }
    let authorization: PlanAuthorizationV2 = borsh::from_slice(raw)?;
    authorization.validate()?;
    let profile = crate::palw_state_v2::gc2_protocol_profile::read(route)?
        .ok_or_else(|| invalid("PLAN2 has no retained full protocol profile"))?;
    if authorization.protocol_profile != profile.id()?
        || authorization.accepted_daa < profile.manifest.activation_daa
        || authorization.accepted_daa >= pending.grant.round.release_from_daa
        || authorization.reservation != reservation
        || authorization.grant != pending.grant.round.authorization
    {
        return Err(invalid("PLAN2 opening differs from its original pending assignment"));
    }
    Ok(Some(authorization))
}

impl PalwChainStateV2 {
    /// Resolve only prospective source pins. Older contracts retain their
    /// original acceptance-parent check even when carried in a DEAL2 envelope.
    pub fn gc2_admission_source_parent(&self, packet: &[u8]) -> io::Result<Option<Hash64>> {
        if packet.starts_with(TAG_V3) || selected_packet_version(packet).is_some() {
            return Ok(Some(parse(packet)?.plan.terms.parent));
        }
        if !packet.starts_with(super::super::gc2_dealer_funding::TAG_V2) {
            return Ok(None);
        }
        let terms = super::super::gc2_dealer_funding::FundingTerms::from_payload(packet)?;
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(pending) = read_pending(route, terms.reservation)? else { return Ok(None) };
        Ok(opening(route, &pending)?.filter(|p| uses_conditional_funding(p.version)).map(|_| terms.parent))
    }

    /// Reopen the paid original conditional PLAN3 before inviting DEAL2 consents.
    pub fn gc2_pending_deal_plan3(&self, plan: &DealerPlan, profile: Hash64) -> io::Result<PlanAuthorizationV2> {
        self.gc2_pending_deal_plan(plan, profile, None)
    }

    pub fn gc2_pending_deal_plan(
        &self,
        plan: &DealerPlan,
        profile: Hash64,
        assignment: Option<SignedAssignment>,
    ) -> io::Result<PlanAuthorizationV2> {
        let version = assignment.map_or(CONDITIONAL_VERSION, |binding| binding.version);
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("GC2 pending original state is unavailable"))?;
        let terms = &plan.terms;
        let pending = read_pending(route, terms.reservation)?.ok_or_else(|| invalid("GC2 original PLAN3 has not been accepted"))?;
        let authorization = opening(route, &pending)?
            .filter(|a| a.version == version && a.protocol_profile == profile)
            .ok_or_else(|| invalid("GC2 pending original has a different version or profile"))?;
        if let Some(commitment) = assignment {
            let selected = super::selected_slots::read(route, terms.reservation)?
                .ok_or_else(|| invalid("pending PLAN4 lacks its selected allocation"))?;
            if selected.version != commitment.version
                || selected.origin != terms.parent
                || selected.commitment()? != commitment.commitment
            {
                return Err(invalid("DEAL2 changes the original PLAN4 anchor or allocation"));
            }
        }
        let booking =
            super::conditional::read(route, terms.reservation)?.ok_or_else(|| invalid("GC2 original conditional booking missing"))?;
        let slot = pending.grant.round.slot;
        if *pending != plan.funding
            || terms.reservation != terms.reservation_id(pending.grant.round.genesis, slot)?
            || terms.grant != authorization.grant
            || terms.payment_budget != pending.payment_budget
            || terms.payment_budget != plan.fee_budget_for_assignment(true, assignment)?
            || terms.capacity_policy != pending.policy.id()?
            || terms.until_daa != pending.until_daa
            || booking.sponsor() != kaspa_hashes::blake2b_512_address_payload(&plan.sponsor)
            || self.gc2_dealer_freeze_authorization(terms.reservation)?.is_some()
        {
            return Err(invalid("GC2 DEAL2 changes its accepted original or is already funded"));
        }
        Ok(authorization)
    }
}

/// New authority checks are conditional on the new format markers. The
/// ordinary legacy calendar remains the owner of its original pending check.
pub(in crate::palw_state_v2) fn opening_for_funding(
    route: &PalwKernelRouteStateV1,
    grant: &crate::palw_state_v2::gc2_dealer_reader::DealerGrant,
) -> io::Result<Option<PlanAuthorizationV2>> {
    let reservation = grant.reserved_capacity;
    if !route.aux.contains_key(&(TABLE, key(SLOT_USE_V2, grant.round.slot)))
        && !route.aux.contains_key(&(TABLE, key(AUTHORIZATION_KEY, reservation)))
    {
        return Ok(None);
    }
    let pending = read_pending(route, reservation)?.ok_or_else(|| invalid("PLAN2 original pending plan is unavailable"))?;
    if pending.grant != *grant {
        return Err(invalid("PLAN2 pending grant differs from the original funding"));
    }
    opening(route, &pending)?.map(Some).ok_or_else(|| invalid("PLAN2 marker cannot fall back to legacy funding"))
}

/// Count physically retained prospective openings that have not yet moved
/// into a FundingRecord's stock. A clock cutoff alone never retires this data.
/// The current candidate excludes only its own pending opening: its complete
/// reservation quote charges those same bytes once at admission/funding.
pub(in crate::palw_state_v2) fn unfunded_authorization_stock(
    route: &PalwKernelRouteStateV1,
    exclude_pending: Option<Hash64>,
) -> io::Result<u64> {
    // Reuse the bounded prospective-row owner. This returns immediately for
    // legacy-only state and preserves its historical index interpretation.
    validate_snapshot(route)?;
    let mut stock = 0u64;
    for ((_, index), _) in route
        .aux
        .range((TABLE, AUTHORIZATION_KEY.to_vec())..)
        .take_while(|((table, index), _)| *table == TABLE && index.starts_with(AUTHORIZATION_KEY))
    {
        let reservation = fixed_hash(&index[AUTHORIZATION_KEY.len()..])?;
        if Some(reservation) == exclude_pending
            || route.aux.contains_key(&(TABLE, key(super::super::gc2_dealer_funding::FUNDING_KEY, reservation)))
        {
            continue;
        }
        stock = stock
            .checked_add(PlanAuthorizationV2::RETAINED_BYTES)
            .ok_or_else(|| invalid("GC2 pending PLAN2 retained stock overflows"))?;
    }
    Ok(stock)
}

pub(in crate::palw_state_v2) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    super::selected_slots::validate_snapshot(route)?;
    let has_new_rows =
        [SLOT_USE_V2, AUTHORIZATION_KEY, super::conditional::PREFIX, super::shared_units::PREFIX].into_iter().any(|prefix| {
            route
                .aux
                .range((TABLE, prefix.to_vec())..)
                .next()
                .is_some_and(|((table, index), _)| *table == TABLE && index.starts_with(prefix))
        });
    if !has_new_rows {
        return Ok(());
    }
    let profile = crate::palw_state_v2::gc2_protocol_profile::read(route)?
        .ok_or_else(|| invalid("PLAN2 snapshot lacks its full protocol profile"))?;
    let limit = profile.manifest.dealer.max_trials as usize;
    let mut count = 0usize;
    for prefix in [SLOT_USE, SLOT_USE_V2] {
        for _ in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, index), _)| *table == TABLE && index.starts_with(prefix))
        {
            count += 1;
            if count > limit {
                return Err(invalid("mixed GC2 plan index exceeds its original trial cap"));
            }
        }
    }
    for ((_, index), raw) in route
        .aux
        .range((TABLE, SLOT_USE_V2.to_vec())..)
        .take_while(|((table, index), _)| *table == TABLE && index.starts_with(SLOT_USE_V2))
    {
        let slot = fixed_hash(&index[SLOT_USE_V2.len()..])?;
        let reservation = fixed_hash(raw)?;
        if slot_reservation(route, slot)? != Some((reservation, true)) {
            return Err(invalid("inconsistent PLAN2 slot ownership"));
        }
        if let Some(pending) = read_pending(route, reservation)? {
            if pending.grant.round.slot != slot || opening(route, &pending)?.is_none() {
                return Err(invalid("PLAN2 pending opening belongs to another slot"));
            }
            let authorization = opening(route, &pending)?.ok_or_else(|| invalid("missing prospective plan opening"))?;
            if uses_conditional_funding(authorization.version) != super::conditional::read(route, reservation)?.is_some() {
                return Err(invalid("PLAN3 conditional booking and original signed version disagree"));
            }
            let has_selected = route.aux.contains_key(&(TABLE, key(super::selected_slots::PREFIX, reservation)));
            let has_legacy_units = route.aux.contains_key(&(TABLE, key(super::shared_units::PREFIX, reservation)));
            if has_selected != uses_selected_funding(authorization.version) || (has_selected && has_legacy_units) {
                return Err(invalid("signed GC2 version differs from restored selected-position ownership"));
            }
            if !uses_selected_funding(authorization.version)
                && crate::palw_gc2::shared_court_schedule::is_shared_id_for_route(route, pending.policy.id()?)?
                && !route.aux.contains_key(&(TABLE, key(super::shared_units::PREFIX, reservation)))
            {
                return Err(invalid("missing original shared dealer calendar"));
            }
            // A plan with no accepted funding cannot yet have spent or rolled its inputs.
            // The funded lifecycle owns any later change outpoints.
            if !route.aux.contains_key(&(TABLE, key(super::super::gc2_dealer_funding::FUNDING_KEY, reservation))) {
                if pending.fee_inputs.windows(2).any(|p| (p[0].transaction_id, p[0].index) >= (p[1].transaction_id, p[1].index)) {
                    return Err(invalid("PLAN2 restored fee inputs are duplicated or out of order"));
                }
                for outpoint in &pending.fee_inputs {
                    super::super::gc2_shared_calendar::verify_fee_lock(route, outpoint, pending.payment_budget)?;
                }
            }
        } else {
            let terminal = route
                .aux
                .get(&(TABLE, key(TERMINAL_RECEIPT, reservation)))
                .ok_or_else(|| invalid("PLAN2 lacks both pending contract and original terminal"))?;
            let (deadline, settled, budget): (u64, u64, Hash64) = borsh::from_slice(terminal)?;
            if deadline >= settled
                || budget == Hash64::default()
                || route.aux.contains_key(&(TABLE, key(AUTHORIZATION_KEY, reservation)))
            {
                return Err(invalid("PLAN2 terminal retains or corrupts live authority"));
            }
        }
    }
    validate_shared_unit_ownership(route, count)?;
    for ((_, index), _) in route
        .aux
        .range((TABLE, super::conditional::PREFIX.to_vec())..)
        .take_while(|((table, index), _)| *table == TABLE && index.starts_with(super::conditional::PREFIX))
    {
        let reservation = fixed_hash(&index[super::conditional::PREFIX.len()..])?;
        super::conditional::read(route, reservation)?.ok_or_else(|| invalid("orphan PLAN3 booking"))?;
    }
    for ((_, index), raw) in route
        .aux
        .range((TABLE, AUTHORIZATION_KEY.to_vec())..)
        .take_while(|((table, index), _)| *table == TABLE && index.starts_with(AUTHORIZATION_KEY))
    {
        let reservation = fixed_hash(&index[AUTHORIZATION_KEY.len()..])?;
        if raw.len() != PlanAuthorizationV2::WIRE_BYTES {
            return Err(invalid("PLAN2 opening has invalid fixed width"));
        }
        let pending = read_pending(route, reservation)?.ok_or_else(|| invalid("orphan PLAN2 authorization opening"))?;
        if opening(route, &pending)?.is_none() {
            return Err(invalid("PLAN2 opening has no prospective slot"));
        }
    }
    Ok(())
}

/// Every booked window starts on the same fixed-width grid. A duplicate
/// start therefore identifies two originals claiming the same marker.
fn validate_shared_unit_ownership(route: &PalwKernelRouteStateV1, slots: usize) -> io::Result<()> {
    let prefix = super::shared_units::PREFIX;
    let rows =
        || route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, index), _)| *table == TABLE && index.starts_with(prefix));
    let row_count = rows().take(slots.saturating_add(1)).count();
    if row_count == 0 {
        return Ok(());
    }
    if row_count > slots {
        return Err(invalid("shared calendar count exceeds rooted slot owners"));
    }
    let max_units = usize::from(crate::palw_gc2::shared_court_schedule::UNIT_LIMIT);
    let extent = row_count.checked_mul(max_units).ok_or_else(|| invalid("shared calendar index extent overflows"))?;
    let bytes = extent.checked_mul(std::mem::size_of::<u64>()).ok_or_else(|| invalid("shared calendar index size overflows"))?;
    let _lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(
        u64::try_from(bytes).map_err(|_| invalid("shared calendar allocation is unrepresentable"))?,
    )
    .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    let mut starts = Vec::new();
    starts.try_reserve_exact(extent).map_err(|_| pending("shared calendar index allocation unavailable"))?;
    for ((_, index), _) in rows() {
        let reservation = fixed_hash(&index[prefix.len()..])?;
        let pending = read_pending(route, reservation)?.ok_or_else(|| invalid("orphan shared dealer calendar"))?;
        if slot_reservation(route, pending.grant.round.slot)? != Some((reservation, true)) {
            return Err(invalid("shared dealer calendar lost its signed slot owner"));
        }
        let units = super::shared_units::read(route, reservation)?.ok_or_else(|| invalid("missing shared marker windows"))?;
        starts.extend(units.windows().map(|(first, _)| first));
    }
    starts.sort_unstable();
    if starts.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("two dealer originals reserve the same shared marker window"));
    }
    Ok(())
}

crate::palw_native_resource_v1::native_struct!(PlanAuthorizationV2;
    version, protocol_profile, reservation, grant, transaction, accepted_block, accepted_daa, packet_commitment);
crate::palw_native_resource_v1::wire::wire_struct!(PlanAuthorizationV2; u16, Hash64, Hash64, Hash64, Hash64, Hash64, u64, Hash64);

#[cfg(test)]
#[path = "plan2_tests.rs"]
mod tests;
