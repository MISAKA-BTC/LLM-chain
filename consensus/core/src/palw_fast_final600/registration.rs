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
