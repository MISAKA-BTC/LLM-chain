//! Resource quotes only. The native pairing still owns the actual output,
//! original network and clocks, roles and adopted transport versions.
use super::{count, custody, invalid, original, signature, skip, take, tir, version};
use crate::{
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_court_family_supplier_v1::FamilySupplierTermsV1,
    palw_court_original_escrow_v1::FundingConsentV1,
    palw_tir_funded_original_envelope_v1::{PALW_TIR_FUNDED_ORIGINAL_MAGIC_V1 as TFO1, PALW_TIR_FUNDED_ORIGINAL_MAX_BYTES_V1 as MAX},
    palw_tir_funded_original_envelope_v2 as family,
    palw_tir_funded_original_envelope_v3::PalwTirFundedOriginalEnvelopeV3,
    palw_tir_protected_fp_envelope_v2 as protected,
};
use borsh::BorshDeserialize;
use std::io;

// The direct TFO1 and protected TFO3 share the fixed funding terms,
// payer signature and key. Never infer protection from an inner version.
fn payer(bytes: &[u8], expected: u16) -> io::Result<&[u8]> {
    let mut body = bytes.strip_prefix(TFO1).ok_or_else(invalid)?;
    if bytes.len() > MAX || version(&mut body)? != expected {
        return Err(invalid());
    }
    let literal = original(&mut body, tir::PALW_TIR_PUBLIC_FP_ENVELOPE_MAX_BYTES_V1)?;
    skip::<FundingConsentV1>(&mut body)?;
    if count(&mut body, u32::from_le_bytes)? != MLDSA87_PUBKEY_LEN || body.len() != MLDSA87_PUBKEY_LEN {
        return Err(invalid());
    }
    Ok(literal)
}

fn suppliers(payload: &[u8], consumed: bool) -> io::Result<(&[u8], usize)> {
    let Some(mut body) = payload.strip_prefix(family::MAGIC) else { return Ok((payload, 0)) };
    let wire = version(&mut body)?;
    if payload.len() > MAX || !matches!(wire, 2 | family::SIGNATURE_ALIAS_WIRE_VERSION_V3) {
        return Err(invalid());
    }
    let base = original(&mut body, MAX)?;
    let n = count(&mut body, u32::from_le_bytes)?;
    if !(1..=family::MAX_SUPPLIERS).contains(&n) {
        return Err(invalid());
    }
    let mut last = None;
    for _ in 0..n {
        // Fixed fields only. Do not decode SignedFamilySupplierV1, whose
        // alias decoder owns a second full signature buffer.
        let terms = FamilySupplierTermsV1::deserialize(&mut body)?;
        if terms.version != 1 || last.is_some_and(|role| role >= terms.role) {
            return Err(invalid());
        }
        last = Some(terms.role);
        let supplier = body;
        signature(&mut body)?;
        if wire == 2 {
            signature(&mut body)?;
        } else {
            let first = &supplier[..supplier.len() - body.len()];
            match take(&mut body, 1)?[0] {
                0 => {} // Omitted bytes, still two independent verifications.
                1 if !body.starts_with(first) => signature(&mut body)?,
                _ => return Err(invalid()),
            }
        }
    }
    match take(&mut body, 1)?[0] {
        0 => {}
        1 => {
            let length = count(&mut body, u32::from_le_bytes)?;
            take(&mut body, length)?;
        }
        _ => return Err(invalid()),
    }
    if !body.is_empty() {
        return Err(invalid());
    }
    // NativeFamilyCarrierInputsV3 independently reopens PrefixUse
    // exactly once when the funded carrier binds family contracts.
    let extra = super::super::family_checks(n, consumed)?;
    Ok((base, extra))
}

pub(super) fn quote(payload: &[u8], consumed: bool) -> io::Result<(&[u8], usize)> {
    if let Some(view) = PalwTirFundedOriginalEnvelopeV3::classify_v3(payload) {
        let view = view.map_err(|_| invalid())?;
        // Native check_paired_original_profile_v1 refuses the legacy
        // companion combination. Only protected TFO3 has a planner.
        if !view.is_protected_v3() {
            return Err(invalid());
        }
        // The owner's bounded scan has already checked the literal
        // TFP2 version, header, exact EOF and fixed companion width.
        let literal = payer(view.funded_original_v3(), 2)?;
        let mut body = literal.strip_prefix(protected::MAGIC).ok_or_else(invalid)?;
        if version(&mut body)? != 1 {
            return Err(invalid());
        }
        let fp = original(&mut body, super::PALW_FP_COMMITMENT_TX_MAX_BYTES)?;
        // One payer and two companion checks: material funding and
        // history preparation. No legacy custody pledge exists on TFP2.
        return Ok((fp, super::super::PROTECTED_ORIGINAL_CHECKS - 1));
    }
    let (base, extra) = suppliers(payload, consumed)?;
    let literal = payer(base, 1)?;
    if !literal.starts_with(tir::PALW_TIR_PUBLIC_FP_ENVELOPE_MAGIC_V1) {
        return Err(invalid());
    }
    // A valid TFO2 has at least one supplier pair. Plain TFO1 still
    // independently verifies the frame and both actor catalog reads.
    let (source, history, funding) = if extra == 0 {
        (super::super::TIR_PLEDGE, super::super::TIR_HISTORY, super::super::FUNDING)
    } else {
        (super::super::FAMILY_PLEDGE, super::super::FAMILY_HISTORY, super::super::FAMILY_FUNDING)
    };
    let (fp, pledge) = custody(literal, source, history)?;
    let checks = pledge.checked_add(funding).and_then(|n| n.checked_add(extra)).ok_or_else(invalid)?;
    Ok((fp, checks))
}
