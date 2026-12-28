//! RANK is the existing order-ID index of live continuous orders. Auction
//! orders have no entry and cannot expire before clearing. Never carry a
//! decoded index across a block, an undo or a checkpoint installation.
use super::*;

type Updates = BTreeMap<Hash64, (Listing, Listing)>;

pub(super) fn visit(
    selected: &PalwChainStateV2,
    p: Profile,
    updates: &Updates,
    mut inspect: impl FnMut(Hash64, Pending) -> ResultV<()>,
) -> ResultV<()> {
    let route = db(selected)?;
    let count = open_count(selected);
    if count > p.max_orders as usize {
        return Err(bad());
    }
    // A closing auction needs its originals. Dense books favour a single
    // sequential pass over repeated point lookups. This cutoff only selects
    // a reader, never a different set of orders eligible for release.
    let sparse_limit = count / 4;
    if !updates.is_empty()
        && updates.values().all(|(old, next)| old.settled == next.settled)
        && entries(route, RANK).take(sparse_limit + 1).count() <= sparse_limit
    {
        return ranked(route, p, updates, count, &mut inspect);
    }
    let mut seen = 0;
    for (key, raw) in entries(route, OPEN) {
        if seen >= count {
            return Err(bad());
        }
        inspect(id(key)?, decode(raw)?)?;
        seen += 1;
    }
    if seen != count {
        return Err(bad());
    }
    Ok(())
}

fn ranked(
    route: &Route,
    p: Profile,
    updates: &Updates,
    count: usize,
    inspect: &mut impl FnMut(Hash64, Pending) -> ResultV<()>,
) -> ResultV<()> {
    // Reconcile with the independent per-market reservation index. A lost
    // rank must not silently leave the affected market's cash locked.
    let mut volumes = BTreeMap::new();
    let mut available = 0u128;
    for (i, (key, raw)) in entries(route, reservations::MARKET).enumerate() {
        let model = id(key)?;
        let (registered, genesis, atoms): (u64, u64, u128) = borsh::from_slice(raw).map_err(|_| bad())?;
        let lots = registered.max(genesis);
        if i >= count || atoms != 0 || lots == 0 || lots > p.max_lots || registered.min(genesis) != 0 {
            return Err(bad());
        }
        available = available.checked_add(u128::from(lots)).ok_or_else(bad)?;
        if !updates.contains_key(&model) {
            if volumes.len() >= count / 4 {
                return Err(bad());
            }
            volumes.insert(model, (registered != 0, lots));
        }
    }
    if available < count as u128 || (count == 0) != entries(route, OPEN).next().is_none() {
        return Err(bad());
    }
    // Both key suffixes are the raw order ID, so this is the same relative
    // release order as OPEN even when several markets share one cash owner.
    for (suffix, raw) in entries(route, RANK) {
        let key = id(suffix)?;
        let (priority, original, _): Rank = borsh::from_slice(raw).map_err(|_| bad())?;
        let row = read::<Pending>(route, OPEN, key)?.ok_or_else(bad)?;
        let (registered, left) = volumes.get_mut(&row.0.0).ok_or_else(bad)?;
        if row.0.2 != CONTINUOUS || row.2.1 != *registered || row.1.1 == 0 || row.1.1 > original || priority == 0 {
            return Err(bad());
        }
        *left = left.checked_sub(row.1.1).ok_or_else(bad)?;
        inspect(key, row)?;
    }
    if volumes.values().any(|(_, left)| *left != 0) {
        return Err(bad());
    }
    Ok(())
}

// The caller has already rebuilt reservation totals, ranks and histories
// from OPEN. Listing orders stay reserved until their own clearing even
// after their DAA deadline. Continuous orders must already have retired.
pub(in crate::palw_state_v2::moe3_order::batch) fn check_deadlines(route: &Route, p: Profile, tip: u64) -> ResultV<()> {
    for (i, (suffix, _)) in entries(route, RANK).enumerate() {
        if i >= p.max_orders as usize {
            return Err(bad());
        }
        let row = read::<Pending>(route, OPEN, id(suffix)?)?.ok_or_else(bad)?;
        if row.0.2 != CONTINUOUS || row.2.0 < tip {
            return Err(bad());
        }
    }
    Ok(())
}

// The terminal history alone cannot say whether this order was actually
// past either deadline. Undo and redo both have the original OPEN row and
// the selected child clock. A partial fill cannot revive an expired maker.
pub(in crate::palw_state_v2::moe3_order::batch) fn check_replayed_expiry(
    child: &PalwChainStateV2,
    point: PalwBlockContextV2,
    key: Hash64,
    row: Pending,
    removed: bool,
) -> ResultV<()> {
    let route = db(child)?;
    let (origin, current, profile): Clock = route.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
    if profile.listing.is_none() {
        return Err(bad());
    }
    let now = current.checked_sub(origin).ok_or_else(bad)?;
    let expired = ExpiryClocks::default().expired(&row, point.daa_score, |model| Ok(state(route, model, now)?.ok_or_else(bad)?.0))?;
    if removed {
        let history = read::<History>(route, HISTORY, key)?.ok_or_else(bad)?;
        let (model, owner, _, buy) = row.0;
        if history.0 != (model, owner, buy, row.1.0)
            || !matches!(history.2.3, 1..=3)
            || (history.2.3 == 3) != expired
            || (expired && history.1.1.checked_add(row.1.1) != Some(history.1.0))
        {
            return Err(bad());
        }
    } else if expired {
        return Err(bad());
    }
    Ok(())
}
