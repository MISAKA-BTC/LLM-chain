//! Read the same ordered prefix as the native pre-object payout drain.
//! A pooled key can be reused immediately. Stop at its FIRST payable edge.
use super::{ConsensusApi, Hash64, Params, bad, io, stable};
use crate::{
    ChainPath,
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

fn first_payment(
    mut parent: Hash64,
    mut queue: Queue,
    path: ChainPath,
    tip: Hash64,
    limit: usize,
    mut linked: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    mut selected_queue: impl FnMut(Hash64) -> io::Result<Option<Queue>>,
) -> io::Result<Option<(Hash64, Queue)>> {
    if !path.removed.is_empty() || path.added.len() > limit {
        return Ok(None);
    }
    if path.added.is_empty() && parent != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let mut children = path.added.into_iter().peekable();
    while let Some(child) = children.next() {
        if child == parent || !linked(parent, child)? {
            return Ok(None);
        }
        if queue.rank.is_some() {
            return Ok(Some((child, queue)));
        }
        if children.peek().is_none() {
            // The local history limit can be reached before the selected
            // tip. An unread suffix is not evidence that no payment exists.
            return if child == tip { Ok(None) } else { Err(io::ErrorKind::WouldBlock.into()) };
        }
        let Some(next) = selected_queue(child)? else { return Ok(None) };
        // Missing, changed or coalesced credit can never be linked by
        // matching a later output with the old amount.
        if next.row != queue.row {
            return Ok(None);
        }
        queue = next;
        parent = child;
    }
    Ok(None)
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
    let path = native.get_virtual_chain_from_block(allocation, Some(limit)).map_err(super::history_read)?;
    let recipient = queue.row.payload;
    first_payment(
        allocation,
        queue,
        path,
        tip,
        limit,
        |parent, child| {
            if stable(native, tip)? != epoch {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(native.get_selected_parent_hash(child).map_err(super::history_read)? == parent
                && native.palw_gc2_checked_ancestor_v1(child, tip)?)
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
    )
}

#[cfg(test)]
mod tests;
