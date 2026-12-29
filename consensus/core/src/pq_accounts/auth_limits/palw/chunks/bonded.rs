//! The kernel lane (113) signs every physical fragment. The ordinary
//! targets can additionally deliver one inner signature. Native proof
//! fragments remain subject to their own prepaid assembly in the fold.
use super::*;
use crate::palw_kernel_route_v1::{
    PALW_KERNEL_ROUTE_TABLE_CHUNK_GROUPS_V1 as TABLE, PalwKernelChunkTargetV1 as Target, PalwKernelChunkV1 as Chunk,
    PalwKernelRouteStateV1 as Route, palw_kernel_chunk_group_key_v1 as key,
};
use borsh::BorshDeserialize;

fn native(target: &Target) -> bool {
    matches!(target, Target::FundedProofV11 { .. } | Target::StageProofV14 { .. })
}

pub(in crate::pq_accounts::auth_limits::palw) fn price(mut raw: &[u8]) -> io::Result<Usage> {
    take(&mut raw, 68 + 64)?;
    let target = Target::deserialize_reader(&mut raw)?;
    let header = take(&mut raw, 2)?;
    let n = count(&mut raw, u32::from_le_bytes)?;
    if native(&target) {
        if header[0] >= header[1]
            || header[1] > 64
            || n == 0
            || n > misaka_palw_kernel::flat_quota11::PROTECTED_FRAGMENT_BYTES_V11 as usize
        {
            return Err(invalid());
        }
    } else {
        dimensions(header[0], header[1], n)?;
    }
    take(&mut raw, n)?;
    super::super::material::signature(&mut raw)?;
    if !raw.is_empty() {
        return Err(invalid());
    }
    Ok(Scheme::MlDsa87.cost())
}

// Decode only the fixed table 41 fields and borrowed part ranges. Never
// open a second copy of the stored group to find the inner signature.
fn ordinary<'a>(row: Option<&'a [u8]>, chunk: &'a Chunk, cap: usize, judged: impl FnOnce(&[u8]) -> bool) -> io::Result<bool> {
    dimensions(chunk.index, chunk.count, chunk.bytes.len())?;
    let mut parts: [&[u8]; WIDTH as usize] = [&[]; WIDTH as usize];
    if let Some(mut raw) = row {
        let target = Target::deserialize_reader(&mut raw)?;
        let n = take(&mut raw, 1)?[0];
        // Expiry and forfeiture belong to apply_kernel_route_chunk_v1.
        // Signature admission can run even when the fold then refuses.
        take(&mut raw, 3 * 8)?;
        let stored = count(&mut raw, u32::from_le_bytes)?;
        if target != chunk.target || n != chunk.count || stored < usize::from(n) - 1 {
            return Ok(false);
        }
        if stored >= usize::from(n) {
            return Err(invalid());
        }
        for _ in 0..stored {
            let i = take(&mut raw, 1)?[0];
            let len = count(&mut raw, u32::from_le_bytes)?;
            dimensions(i, n, len)?;
            if i == chunk.index {
                return Ok(false);
            }
            let slot = &mut parts[usize::from(i)];
            if !slot.is_empty() {
                return Err(invalid());
            }
            *slot = take(&mut raw, len)?;
        }
        if !raw.is_empty() {
            return Err(invalid());
        }
    } else if chunk.count != 1 {
        return Ok(false);
    }
    parts[usize::from(chunk.index)] = &chunk.bytes;
    if parts.iter().map(|part| part.len()).sum::<usize>() > cap {
        return Ok(false);
    }
    // Match the validator before the fold checks the inner target. An
    // unsuccessful target check cannot refund an authorization already run.
    inspect(chunk.group, parts, |tag, header| match tag {
        105 | 109 => true,
        110 => judged(header),
        _ => false,
    })
}

impl ChunkBudget {
    pub fn admit_kernel(
        &self,
        carrier: Option<TransactionId>,
        route: Option<&Route>,
        chunk: &Chunk,
        signature: &[u8],
        judged: impl FnOnce(&[u8]) -> bool,
    ) -> Result<bool, NativeCoverageV1> {
        if self.exceeded() {
            return Ok(false);
        }
        self.bind(carrier, 113, &(chunk, signature))?;
        let Some(route) = route else {
            return self.charge(carrier, Ok(false));
        };
        let Some(cap) = route.ordinary_chunk_cap_v1(chunk) else {
            return self.charge(carrier, Ok(false));
        };
        let row = route.aux.get(&(TABLE, key(&chunk.opener, &chunk.group))).map(Vec::as_slice);
        self.charge(carrier, ordinary(row, chunk, cap, judged))
    }
}
