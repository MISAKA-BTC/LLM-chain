//! Cold import and replay invariants for selected external settlements.
//! Only transactions retained by this contract have a known output layout.
//! Other sources must still be authenticated at the UTXO boundary.
use super::*;
use std::io::{
    self,
    ErrorKind::{InvalidData, OutOfMemory},
};

pub(super) fn selected(tip: Option<&PalwBlockContextV2>, block: Hash64, daa: u64) -> io::Result<()> {
    let tip = tip.ok_or(InvalidData)?;
    if daa > tip.daa_score || (block == tip.block && daa != tip.daa_score) {
        return Err(InvalidData.into());
    }
    Ok(())
}

pub(super) fn local_or_invalid(error: io::Error, invalid: PalwStateV2Error) -> PalwStateV2Error {
    if error.kind() == OutOfMemory {
        PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<PalwChainStateV2>(
            "market settlement workspace",
            &error.to_string(),
        ))
    } else {
        invalid
    }
}
