//! Court parts can arrive out of index order. Reuse the exact selected
//! prefix and bind the extra work to the carrier which completes it.
use super::super::{collection, material::skip};
use super::{
    BTreeMap, ChunkBudget, Hash64, NativeCoverageV1, NativeWireReaderV1, NativeWireScanV1, Pieces, SIG, TransactionId, invalid,
    signature, take,
};
use crate::{
    palw_constraint_stream_carriage_v1::PalwConstraintStreamMoveV1,
    palw_legacy_answer_chunks_v2 as legacy,
    palw_legacy_held_da_v2::{PalwLegacyHeldAnswerV2, PalwLegacyHeldUnitV2},
    palw_offence_v1::PalwOffenceKindV1,
    palw_state_v2::{PalwBondKeyV2, PalwBondStatusV2, PalwChainStateV2, PalwConsensusObjectV2 as Object},
    palw_terminal_carriage_v1 as terminal,
};
use std::io;

pub(in crate::pq_accounts::auth_limits::palw) fn part(tag: u8, body: &mut &[u8]) -> io::Result<()> {
    take(body, 64)?;
    let (width, limit) = match tag {
        161 => {
            skip::<PalwLegacyHeldUnitV2>(body)?;
            (usize::from(legacy::PALW_LEGACY_ANSWER_MAX_CHUNKS_V2), legacy::PALW_LEGACY_ANSWER_CHUNK_BYTES_V2)
        }
        163 => (terminal::PALW_TERMINAL_MAX_PARTS_V1, terminal::PALW_TERMINAL_PART_BYTES_V1),
        _ => return Err(invalid()),
    };
    skip::<(PalwBondKeyV2, Hash64)>(body)?;
    if usize::from(take(body, 1)?[0]) >= width || !(1..=limit as usize).contains(&collection(body, 1)?) {
        return Err(invalid());
    }
    Ok(())
}

fn assembled<'a, const N: usize>(
    parts: &'a BTreeMap<u8, Vec<u8>>,
    index: u8,
    bytes: &'a [u8],
    n: usize,
    total: u64,
) -> io::Result<NativeWireReaderV1<Pieces<'a, N>>> {
    let mut rows = [&[][..]; N];
    let mut len = 0u64;
    for (i, row) in rows.get_mut(..n).ok_or_else(invalid)?.iter_mut().enumerate() {
        *row = if i == usize::from(index) { bytes } else { parts.get(&(i as u8)).ok_or_else(invalid)?.as_slice() };
        len = len.checked_add(row.len() as u64).ok_or_else(invalid)?;
    }
    if len != total {
        return Err(invalid());
    }
    Ok(NativeWireReaderV1::new(Pieces(rows.into_iter()), len))
}

fn answer(pending: &legacy::PalwPendingLegacyAnswerV2, chunk: &legacy::PalwLegacyAnswerChunkV2) -> io::Result<bool> {
    pending.check_chunk(chunk).map_err(|_| invalid())?;
    let d = &pending.declaration;
    let n = d.chunk_digests.len();
    if pending.parts.len() + 1 != n {
        return Ok(false);
    }
    let mut r = assembled::<{ legacy::PALW_LEGACY_ANSWER_MAX_CHUNKS_V2 as usize }>(
        &pending.parts,
        chunk.index,
        &chunk.bytes,
        n,
        d.total_bytes,
    )?;
    <(u16, Hash64, PalwLegacyHeldUnitV2, crate::palw_step_leg::PalwStepBindingV2, PalwLegacyHeldAnswerV2, PalwBondKeyV2)>::scan_native_wire_v1(&mut r)?;
    signature(&mut r)?;
    Ok(true)
}

fn evidence(pending: &terminal::PalwPendingTerminalV1, part: &terminal::PalwTerminalPartV1) -> io::Result<bool> {
    pending.check_part(part).map_err(|_| invalid())?;
    let d = &pending.declaration;
    let n = d.part_digests.len();
    if pending.parts.len() + 1 != n || d.kind != PalwOffenceKindV1::PanelFalseValidV2 {
        return Ok(false);
    }
    let mut r = assembled::<{ terminal::PALW_TERMINAL_MAX_PARTS_V1 }>(&pending.parts, part.index, &part.bytes, n, d.total_bytes)?;
    // Full, Segmented and Windowed all carry one signature in the inner
    // receipt. The contradiction, prompt opening and optional path do not
    // introduce another check. Full adjudication is still the original's.
    <(u16, Hash64, PalwBondKeyV2)>::scan_native_wire_v1(&mut r)?;
    if r.byte()? > 2 {
        return Err(invalid());
    }
    <(Hash64, crate::palw_panel_v2::PalwReceiptVerdictV2, PalwBondKeyV2, u64)>::scan_native_wire_v1(&mut r)?;
    if r.word()? as usize != SIG {
        return Err(invalid());
    }
    r.skip(SIG as u64)?;
    Ok(true)
}

fn delegated(state: &PalwChainStateV2, movement: &PalwConstraintStreamMoveV1) -> bool {
    let signer = movement.authorization_bond_v1();
    signer != movement.reserver
        && state.staged_bundle_contract_v1(movement.claim).is_some_and(|contract| {
            signer == contract.claim.producer
                && contract
                    .producer_custodian
                    .and_then(|key| state.bond(&key))
                    .is_some_and(|bond| matches!(bond.status, PalwBondStatusV2::Active))
        })
}

impl ChunkBudget {
    pub fn admit_court(
        &self,
        carrier: Option<TransactionId>,
        state: &PalwChainStateV2,
        object: &Object,
    ) -> Result<bool, NativeCoverageV1> {
        let needed = match object {
            Object::LegacyHeldAnswerChunkV2 { chunk } => {
                self.bind(carrier, 161, chunk)?;
                state.legacy_answer_pending_v2(&chunk.key()).ok_or_else(invalid).and_then(|row| answer(row, chunk))
            }
            Object::ObjectiveEvidenceChunkV1 { part } => {
                self.bind(carrier, 163, part)?;
                state.terminal_pending_v1(&(part.claim, part.reserver)).ok_or_else(invalid).and_then(|row| evidence(row, part))
            }
            Object::PublicCourtStreamMoveV1 { movement } => {
                self.bind(carrier, 167, movement)?;
                // The primary may succeed. Never release the fallback
                // reservation based on the result or a cached answer.
                Ok(delegated(state, movement))
            }
            _ => return Ok(true),
        };
        if self.exceeded() {
            return Ok(false);
        }
        self.charge(carrier, needed)
    }
}

#[cfg(test)]
mod tests;
