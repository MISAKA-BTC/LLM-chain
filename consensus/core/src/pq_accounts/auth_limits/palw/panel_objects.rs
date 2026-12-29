//! The original Panel contracts use one signature per receipt, one per
//! signed window root, or one for a whole statement. Counting voters or
//! leaves instead would change the result. Issuer and fork checks remain
//! in the lifecycle reader and the selected-state validator.
use super::{
    KEY, PALW_LIFECYCLE_TX_VERSION_V2, Usage, collection, count, invalid,
    material::{signature, skip},
    seats, take,
};
use crate::{
    palw_batch_licence_v1 as batch, palw_panel_v2::PalwReceiptVerdictV2, palw_vertex_v1 as vertex, pq_accounts::auth_limits::Block,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};
use std::io;

const BOND: usize = 64 + 4;

fn bounded(body: &mut &[u8], max: usize) -> io::Result<usize> {
    let n = count(body, u32::from_le_bytes)?;
    if !(1..=max).contains(&n) {
        return Err(invalid());
    }
    Ok(n)
}

fn receipts(tag: u8, body: &mut &[u8]) -> io::Result<usize> {
    take(body, 64)?; // claim
    use crate::{palw_shard_licensing_v1 as shard, palw_tir_shard_v1 as tir};
    if tag == 41 {
        let total = u32::from_le_bytes(take(body, 4)?.try_into().map_err(|_| invalid())?);
        let index = u32::from_le_bytes(take(body, 4)?.try_into().map_err(|_| invalid())?);
        if !shard::palw_shard_count_in_range_v1(total) || index >= total {
            return Err(invalid());
        }
    }
    let part = if tag == 92 {
        let index = u16::from_le_bytes(take(body, 2)?.try_into().map_err(|_| invalid())?);
        if index >= tir::PALW_TIR_SHARD_MAX_SHARDS_V1 {
            return Err(invalid());
        }
        Some(index)
    } else {
        None
    };
    let n = count(body, u32::from_le_bytes)?;
    seats(n)?;
    if (tag == 41 && n > shard::PALW_SHARD_PART_MAX_RECEIPTS_V1) || (tag == 92 && n > tir::PALW_TIR_SHARD_PART_MAX_RECEIPTS_V1) {
        return Err(invalid());
    }
    for _ in 0..n {
        take(body, 64)?;
        skip::<PalwReceiptVerdictV2>(body)?;
        take(body, BOND + 8)?;
        signature(body)?;
        if let Some(index) = part
            && take(body, 2)? != index.to_le_bytes()
        {
            return Err(invalid());
        }
        if matches!(tag, 49 | 52 | 92) {
            take(body, 4)?; // segment mask signed with the receipt
        }
    }
    Ok(n)
}

fn window(body: &mut &[u8]) -> io::Result<usize> {
    let roots = bounded(body, batch::PALW_BATCH_LICENCE_MAX_ROOTS_V1)?;
    seats(roots)?;
    let mut listed = [false; batch::PALW_BATCH_LICENCE_MAX_ROOTS_V1];
    for present in &mut listed[..roots] {
        take(body, BOND + 2 * 8 + 64)?;
        let count = bounded(body, batch::PALW_RECEIPT_WINDOW_MAX_LEAVES_V1 as usize)?;
        signature(body)?;
        let leaves = collection(body, 64)?;
        *present = leaves != 0;
        if *present && leaves != count {
            return Err(invalid());
        }
    }
    // Entry proofs use the verified roots. No signature is checked for
    // each path, even when that path appears in a supplementary receipt.
    for _ in 0..bounded(body, batch::PALW_BATCH_LICENCE_MAX_ENTRIES_V1)? {
        take(body, 2 * 64)?;
        for _ in 0..bounded(body, batch::PALW_BATCH_LICENCE_MAX_SEATS_V1)? {
            take(body, 1)?;
            let root = u16::from_le_bytes(take(body, 2)?.try_into().map_err(|_| invalid())?);
            if usize::from(root) >= roots {
                return Err(invalid());
            }
            skip::<PalwReceiptVerdictV2>(body)?;
            take(body, 4 + 8 + 4)?;
            let path = collection(body, 64)?;
            if path > batch::PALW_RECEIPT_WINDOW_MAX_LEAVES_V1.ilog2() as usize || (listed[usize::from(root)] && path != 0) {
                return Err(invalid());
            }
        }
    }
    Ok(roots)
}

fn riders(body: &mut &[u8]) -> io::Result<usize> {
    take(body, 64)?;
    let n = bounded(body, crate::palw_capacity_s567_v1::PALW_RIDERS_MAX_V1)?;
    seats(n)?;
    for _ in 0..n {
        take(body, 2 + 3 * 64 + BOND)?;
        if collection(body, 1)? != KEY {
            return Err(invalid());
        }
        take(body, 6 * 64 + 8 + 4 + 8)?;
        signature(body)?;
    }
    Ok(n)
}

fn leaves(body: &mut &[u8]) -> io::Result<usize> {
    let n = count(body, u32::from_le_bytes)?;
    if n > vertex::PALW_VERTEX_MAX_LEAVES_V1 {
        return Err(invalid());
    }
    for _ in 0..n {
        skip::<vertex::PalwVertexLeafV1>(body)?;
    }
    Ok(n)
}

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    let checks = match tag {
        6 | 11 | 41 | 49 | 52 | 92 => receipts(tag, &mut body)?,
        // 56 is a block-valid skeleton, even with an empty vector. Both
        // palw_validate/panel and the fold refuse it before verification.
        // Its V3 receipts must not be treated as a licence. Scan the full
        // frame without allocation; only the native inputs are checked.
        56 => {
            take(&mut body, 64)?;
            skip::<Vec<crate::palw_panel_v2::PalwSeatReceiptV3>>(&mut body)?;
            0
        }
        18 => {
            take(&mut body, 64 + 4)?;
            skip::<crate::palw_step_refute::PalwTraceEventDisclosureV1>(&mut body)?;
            signature(&mut body)?;
            1
        }
        55 => {
            take(&mut body, 64)?;
            skip::<crate::palw_da_rcore_v1::PalwDaUnitV1>(&mut body)?;
            skip::<crate::palw_da_rcore_v1::PalwDaAnswerV1>(&mut body)?;
            take(&mut body, BOND)?;
            signature(&mut body)?;
            1
        }
        59 => window(&mut body)?,
        60 => {
            take(&mut body, BOND)?;
            if !(1..=crate::palw_audit_door_v1::PALW_AUDIT_RECEIPT_BATCH_MAX_ENTRIES_V1).contains(&collection(&mut body, 2 * 64)?) {
                return Err(invalid());
            }
            signature(&mut body)?;
            1
        }
        95 => riders(&mut body)?,
        100 => {
            take(&mut body, 2 + BOND + 2 * 8)?;
            if leaves(&mut body)? == 0 {
                return Err(invalid());
            }
            take(&mut body, 64)?;
            signature(&mut body)?;
            1
        }
        101 => {
            let mut widths = [0; 2];
            for n in &mut widths {
                take(&mut body, 2 + BOND + 2 * 8)?;
                *n = count(&mut body, u32::from_le_bytes)?;
                take(&mut body, 64)?;
                signature(&mut body)?;
            }
            for n in widths {
                let supplied = leaves(&mut body)?;
                if supplied != 0 && supplied != n {
                    return Err(invalid());
                }
            }
            2
        }
        102 | 103 => {
            take(&mut body, BOND + 64)?;
            if tag == 103 {
                take(&mut body, 2 * 8 + 32)?;
            }
            signature(&mut body)?;
            1
        }
        120 => {
            // Epoch output is checked against branch history, not signed
            // by the carrier. This does not enable a beacon policy.
            take(&mut body, 8 + 64)?;
            if collection(&mut body, 1)? > misaka_palw_panel::MAX_BEACON_PROOF_BYTES_V1 as usize {
                return Err(invalid());
            }
            0
        }
        _ => return Err(invalid()),
    };
    if !body.is_empty() {
        return Err(invalid());
    }
    if checks == 0 { Ok(Usage::default()) } else { seats(checks) }
}

impl Block {
    /// palw_accept can check an adapter before it takes the composite
    /// sizing slot and a vertex before publishing the watch observation.
    /// Reserve once in addition to admission, including on watch hits.
    pub fn reserve_panel_and_adapter_v1(&mut self, tx: &Transaction, watch: bool, adapter: bool) -> io::Result<()> {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(());
        }
        let Some(body) = tx.payload.strip_prefix(&PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes()) else { return Ok(()) };
        match body.first() {
            Some(100) if watch => self.reserve_ml_recheck(tx, 1),
            Some(94) if adapter => self.reserve_ml_recheck(tx, 1),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
