//! Only wire shape and the number of independent ML-DSA-87 checks.
//! Extraction and the fold retain their own historical admission fences.
use super::super::{count, seats};
use super::{invalid, signature, skip, take};
use crate::{
    palw_claim_local_v1::prefix_v1 as prefix,
    palw_freeprompt_v3::PALW_FP_COMMITMENT_TX_MAX_BYTES,
    palw_history_custody_v1 as history,
    palw_public_binding_v1::{PalwPublicExecutionBindingHeaderV1, PalwPublicTirBindingHeaderV1},
    palw_tir_public_fp_envelope_v1 as tir,
};
use std::io;

fn original<'a>(body: &mut &'a [u8], max: usize) -> io::Result<&'a [u8]> {
    let len = count(body, u32::from_le_bytes)?;
    if len == 0 || len > max {
        return Err(invalid());
    }
    take(body, len)
}

mod funded;

pub(super) fn prefix(payload: &[u8]) -> io::Result<(&[u8], usize, bool)> {
    let Some(mut body) = payload.strip_prefix(prefix::PREFIX_DEPENDENCY_ENVELOPE_MAGIC_V1) else { return Ok((payload, 0, false)) };
    let inner = original(&mut body, payload.len())?;
    let exports = count(&mut body, u32::from_le_bytes)?;
    // Admission rechecks each export in prefix_reservation::admit.
    // Reject impossible counts before even walking the list.
    let extra = super::prefix_checks(exports, false)?;
    seats(extra.checked_add(1).ok_or_else(invalid)?)?;
    for _ in 0..exports {
        skip::<prefix::PalwPrefixExportIntentV1>(&mut body)?;
        signature(&mut body)?;
    }
    let consumed = take(&mut body, 1)?[0];
    match consumed {
        0 if exports > 0 => {}
        1 => {
            skip::<prefix::PalwPrefixUseIntentV1>(&mut body)?;
            signature(&mut body)?;
        }
        _ => return Err(invalid()),
    }
    if !body.is_empty() {
        return Err(invalid());
    }
    // Consumer admission, selected export, and capture_admissions_v8.
    Ok((inner, super::prefix_checks(exports, consumed == 1)?, consumed == 1))
}

fn version(body: &mut &[u8]) -> io::Result<u16> {
    Ok(u16::from_le_bytes(take(body, 2)?.try_into().map_err(|_| invalid())?))
}

fn pledge(body: &mut &[u8], clocks: usize) -> io::Result<()> {
    // Both pledge types start with claim, producer bond and four
    // commitments. The history pledge has one more u64 than TIR.
    if version(body)? != 1 {
        return Err(invalid());
    }
    take(body, 64 + 68 + 4 * 64 + clocks * 8)?;
    signature(body)
}

pub(super) fn original_claim(payload: &[u8], consumed: bool) -> io::Result<(&[u8], usize)> {
    if crate::palw_tir_funded_original_envelope_v1::is_funded_original_payload_v1(payload) {
        return funded::quote(payload, consumed);
    }
    custody(payload, super::TIR_PLEDGE, super::TIR_HISTORY)
}

fn custody(payload: &[u8], source_checks: usize, history_checks: usize) -> io::Result<(&[u8], usize)> {
    if let Some(mut body) = payload.strip_prefix(history::PALW_HISTORY_FP_ENVELOPE_MAGIC_V1) {
        if payload.len() > history::PALW_HISTORY_FP_ENVELOPE_MAX_BYTES_V1 {
            return Err(invalid());
        }
        let v = version(&mut body)?;
        if !matches!(v, 1 | 2) {
            return Err(invalid());
        }
        let inner = original(&mut body, PALW_FP_COMMITMENT_TX_MAX_BYTES)?;
        pledge(&mut body, 4)?;
        skip::<PalwPublicExecutionBindingHeaderV1>(&mut body)?;
        // palw_accept authenticates the pledge once. The staged court
        // fold validates it under the bond key and checks both parties
        // to the optional delegation. HFP1 has no Option tag here.
        let checks = if v == 2 {
            if version(&mut body)? != 1 {
                return Err(invalid());
            }
            take(&mut body, 2 * 68 + 2 * 8)?;
            signature(&mut body)?;
            signature(&mut body)?;
            4
        } else {
            2
        };
        if !body.is_empty() {
            return Err(invalid());
        }
        return Ok((inner, checks));
    }
    if let Some(mut body) = payload.strip_prefix(tir::PALW_TIR_PUBLIC_FP_ENVELOPE_MAGIC_V1) {
        if payload.len() > tir::PALW_TIR_PUBLIC_FP_ENVELOPE_MAX_BYTES_V1 || version(&mut body)? != 1 || take(&mut body, 8)? == [0; 8] {
            return Err(invalid());
        }
        let inner = original(&mut body, PALW_FP_COMMITMENT_TX_MAX_BYTES)?;
        let before = body.len();
        skip::<PalwPublicTirBindingHeaderV1>(&mut body)?;
        if before - body.len() > tir::PALW_TIR_PUBLIC_FP_HEADER_MAX_BYTES_V1 {
            return Err(invalid());
        }
        // Extraction verifies the pledge once. The ordinary Before
        // gate's minimum-rent quote and actual admission each construct
        // a custody contract. Only paired TFO2 verifies the frame from
        // the exact same signed pledge under that already checked key.
        // For TFO2 the same extraction also covers both preparations.
        // The installation check of the history pledge stays independent.
        pledge(&mut body, 3)?;
        let checks = match take(&mut body, 1)?[0] {
            0 => source_checks,
            1 => {
                pledge(&mut body, 4)?;
                source_checks + history_checks
            }
            _ => return Err(invalid()),
        };
        if !body.is_empty() {
            return Err(invalid());
        }
        return Ok((inner, checks));
    }
    // Unknown wrappers cannot be mistaken for the inner
    // commitment: executor requires the original V3 envelope version.
    Ok((payload, 0))
}

#[cfg(test)]
mod tests;
