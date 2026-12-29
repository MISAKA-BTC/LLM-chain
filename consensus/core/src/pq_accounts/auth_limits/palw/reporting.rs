//! Direct ObjectiveOffence evidence. A V1 receipt may contain two
//! independently verified executor attestations. Attribution V2 does
//! not admit that contradiction. The original adjudicator still owns
//! evidence decoding, digest, activation, bond and verdict checks.
use super::{
    SIG, collection, count, invalid,
    material::{signature, skip},
    take,
};
use crate::{
    Hash64,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
    palw_offence_v1::PalwOffenceKindV1 as Kind,
    palw_panel_v2::PalwReceiptVerdictV2,
    palw_state_v2::PalwBondKeyV2,
};
use std::io::{self, Read};

// Use the same borrowed prefix for direct and completed terminal payloads.
// Full, Segmented and Windowed all verify exactly the inner signature.
pub(super) fn receipt_v2<R: Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<()> {
    <(u16, Hash64, PalwBondKeyV2)>::scan_native_wire_v1(r)?;
    if r.byte()? > 2 {
        return Err(invalid());
    }
    <(Hash64, PalwReceiptVerdictV2, PalwBondKeyV2, u64)>::scan_native_wire_v1(r)?;
    if r.word()? as usize != SIG {
        return Err(invalid());
    }
    r.skip(SIG as u64)?;
    if r.remaining() == 0 {
        return Err(invalid());
    }
    Ok(())
}

fn pair(mut evidence: &[u8]) -> io::Result<u64> {
    skip::<(u16, PalwBondKeyV2, u16, crate::palw_v2::PalwJobContextV2)>(&mut evidence)?;
    for _ in 0..2 {
        skip::<(u16, Hash64, Hash64, Hash64, Hash64, PalwBondKeyV2)>(&mut evidence)?;
        signature(&mut evidence)?;
    }
    if !evidence.is_empty() {
        return Err(invalid());
    }
    Ok(2)
}

pub(super) fn checks(body: &mut &[u8]) -> io::Result<u64> {
    let kind = borsh::from_slice::<Kind>(take(body, 1)?).map_err(|_| invalid())?;
    skip::<(PalwBondKeyV2, Hash64)>(body)?;
    let n = count(body, u32::from_le_bytes)?;
    if n == 0 || n != body.len() {
        return Err(invalid());
    }
    let mut evidence = take(body, n)?;
    match kind {
        Kind::ExecutorEquivocation => pair(evidence),
        Kind::PanelFalseValid => {
            skip::<(u16, Hash64, Hash64, PalwBondKeyV2)>(&mut evidence)?;
            skip::<(Hash64, PalwReceiptVerdictV2, PalwBondKeyV2, u64)>(&mut evidence)?;
            signature(&mut evidence)?;
            collection(&mut evidence, 1)?; // executor key, not an extra signature
            match take(&mut evidence, 1)?[0] {
                0 => Ok(1 + pair(evidence)?),
                1..=8 if !evidence.is_empty() => Ok(1),
                _ => Err(invalid()),
            }
        }
        Kind::PanelFalseValidV2 => {
            receipt_v2(&mut NativeWireReaderV1::new(evidence, n as u64))?;
            Ok(1)
        }
        Kind::ExecutorRefuted | Kind::TirIdentityMismatch | Kind::PrefixExportRefuted => Ok(0),
        Kind::CourtExecutorGuilty | Kind::DaDefault | Kind::CourtConviction | Kind::Tb1ReleaseConflict => Err(invalid()),
    }
}
