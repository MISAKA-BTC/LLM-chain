//! A refund and a service payment can share one recipient across
//! generations. Prove that the entire ordered run fits the actual queue
//! before touching the first balance. The parent drain has already run.
use super::*;
use crate::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_state_v2::PalwPayoutV2,
};

struct Addition {
    key: Hash64,
    recipient: Hash64,
    amount: u64,
    index: usize,
}

enum Basis<'a> {
    Live(&'a State),
    Replay(&'a [Entry], Option<&'a State>),
    // A dedicated input accepted on this cut can only be queued. A
    // pre-existing balance for its recipient may include other claims.
    Current(&'a State),
}

struct Run {
    additions: Vec<Addition>,
    _lease: Option<NativeDemandLeaseV1>,
}

fn credited(old: Option<PalwPayoutV2>, recipient: Hash64, amount: u64) -> io::Result<PalwPayoutV2> {
    if old.is_some_and(|p| p.payload != recipient) || amount == 0 {
        return Err(invalid());
    }
    let amount = old.map_or(0, |p| p.amount).checked_add(amount).ok_or_else(invalid)?;
    Ok(PalwPayoutV2 { payload: recipient, amount })
}

// One observed addition, in the same order as the writer. Matching
// the final amount alone would admit a transfer from an unrelated row.
pub(super) fn addition(
    entry: &Entry,
    key: Hash64,
    recipient: Hash64,
    amount: u64,
) -> io::Result<(Option<PalwPayoutV2>, PalwPayoutV2)> {
    let Entry::Payout { key: actual, old, new: Some(next) } = entry else { return Err(invalid()) };
    if *actual != key || credited(*old, recipient, amount)? != *next {
        return Err(invalid());
    }
    Ok((*old, *next))
}

impl Run {
    fn checked(before: &Accounts, after: &Accounts, basis: Basis<'_>) -> io::Result<Self> {
        let mut count = 0usize;
        visit(before, after, invalid, |_, _, _, _| {
            count = count.checked_add(1).ok_or_else(invalid)?;
            Ok(())
        })?;
        if let Basis::Replay(rows, _) = &basis
            && count != rows.len()
        {
            return Err(invalid());
        }
        let mut additions = Vec::new();
        if count == 0 {
            return Ok(Self { additions, _lease: None });
        }
        let bytes = count.checked_mul(std::mem::size_of::<Addition>()).ok_or_else(invalid)?;
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        additions.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        visit(before, after, invalid, |_, recipient, amount, _| {
            additions.push(Addition { key: palw_panel_payout_key_v1(&recipient), recipient, amount, index: additions.len() });
            Ok(())
        })?;
        if let Some(l) = &lease {
            l.materialized_v1();
        }

        // A flat, bounded workspace suffices. Check each key in original
        // instruction order, including nonadjacent uses. Never coalesce
        // the physical delta rows or change the order of the writer.
        additions.sort_unstable_by_key(|a| (a.key, a.index));
        let mut previous: Option<(Hash64, PalwPayoutV2)> = None;
        for a in &additions {
            let prior = previous.filter(|(key, _)| key == &a.key).map(|(_, p)| p);
            let (next, child) = match &basis {
                Basis::Replay(rows, child) => {
                    let (old, next) = addition(rows.get(a.index).ok_or_else(invalid)?, a.key, a.recipient, a.amount)?;
                    if prior.is_some() && old != prior {
                        return Err(invalid());
                    }
                    (next, *child)
                }
                Basis::Live(state) => {
                    let old = prior.or_else(|| state.pending_payout(&a.key).copied());
                    (credited(old, a.recipient, a.amount)?, None)
                }
                Basis::Current(state) => (credited(prior, a.recipient, a.amount)?, Some(*state)),
            };
            // Only the parent can drain on this edge. Later credits
            // may increase the row, but never consume these additions.
            if child.is_some_and(|s| s.pending_payout(&a.key).is_none_or(|p| p.payload != a.recipient || p.amount < next.amount)) {
                return Err(invalid());
            }
            previous = Some((a.key, next));
        }
        Ok(Self { additions, _lease: lease })
    }
}

pub(in super::super) fn enqueue(builder: &mut TransitionBuilder<'_>, before: &Accounts, after: &Accounts) -> Result<(), Error> {
    let mut run = Run::checked(before, after, Basis::Live(&builder.state)).map_err(origin::failure)?;
    run.additions.sort_unstable_by_key(|a| a.index);
    for a in &run.additions {
        builder.add_panel_payout(a.recipient, a.amount)?;
    }
    Ok(())
}

pub(in super::super) fn replay_selected(state: &State, before: &Accounts, after: &Accounts, rows: &[Entry]) -> io::Result<()> {
    Run::checked(before, after, Basis::Replay(rows, Some(state))).map(drop)
}

// Standalone upload projections receive two selected states and a supplied
// delta. Bind the verified docket increment to the parent and every later
// update of the recipient, just as full native replay does.
pub(in super::super) fn check_credit_edge(
    parent: &State,
    child: &State,
    delta: &PalwStateDeltaV2,
    credits: &[Entry],
) -> io::Result<()> {
    if credits.is_empty() {
        return Ok(());
    }
    crate::palw_state_v2::block_preparation::queue_drain_workspace_v2::check_replayed_payouts(parent, delta).map_err(|_| invalid())?;
    // Only track keys in this docket's already verified run. Other cases
    // may contribute between the parent drain, our refund and the tip.
    type Balance = (Hash64, Option<PalwPayoutV2>);
    let bytes = credits.len().checked_mul(std::mem::size_of::<Balance>()).ok_or_else(invalid)?;
    let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
    let mut balances = Vec::<Balance>::new();
    balances.try_reserve_exact(credits.len()).map_err(|_| io::ErrorKind::OutOfMemory)?;
    for credit in credits {
        let Entry::Payout { key, new: Some(_), .. } = credit else { return Err(invalid()) };
        balances.push((*key, parent.pending_payout(key).copied()));
    }
    if let Some(l) = &lease {
        l.materialized_v1();
    }
    balances.sort_unstable_by_key(|r| r.0);
    balances.dedup_by_key(|r| r.0);
    for event in &delta.entries {
        let Entry::Payout { key, old, new } = event else { continue };
        let Ok(index) = balances.binary_search_by_key(key, |r| r.0) else { continue };
        let pending = &mut balances[index].1;
        if *pending != *old {
            return Err(invalid());
        }
        match new {
            Some(row) => {
                if palw_panel_payout_key_v1(&row.payload) != *key
                    || row.amount == 0
                    || old.is_some_and(|p| p.payload != row.payload || p.amount >= row.amount)
                {
                    return Err(invalid());
                }
            }
            None if old.is_none() => return Err(invalid()),
            None => {} // Exact parent prefix checked above.
        }
        *pending = *new;
    }
    if balances.iter().any(|(key, expected)| child.pending_payout(key) != expected.as_ref()) {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn replay(before: &Accounts, after: &Accounts, rows: &[Entry]) -> io::Result<()> {
    Run::checked(before, after, Basis::Replay(rows, None)).map(drop)
}

pub(super) fn current(state: &State, book: &Book, after: &Accounts, at: Position) -> io::Result<()> {
    if !book.entries.is_empty() && book.times.clock != at.ms
        || book.entries.values().any(|e| e.parts.iter().any(|p| (p.accepted.block, p.accepted.ms) != (at.block, at.ms)))
        || book.releases.values().any(|r| r.accepted != at)
    {
        return Err(invalid());
    }
    Run::checked(&Accounts::new(), after, Basis::Current(state)).map(drop)
}
