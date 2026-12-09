//! Distinct outer signature for the three-purpose native EXEC close.
use super::CycleTermsV2;
use crate::palw_gc2::registration::{self as gc2,RegistrationError};
use crate::palw_tb1::exec_registration::ExecRegistration;
pub const CONTEXT_DOMAIN:&[u8]=b"MISAKA/PALW/three-purpose/exec-registration/v2";
pub const SIGNATURE_DOMAIN:&[u8]=b"MISAKA/PALW/three-purpose/exec-registration-signature/v2";
pub const WRAPPER_OVERHEAD:usize=CONTEXT_DOMAIN.len()+4+CycleTermsV2::WIRE_BYTES;
pub fn split_wrapper(bytes:&[u8])->Result<Option<(&[u8],CycleTermsV2)>,RegistrationError> {
    let Some(bytes)=bytes.strip_prefix(CONTEXT_DOMAIN) else{return Ok(None)};
    let (len,bytes)=bytes.split_first_chunk::<4>().ok_or(RegistrationError::Encoding)?;
    let len=usize::try_from(u32::from_le_bytes(*len)).map_err(|_|RegistrationError::Encoding)?;
    if !(1..=super::super::registration::MAX_INNER_BYTES).contains(&len)
        || len.checked_add(CycleTermsV2::WIRE_BYTES)!=Some(bytes.len()) {return Err(RegistrationError::Encoding);}
    let (inner,terms)=bytes.split_at(len);
    if gc2::split_wrapper(inner)?.is_none(){return Err(RegistrationError::BaseContract);}
    let terms:CycleTermsV2=borsh::from_slice(terms).map_err(|_|RegistrationError::Encoding)?;
    terms.validate().map_err(|_|RegistrationError::Terms)?;
    Ok(Some((inner,terms)))
}
pub fn check_inner(row:&ExecRegistration<'_>,terms:CycleTermsV2)->Result<(),RegistrationError> {
    terms.validate().map_err(|_|RegistrationError::Terms)?;
    if row.three_purpose.is_some(){return Err(RegistrationError::BaseContract);}
    super::super::registration::check_inner(row,terms.common)
}
pub fn wrap(inner:&[u8],terms:CycleTermsV2)->Result<Vec<u8>,RegistrationError> {
    if !(1..=super::super::registration::MAX_INNER_BYTES).contains(&inner.len())||gc2::split_wrapper(inner)?.is_none() {
        return Err(RegistrationError::BaseContract);
    }
    let row=ExecRegistration::inspect_context(inner).map_err(|_|RegistrationError::BaseContract)?;
    check_inner(&row,terms)?;
    let mut bytes=Vec::with_capacity(inner.len()+WRAPPER_OVERHEAD);
    bytes.extend_from_slice(CONTEXT_DOMAIN);bytes.extend_from_slice(&(inner.len() as u32).to_le_bytes());
    bytes.extend_from_slice(inner);bytes.extend(borsh::to_vec(&terms).map_err(|_|RegistrationError::Encoding)?);
    Ok(bytes)
}
