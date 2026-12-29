//! Direct bond evidence. The selected bond and schedule are authenticated
//! in palw_validate_bond_readiness_object_v1. No operand, sibling list or
//! signature is materialized by this pass.
use super::{Usage, collection, count, invalid, material::signature, seats, take};
use crate::{
    palw_execution_lane_v1::{PALW_EXEC_EQUIVOCATION_VERSION_V1, PALW_EXEC_MAX_PERMITS_PER_ROUND_V1},
    palw_model_registry_v1::{
        PALW_READINESS_OPENING_MAX_BYTES_V1, PALW_READINESS_V2_CHUNKS_V1, PALW_READINESS_V2_OPERAND_MAX_BYTES_V1,
        palw_readiness_v2_is_legacy_full_challenge_v1,
    },
};
use std::io;

const BOND: usize = 64 + 4;

fn pair(mut body: &[u8]) -> io::Result<Usage> {
    // PalwExecEquivocationV1::validate_shape compares the signed facts,
    // not the signatures. A single registered key signs both messages.
    if take(&mut body, 1)?[0] != PALW_EXEC_EQUIVOCATION_VERSION_V1 {
        return Err(invalid());
    }
    take(&mut body, 8 + 8)?;
    let permit = u16::from_le_bytes(take(&mut body, 2)?.try_into().map_err(|_| invalid())?);
    if permit >= PALW_EXEC_MAX_PERMITS_PER_ROUND_V1 {
        return Err(invalid());
    }
    take(&mut body, BOND)?;
    let first = take(&mut body, 64 + 8 + 8)?;
    signature(&mut body)?;
    if take(&mut body, first.len())? == first {
        return Err(invalid());
    }
    signature(&mut body)?;
    if !body.is_empty() {
        return Err(invalid());
    }
    seats(2)
}

fn operand(body: &mut &[u8]) -> io::Result<usize> {
    let name = count(body, u32::from_le_bytes)?;
    std::str::from_utf8(take(body, name)?).map_err(|_| invalid())?;
    match take(body, 1)?[0] {
        0 => (),
        1 => {
            take(body, 2)?;
        }
        _ => return Err(invalid()),
    }
    take(body, 4)?;
    collection(body, 1)
}

fn multiple(body: &mut &[u8], shard: bool) -> io::Result<()> {
    let leaves = count(body, u32::from_le_bytes)?;
    let n = count(body, u32::from_le_bytes)?;
    if !(1..=PALW_READINESS_V2_CHUNKS_V1 as usize).contains(&n) || n > leaves {
        return Err(invalid());
    }
    let mut previous = None;
    let mut bytes = 0usize;
    for _ in 0..n {
        let index = count(body, u32::from_le_bytes)?;
        if index >= leaves || previous.is_some_and(|prior| prior >= index) {
            return Err(invalid());
        }
        previous = Some(index);
        bytes = bytes.checked_add(operand(body)?).ok_or_else(invalid)?;
    }
    // The historical full-width exception never applied to shard readiness.
    if bytes > PALW_READINESS_V2_OPERAND_MAX_BYTES_V1 && (shard || !palw_readiness_v2_is_legacy_full_challenge_v1(n, bytes)) {
        return Err(invalid());
    }
    // A u32 inventory has at most 32 levels. The original inventory
    // verifier checks exact sibling consumption against the selected root.
    if collection(body, 64)? > n * u32::BITS as usize {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    if tag == 46 {
        return pair(body);
    }
    let shard_bytes = if tag == 93 { 2 } else { 0 };
    take(&mut body, BOND + 64 + shard_bytes + 8)?;
    match tag {
        47 => {
            let bytes = operand(&mut body)?;
            let index = count(&mut body, u32::from_le_bytes)?;
            let leaves = count(&mut body, u32::from_le_bytes)?;
            if bytes > PALW_READINESS_OPENING_MAX_BYTES_V1 || index >= leaves || collection(&mut body, 64)? > u32::BITS as usize {
                return Err(invalid());
            }
        }
        50 | 93 => multiple(&mut body, tag == 93)?,
        _ => return Err(invalid()),
    }
    signature(&mut body)?;
    if !body.is_empty() {
        return Err(invalid());
    }
    // Readiness signs the complete opening once, irrespective of its width.
    seats(1)
}

#[cfg(test)]
mod tests;
