//! Read the same ordered prefix as the native pre-object payout drain.
//! A pooled key can be reused immediately. Stop at its FIRST payable edge.
mod progress;
pub use progress::ServiceDrainProgressV1;

use super::{ConsensusApi, Hash64, Params, bad, io, stable};
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{
        PALW_V2_MAX_PAYOUTS_PER_BLOCK as WIDTH, PALW_V2_MAX_PENDING_PAYOUTS, PalwChainStateV2, PalwPayoutV2, palw_panel_payout_key_v1,
    },
    tx::TransactionOutput,
};

// A local history read bound, not a guarantee of payment by this height.
// A delayed row can be displaced by new earlier keys. Never guess its child.
const MAX_EDGES: usize = PALW_V2_MAX_PENDING_PAYOUTS.div_ceil(WIDTH);

pub(super) struct Queue {
    pub(super) row: PalwPayoutV2,
    prefix: Vec<PalwPayoutV2>,
    rank: Option<usize>,
}

impl Queue {
    pub(super) fn read(state: &PalwChainStateV2, recipient: Hash64) -> io::Result<Option<Self>> {
        let key = palw_panel_payout_key_v1(&recipient);
        let Some(&row) = state.pending_payout(&key) else { return Ok(None) };
        if row.payload != recipient || row.amount == 0 {
            return Err(bad("invalid native service payout row"));
        }
        Ok(Some(Self::from_rows(key, row, state.pending_payouts_iter().map(|(&id, &payout)| (id, payout)))))
    }

    fn from_rows(key: Hash64, row: PalwPayoutV2, rows: impl Iterator<Item = (Hash64, PalwPayoutV2)>) -> Self {
        let mut rank = None;
        let mut prefix = Vec::with_capacity(WIDTH);
        for (id, payout) in rows.take(WIDTH) {
            if id == key {
                rank = Some(prefix.len());
            }
            prefix.push(payout);
        }
        Self { row, prefix, rank }
    }

    /// Miner and validator outputs may precede the queue, and a bounty may
    /// follow it. The unique service output fixes the start of the entire run.
    pub(super) fn output_index(&self, outputs: &[TransactionOutput]) -> Option<usize> {
        let rank = self.rank?;
        let script = p2pkh_mldsa87_spk(&self.row.payload.as_bytes());
        let mut matches =
            outputs.iter().enumerate().filter(|(_, out)| out.value == self.row.amount && out.script_public_key == script);
        let (index, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let start = index.checked_sub(rank)?;
        let paid = outputs.get(start..start.checked_add(self.prefix.len())?)?;
        paid.iter()
            .zip(&self.prefix)
            .all(|(out, row)| out.value == row.amount && out.script_public_key == p2pkh_mldsa87_spk(&row.payload.as_bytes()))
            .then_some(index)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("service payout history page exhausted")]
struct PageBoundary;

fn saved_page(error: io::Error, saved: bool) -> io::Error {
    use crate::errors::consensus::{ConsensusError, HistoryReadV1};
    if saved && error.kind() == io::ErrorKind::WouldBlock && error.get_ref().is_some_and(|e| e.is::<PageBoundary>()) {
        ConsensusError::History(HistoryReadV1::Continue, "verified pending payout page".into()).into_history_io_v1()
    } else {
        error
    }
}

/// The allocation and its events are reopened by the caller. A checkpoint
/// names the last *pending* state, never the block paying that state. This
/// distinction matters when a pooled key is immediately reused for a new row.
fn first_payment(
    allocation: Hash64,
    mut queue: Queue,
    tip: Hash64,
    limit: usize,
    cursor: &mut Option<Hash64>,
    mut still_selected: impl FnMut(Hash64) -> io::Result<bool>,
    mut child_of: impl FnMut(Hash64) -> io::Result<Option<Hash64>>,
    mut selected_queue: impl FnMut(Hash64) -> io::Result<Option<Queue>>,
) -> io::Result<Option<(Hash64, Queue)>> {
    let mut parent = allocation;
    if let Some(saved) = *cursor {
        if saved == allocation || queue.rank.is_some() {
            return Err(bad("invalid service drain checkpoint"));
        }
        if still_selected(saved)? {
            let saved_queue = selected_queue(saved)?.ok_or_else(|| bad("retained pending payout disappeared"))?;
            if saved_queue.row != queue.row {
                return Err(bad("retained pending payout changed"));
            }
            parent = saved;
            queue = saved_queue;
        } else {
            // The immutable prefix detached. Restart from the verified
            // allocation, with no carry-over of the old branch's rank.
            *cursor = None;
        }
    }
    for _ in 0..limit {
        if parent == tip {
            return Ok(None);
        }
        let Some(child) = child_of(parent)? else { return Ok(None) };
        if child == parent || child == allocation || child == Hash64::default() {
            return Err(bad("invalid selected payout successor"));
        }
        if queue.rank.is_some() {
            return Ok(Some((child, queue)));
        }
        let Some(next) = selected_queue(child)? else { return Ok(None) };
        // Missing, changed or coalesced credit cannot be linked by matching
        // a later output with the old amount. Never advance past that edge.
        if next.row != queue.row {
            return Ok(None);
        }
        *cursor = Some(child);
        queue = next;
        parent = child;
    }
    if parent == tip { Ok(None) } else { Err(io::Error::new(io::ErrorKind::WouldBlock, PageBoundary)) }
}

pub(super) fn locate(
    native: &(impl ConsensusApi + ?Sized),
    params: &Params,
    tip: Hash64,
    epoch: super::Publication,
    allocation: Hash64,
    queue: Queue,
    profile: crate::palw_gc2::profile::Gc2Profile,
) -> io::Result<Option<(Hash64, Queue)>> {
    let limit = if queue.rank.is_some() { 1 } else { MAX_EDGES.min(profile.manifest().history.max_parent_reads as usize) };
    let recipient = queue.row.payload;
    let progress = if queue.rank.is_none() {
        let (book, pruning_point) = native.palw_service_drain_progress_v1()?;
        let key = progress::Key {
            genesis: params.genesis.hash,
            profile: profile.id(),
            allocation,
            recipient,
            amount: queue.row.amount,
            epoch: epoch.epoch,
            pruning_point,
        };
        Some((book, key, book.load(key)?))
    } else {
        None
    };
    let current = || -> io::Result<()> {
        if stable(native, tip)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some((_, key, _)) = progress
            && native.palw_service_drain_progress_v1()?.1 != key.pruning_point
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    };
    let mut cursor = progress.and_then(|(_, _, saved)| saved);
    current()?;
    let result = first_payment(
        allocation,
        queue,
        tip,
        limit,
        &mut cursor,
        |saved| Ok(native.palw_gc2_checked_ancestor_v1(saved, tip)? && native.palw_gc2_checked_ancestor_v1(allocation, saved)?),
        |parent| {
            current()?;
            native.palw_service_payment_child_v1(parent, tip)
        },
        |block| {
            let mut snapshot = None;
            native.palw_tb1_read_schedule_state(tip, block, &mut |state| {
                if snapshot.is_some() {
                    return Err(bad("repeated payout queue snapshot"));
                }
                let point = state.last_point().ok_or_else(|| bad("missing payout queue checkpoint"))?;
                if point.block != block || params.isolated_gc2_profile_at(point.daa_score).is_none_or(|p| p.id() != profile.id()) {
                    return Err(bad("payout queue checkpoint changed block or protocol"));
                }
                snapshot = Some(Queue::read(state, recipient)?);
                Ok(())
            })?;
            snapshot.ok_or_else(|| io::ErrorKind::WouldBlock.into())
        },
    );
    // Keep a verified prefix across an incomplete route lookup, never
    // across a mixed import or a hard failure. No lock spans a ledger read.
    current()?;
    if let Some((book, key, prior)) = progress
        && (cursor.is_some() || prior.is_some())
        && (result.is_ok() || result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock))
    {
        // A completed lookup often pays at the very next edge, leaving
        // its checkpoint unchanged. Let other recipients resume then.
        book.replace(key, prior, cursor, result.is_err())?;
        // A full table can decline admission and an overlapping lookup
        // can have replaced our checkpoint. Only schedule an immediate
        // continuation after confirming the saved, non-empty advance.
        if let Err(error) = result {
            let saved = cursor.is_some() && cursor != prior && book.load(key)? == cursor;
            return Err(saved_page(error, saved));
        }
    }
    result
}

#[cfg(test)]
mod tests;
