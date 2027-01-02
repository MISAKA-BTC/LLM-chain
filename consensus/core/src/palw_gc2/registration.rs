//! Explicit, signed GC2 registration framing. An old registration is never
//! upgraded by local configuration. The base contract remains byte-for-byte
//! intact, while the outer signature commits to a new protocol scope.
use super::profile::Gc2Profile;
use crate::{
    Hash64,
    palw_tb1::exec_registration::{self, ExecRegistration, ExecRegistrationProfile},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub const CONTEXT_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/exec-registration/v1";
pub const SIGNATURE_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/exec-registration-signature/v1";
/// V2 signs the canonical retained frame of the first profile-wide Court fault.
pub const FAULT_STOCK_VERSION: u16 = 2;
pub const FAULT_STOCK_BYTES: u64 = 1 + 4 + (19 + 64) + 4 + 1103;

/// Registration v3 opens its own retention policy under an existing, pinned P2
/// profile. Its compact certificate receipt holds the first accepted block and DAA.
pub const TRACE_RETENTION_VERSION: u16 = 3;
/// Prospective native dual-review contract. Legacy P2 receives no upgrade.
pub const MINIMAL_REVIEW_VERSION: u16 = 4;
pub const DATED_CERTIFICATE_BYTES: usize = 2 + 4 * 64 + 8;

pub const fn funds_court_fault(version: u16) -> bool {
    matches!(version, FAULT_STOCK_VERSION | TRACE_RETENTION_VERSION)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TraceRetentionPolicy {
    pub protocol_profile: Hash64,
    pub from_daa: u64,
    pub width_daa: u64,
}

impl TraceRetentionPolicy {
    fn active(self, profile: Hash64, open: u64) -> bool {
        profile != Hash64::default()
            && profile == self.protocol_profile
            && self.from_daa != 0
            && self.from_daa <= open
            && self.width_daa != 0
            && open.checked_add(self.width_daa).is_some()
    }

    pub(crate) fn expiry_commitment(self, funded_expiry: Hash64) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/GC2/certified-trace-retention/v3")
                .chain_update(funded_expiry.as_byte_slice())
                .chain_update(self.protocol_profile.as_byte_slice())
                .chain_update(self.from_daa.to_le_bytes())
                .chain_update(self.width_daa.to_le_bytes())
                .chain_update((DATED_CERTIFICATE_BYTES as u64).to_le_bytes())
                .finalize()
                .into(),
        )
    }

    pub(crate) fn until_exclusive(self, first_certification_daa: u64) -> Option<u64> {
        first_certification_daa.checked_add(self.width_daa)
    }
}

/// Each entry needs a measured six-hour DAA width and prospective activation
/// for its exact adopted isolated profile. The deployed P2 has no such terms.
const ADOPTED_TRACE_RETENTION: &[TraceRetentionPolicy] = &[];

pub fn trace_retention_policy(profile: Hash64, open: u64) -> Option<TraceRetentionPolicy> {
    if !cfg!(feature = "private-integration-config") {
        return None;
    }
    // Synthetic fixture identity exists only in the private-feature test binary.
    #[cfg(all(test, feature = "private-integration-config"))]
    {
        static FIXTURE: std::sync::OnceLock<Hash64> = std::sync::OnceLock::new();
        let id = *FIXTURE.get_or_init(|| super::profile::fixture_profile_p2(Hash64::from_u64_word(92307)).id());
        let rule = TraceRetentionPolicy { protocol_profile: id, from_daa: 50, width_daa: 12 };
        if rule.active(profile, open) {
            return Some(rule);
        }
    }
    ADOPTED_TRACE_RETENTION.iter().copied().filter(|rule| rule.active(profile, open)).max_by_key(|rule| rule.from_daa)
}

pub fn with_fault_stock(base: u64, terms: Option<RegistrationTerms>) -> Result<u64, &'static str> {
    let extra = match terms.map(|terms| terms.version) {
        None | Some(1 | MINIMAL_REVIEW_VERSION) => 0,
        Some(FAULT_STOCK_VERSION | TRACE_RETENTION_VERSION) => FAULT_STOCK_BYTES,
        Some(_) => return Err("unknown GC2 registration accounting version"),
    };
    base.checked_add(extra).ok_or("GC2 certificate and fault retention exceed winner capacity")
}

// A restored Original carries these immutable values without retaining a
// second copy of the signed registration. Changing the source version alone
// cannot create or remove its entitlement.
pub(crate) fn funded_expiry_commitment(profile: Hash64, contract: Hash64, envelope: Hash64, open: u64, deadline: u64) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/funded-court-expiry/v2")
            .chain_update(profile.as_byte_slice())
            .chain_update(contract.as_byte_slice())
            .chain_update(envelope.as_byte_slice())
            .chain_update(open.to_le_bytes())
            .chain_update(deadline.to_le_bytes())
            .chain_update(FAULT_STOCK_BYTES.to_le_bytes())
            .finalize()
            .into(),
    )
}
pub const MAX_BASE_CONTEXT_BYTES: usize = 8192;
pub const WRAPPER_OVERHEAD: usize = CONTEXT_DOMAIN.len() + 4 + RegistrationTerms::WIRE_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationError {
    Encoding,
    Terms,
    Profile,
    Boundary,
    BaseContract,
}

/// Only immutable pre-EXEC terms. Anchor block/state/order and the outer
/// registration key are derived later and cannot appear in their own preimage.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize)]
pub struct RegistrationTerms {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub original_contract: Hash64,
    pub model_descriptor: Hash64,
    pub rule: Hash64,
    pub decoder: Hash64,
    pub runtime_semantics: Hash64,
    pub input_generator: Hash64,
    pub prompt: Hash64,
    pub resource_envelope: Hash64,
    pub expiry_policy: Hash64,
}
/// Immutable terms accepted by a new owner-signed wrapper. The state fold
/// must pin these with the original registration/source; a later config read
/// cannot create a forfeiture marker for an already accepted claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct AcceptedForfeitureTerms {
    pub protocol_profile: Hash64,
    pub rules_id: Hash64,
    pub from_daa: u64,
}

impl RegistrationTerms {
    pub const WIRE_BYTES: usize = 2 + 10 * 64;
    pub fn accepted_forfeiture(
        &self,
        profile: Gc2Profile,
        registration: &ExecRegistration<'_>,
    ) -> Result<Option<AcceptedForfeitureTerms>, RegistrationError> {
        self.check_profile(profile, registration)?;
        let Some(rules) = profile.manifest().forfeiture else {
            return Ok(None);
        };
        let maturity = profile.manifest().maturity.ok_or(RegistrationError::Terms)?;
        if registration.open_daa < rules.from_daa || registration.open_daa < maturity.from_daa {
            return Ok(None);
        }
        Ok(Some(AcceptedForfeitureTerms {
            protocol_profile: profile.id(),
            rules_id: rules.terms_id().map_err(|_| RegistrationError::Terms)?,
            from_daa: rules.from_daa,
        }))
    }

    pub fn original_contract(profile: Hash64, base_context: &[u8]) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/GC2/original-contract/v1")
                .chain_update(profile.as_byte_slice())
                .chain_update(exec_registration::registration_key(base_context))
                .finalize()
                .into(),
        )
    }
    pub fn validate(&self) -> Result<(), RegistrationError> {
        if !matches!(self.version, 1 | FAULT_STOCK_VERSION | TRACE_RETENTION_VERSION | MINIMAL_REVIEW_VERSION)
            || [
                self.protocol_profile,
                self.original_contract,
                self.model_descriptor,
                self.rule,
                self.decoder,
                self.runtime_semantics,
                self.input_generator,
                self.prompt,
                self.resource_envelope,
                self.expiry_policy,
            ]
            .contains(&Hash64::default())
        {
            return Err(RegistrationError::Terms);
        }
        Ok(())
    }
    /// Used only when a new native EXEC close first accepts the contract.
    /// Later Original, replay and payout readers use its original signed version.
    pub fn check_new_registration(
        &self,
        profile: Gc2Profile,
        row: &ExecRegistration<'_>,
        accepted_daa: u64,
    ) -> Result<(), RegistrationError> {
        self.check_profile(profile, row)?;
        super::court_v3::registration::admit(profile, row, accepted_daa).map_err(|_| RegistrationError::Boundary)?;
        if trace_retention_policy(profile.id(), row.open_daa).is_some_and(|rule| accepted_daa >= rule.from_daa)
            && !matches!(self.version, TRACE_RETENTION_VERSION | MINIMAL_REVIEW_VERSION)
        {
            return Err(RegistrationError::Boundary);
        }
        Ok(())
    }

    pub fn check_profile(&self, profile: Gc2Profile, registration: &ExecRegistration<'_>) -> Result<(), RegistrationError> {
        self.validate()?;
        if registration.gc2_terms != Some(*self) {
            return Err(RegistrationError::BaseContract);
        }
        let version_allowed = if self.version == MINIMAL_REVIEW_VERSION {
            registration.fast_final.is_some() && profile.manifest().version == FAULT_STOCK_VERSION
        } else if self.version == TRACE_RETENTION_VERSION {
            profile.manifest().version == FAULT_STOCK_VERSION
                && trace_retention_policy(profile.id(), registration.open_daa)
                    .is_some_and(|policy| policy.until_exclusive(registration.deadline_exclusive_daa).is_some())
        } else {
            self.version == profile.manifest().version
        };
        if self.protocol_profile != profile.id() || !version_allowed {
            return Err(RegistrationError::Profile);
        }
        if !profile.active_at(registration.open_daa) {
            return Err(RegistrationError::Boundary);
        }
        let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile else {
            return Err(RegistrationError::BaseContract);
        };
        if self.model_descriptor != descriptor {
            return Err(RegistrationError::BaseContract);
        }
        Ok(())
    }
}

fn is_base_domain(bytes: &[u8]) -> bool {
    use exec_registration::*;
    [
        HEX64_PAID_CONTEXT_DOMAIN,
        HEX64_TICKET_QUALIFIED_DOMAIN,
        HEX64_COURT_CONTEXT_DOMAIN,
        HEX64_POST_FINAL_DOMAIN,
        HEX64_DEFERRED_AWARD_DOMAIN,
    ]
    .iter()
    .any(|domain| bytes.starts_with(domain))
}

/// This performs bounded framing checks. The ordinary EXEC parser then reads
/// the returned base and validates its exact model, quote and Court fields.
pub fn split_wrapper(bytes: &[u8]) -> Result<Option<(&[u8], RegistrationTerms)>, RegistrationError> {
    let bytes = super::court_v3::registration::split(bytes).map_err(|_| RegistrationError::Encoding)?
        .map_or(bytes, |(base, _)| base);
    let Some(bytes) = bytes.strip_prefix(CONTEXT_DOMAIN) else {
        return Ok(None);
    };
    let (len, bytes) = bytes.split_first_chunk::<4>().ok_or(RegistrationError::Encoding)?;
    let len = usize::try_from(u32::from_le_bytes(*len)).map_err(|_| RegistrationError::Encoding)?;
    if !(1..=MAX_BASE_CONTEXT_BYTES).contains(&len)
        || bytes.len() != len.checked_add(RegistrationTerms::WIRE_BYTES).ok_or(RegistrationError::Encoding)?
    {
        return Err(RegistrationError::Encoding);
    }
    let (base, raw) = bytes.split_at(len);
    if !is_base_domain(base) {
        return Err(RegistrationError::BaseContract);
    }
    let terms: RegistrationTerms = borsh::from_slice(raw).map_err(|_| RegistrationError::Encoding)?;
    terms.validate()?;
    if terms.original_contract != RegistrationTerms::original_contract(terms.protocol_profile, base) {
        return Err(RegistrationError::BaseContract);
    }
    Ok(Some((base, terms)))
}

pub fn wrap(base: &[u8], terms: RegistrationTerms) -> Result<Vec<u8>, RegistrationError> {
    terms.validate()?;
    if !(1..=MAX_BASE_CONTEXT_BYTES).contains(&base.len())
        || !is_base_domain(base)
        || terms.original_contract != RegistrationTerms::original_contract(terms.protocol_profile, base)
    {
        return Err(RegistrationError::BaseContract);
    }
    let mut bytes = Vec::with_capacity(base.len() + WRAPPER_OVERHEAD);
    bytes.extend_from_slice(CONTEXT_DOMAIN);
    bytes.extend_from_slice(&(base.len() as u32).to_le_bytes());
    bytes.extend_from_slice(base);
    bytes.extend(borsh::to_vec(&terms).map_err(|_| RegistrationError::Encoding)?);
    Ok(bytes)
}

/// Ordinary template cost readers inspect the same signed inner contract;
/// framing does not hide its Court scheduling requirements.
pub fn base_context(bytes: &[u8]) -> Result<&[u8], RegistrationError> {
    let inner = crate::palw_fast_final600::registration::split_wrapper(bytes)?.map_or(bytes, |(inner, _)| inner);
    Ok(split_wrapper(inner)?.map_or(inner, |(base, _)| base))
}

crate::palw_native_resource_v1::native_struct!(AcceptedForfeitureTerms; protocol_profile, rules_id, from_daa);

crate::palw_native_resource_v1::native_struct!(RegistrationTerms; version, protocol_profile, original_contract,
    model_descriptor, rule, decoder, runtime_semantics, input_generator, prompt, resource_envelope, expiry_policy);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn certified_trace_policy_binds_profile_and_boundary_without_changing_p2_bytes() {
        let h = Hash64::from_u64_word;
        let policy = TraceRetentionPolicy { protocol_profile: h(1), from_daa: 65, width_daa: 12 };
        assert!(!policy.active(h(2), 65));
        assert!(!policy.active(h(1), 64));
        assert!(policy.active(h(1), 65));
        assert!(!policy.active(h(1), u64::MAX - 5));
        assert_eq!(policy.until_exclusive(80), Some(92));
        assert_eq!(policy.until_exclusive(u64::MAX - 5), None);
        let legacy = funded_expiry_commitment(h(1), h(2), h(3), 69, 200);
        let new = policy.expiry_commitment(legacy);
        assert_ne!(new, legacy);
        assert_ne!(new, TraceRetentionPolicy { width_daa: 13, ..policy }.expiry_commitment(legacy));
        assert_ne!(new, TraceRetentionPolicy { from_daa: 64, ..policy }.expiry_commitment(legacy));
        assert_ne!(new, TraceRetentionPolicy { protocol_profile: h(2), ..policy }.expiry_commitment(legacy));
    }

    #[test]
    fn gc2_registration_is_explicit_exact_and_non_circular() {
        let h = Hash64::from_u64_word;
        let base = exec_registration::HEX64_DEFERRED_AWARD_DOMAIN;
        let terms = RegistrationTerms {
            version: 1,
            protocol_profile: h(1),
            original_contract: RegistrationTerms::original_contract(h(1), base),
            model_descriptor: h(2),
            rule: h(3),
            decoder: h(4),
            runtime_semantics: h(5),
            input_generator: h(6),
            prompt: h(7),
            resource_envelope: h(8),
            expiry_policy: h(9),
        };
        let bytes = wrap(base, terms).unwrap();
        assert_eq!(bytes.len(), base.len() + WRAPPER_OVERHEAD);
        assert_eq!(split_wrapper(&bytes).unwrap(), Some((base, terms)));
        assert_eq!(split_wrapper(base).unwrap(), None);
        assert_ne!(exec_registration::registration_key(base), exec_registration::registration_key(&bytes));
        assert!(wrap(&bytes, terms).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(split_wrapper(&trailing).is_err());
        assert!(split_wrapper(&bytes[..bytes.len() - 1]).is_err());
        let mut changed = bytes.clone();
        changed[CONTEXT_DOMAIN.len() + 4] ^= 1;
        assert!(split_wrapper(&changed).is_err());
        assert!(wrap(base, RegistrationTerms { original_contract: h(99), ..terms }).is_err());
        assert!(wrap(base, RegistrationTerms { protocol_profile: Hash64::default(), ..terms }).is_err());
    }
}
