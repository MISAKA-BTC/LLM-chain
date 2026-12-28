//! Derived, branch-local search keys. OPEN and RUN remain the only sources
//! for order deadlines. No new table, journal entry or serialized field.
use super::*;

type Updates = BTreeMap<Hash64, (Listing, Listing)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Schedule {
    market: BTreeSet<(Hash64, Hash64)>,
    owner: BTreeSet<(Hash64, Hash64)>,
    time: BTreeSet<(u64, Hash64)>,
    daa: BTreeSet<(u64, Hash64)>,
}
crate::palw_native_resource_v1::native_struct!(Schedule; market, owner, time, daa);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Placement {
    model: Hash64,
    owner: Hash64,
    order: Hash64,
    expiry: Option<(u64, u64)>,
}

pub(crate) fn is_open(table: u8, key: &[u8]) -> bool {
    table == TABLE && key.starts_with(OPEN)
}

impl Placement {
    fn from_order(route: &Route, order: Hash64, row: Pending) -> ResultV<Self> {
        let model = row.0.0;
        let expiry = if row.0.2 == CONTINUOUS {
            let (clock, _): State = read(route, RUN, model)?.ok_or_else(bad)?;
            if clock.model != model || clock.settled != ROUNDS {
                return Err(bad());
            }
            // The signed elapsed deadline may be u64::MAX. An absolute
            // instant beyond the clock domain can never be strictly past.
            Some((clock.opened.saturating_add(row.1.3), row.2.0))
        } else {
            None
        };
        Ok(Self { model, owner: row.0.1, order, expiry })
    }
}

impl Schedule {
    fn contains(&self, key: Placement) -> bool {
        self.market.contains(&(key.model, key.order))
            && self.owner.contains(&(key.owner, key.order))
            && key.expiry.is_none_or(|(time, daa)| self.time.contains(&(time, key.order)) && self.daa.contains(&(daa, key.order)))
    }

    fn insert(&mut self, key: Placement) -> ResultV<()> {
        let market = (key.model, key.order);
        let owner = (key.owner, key.order);
        if self.market.contains(&market)
            || self.owner.contains(&owner)
            || key.expiry.is_some_and(|(time, daa)| self.time.contains(&(time, key.order)) || self.daa.contains(&(daa, key.order)))
        {
            return Err(bad());
        }
        self.market.insert(market);
        self.owner.insert(owner);
        if let Some((time, daa)) = key.expiry {
            self.time.insert((time, key.order));
            self.daa.insert((daa, key.order));
        }
        Ok(())
    }

    fn remove(&mut self, key: Placement) {
        self.market.remove(&(key.model, key.order));
        self.owner.remove(&(key.owner, key.order));
        if let Some((time, daa)) = key.expiry {
            self.time.remove(&(time, key.order));
            self.daa.remove(&(daa, key.order));
        }
    }

    fn market_ids(&self, model: Hash64) -> impl Iterator<Item = Hash64> + '_ {
        self.market.range((model, Hash64::default())..=(model, Hash64::from_bytes([255; 64]))).map(|&(_, key)| key)
    }

    fn expired_ids(&self, now: u64, daa: u64) -> BTreeSet<Hash64> {
        // Both endpoints are inclusive. The union removes a double expiry
        // and restores raw order-ID order before a reservation is touched.
        self.time.range(..(now, Hash64::default())).chain(self.daa.range(..(daa, Hash64::default()))).map(|&(_, key)| key).collect()
    }

    fn check_count(&self, p: Profile, count: usize) -> ResultV<()> {
        if count > p.max_orders as usize
            || self.market.len() != count
            || self.owner.len() != count
            || self.time.len() != self.daa.len()
            || self.time.len() > count
        {
            return Err(bad());
        }
        Ok(())
    }
}

impl crate::palw_kernel_route_v1::PalwKernelRouteStateV1 {
    // Run only once all rows have arrived and the normal snapshot checks
    // have succeeded. OPEN may precede RUN in snapshots and served pages.
    pub(crate) fn rebuild_market_schedule(&mut self) -> io::Result<()> {
        let mut schedule = Schedule::default();
        let invalid = |_| io::Error::new(io::ErrorKind::InvalidData, "invalid selected order schedule");
        for (key, raw) in entries(self, OPEN) {
            let order = id(key).map_err(invalid)?;
            let row = decode(raw).map_err(invalid)?;
            schedule.insert(Placement::from_order(self, order, row).map_err(invalid)?).map_err(invalid)?;
        }
        self.market_schedule = schedule;
        Ok(())
    }

    // Called by the ordinary writer and by the symmetric delta installer
    // before replacing the raw row. A partial fill only changes remaining
    // quantity. A replacement cancels one ID and introduces a different ID.
    pub(crate) fn update_market_schedule(&mut self, key: &(u8, Vec<u8>), new: Option<&[u8]>) -> ResultV<()> {
        if !is_open(key.0, &key.1) {
            return Ok(());
        }
        let order = id(&key.1[OPEN.len()..])?;
        let placement = |bytes: &[u8]| Placement::from_order(self, order, decode(bytes)?);
        let before = self.aux.get(key).map(|v| placement(v)).transpose()?;
        let after = new.map(placement).transpose()?;
        if before.is_some_and(|old| !self.market_schedule.contains(old)) {
            return Err(bad());
        }
        match (before, after) {
            (None, Some(next)) => self.market_schedule.insert(next)?,
            (Some(old), None) => self.market_schedule.remove(old),
            (Some(old), Some(next)) if old != next => return Err(bad()),
            _ => (),
        }
        Ok(())
    }
}

fn original(route: &Route, key: Hash64) -> ResultV<Pending> {
    let row = read::<Pending>(route, OPEN, key)?.ok_or_else(bad)?;
    if !route.market_schedule.contains(Placement::from_order(route, key, row)?) {
        return Err(bad());
    }
    Ok(row)
}

/// Look up all of this owner's holds, including bids locked on other
/// markets. The order ID suffix preserves the original OPEN byte order.
pub(super) fn owner_orders(
    route: &Route,
    p: Profile,
    owner: Hash64,
) -> ResultV<impl Iterator<Item = ResultV<(Hash64, Pending)>> + '_> {
    route.market_schedule.check_count(p, reservations::route_count(route))?;
    let keys = route.market_schedule.owner.range((owner, Hash64::default())..=(owner, Hash64::from_bytes([255; 64])));
    Ok(keys.map(move |&(_, key)| {
        let row = original(route, key)?;
        if row.0.1 != owner {
            return Err(bad());
        }
        Ok((key, row))
    }))
}

/// Resolve only originals in the requested market. Other markets may
/// contribute to the global cap but cannot change this book's FIFO order.
pub(super) fn market_orders(
    route: &Route,
    p: Profile,
    model: Hash64,
) -> ResultV<impl Iterator<Item = ResultV<(Hash64, Pending)>> + '_> {
    route.market_schedule.check_count(p, reservations::route_count(route))?;
    Ok(route.market_schedule.market_ids(model).map(move |key| {
        let row = read::<Pending>(route, OPEN, key)?.ok_or_else(bad)?;
        if row.0.0 != model {
            return Err(bad());
        }
        Ok((key, row))
    }))
}

/// Template preview subtracts known global slot releases without freeing
/// a single actual hold. Releases in the target book are projected there.
pub(super) fn retiring_elsewhere(route: &Route, p: Profile, target: Hash64, now: u64, daa: u64) -> ResultV<usize> {
    route.market_schedule.check_count(p, reservations::route_count(route))?;
    let mut clocks = ExpiryClocks::default();
    let mut count = 0;
    for key in route.market_schedule.expired_ids(now, daa) {
        let row = original(route, key)?;
        if row.0.0 != target {
            if !clocks.expired(&row, daa, |id| Ok(state(route, id, now)?.ok_or_else(bad)?.0))? {
                return Err(bad());
            }
            count += 1;
        }
    }
    Ok(count)
}

pub(super) fn visit_due(
    selected: &PalwChainStateV2,
    p: Profile,
    updates: &Updates,
    now: u64,
    daa: u64,
    mut inspect: impl FnMut(Hash64, Pending) -> ResultV<()>,
) -> ResultV<()> {
    let route = db(selected)?;
    let index = &route.market_schedule;
    index.check_count(p, open_count(selected))?;
    let mut due = index.expired_ids(now, daa);
    for (&model, (old, next)) in updates {
        if old.settled != next.settled {
            due.extend(index.market_ids(model));
        }
    }
    for key in due {
        let row = original(route, key)?;
        if let Some((old, next)) = updates.get(&row.0.0) {
            if old.settled == next.settled || slot(*old) != row.0.2 {
                return Err(bad());
            }
        } else if row.0.2 != CONTINUOUS {
            return Err(bad());
        }
        inspect(key, row)?;
    }
    Ok(())
}

// Previous reader retained as a regression oracle only.
#[cfg(test)]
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

#[cfg(test)]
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
    let schedule = &route.market_schedule;
    schedule.check_count(p, reservations::route_count(route))?;
    let mut continuous = 0;
    let mut seen = 0;
    for (suffix, raw) in entries(route, OPEN) {
        if seen >= schedule.market.len() {
            return Err(bad());
        }
        let row = decode(raw)?;
        let placement = Placement::from_order(route, id(suffix)?, row)?;
        if !schedule.contains(placement) {
            return Err(bad());
        }
        if placement.expiry.is_some() {
            if row.2.0 < tip {
                return Err(bad());
            }
            continuous += 1;
        }
        seen += 1;
    }
    if seen != schedule.market.len() || continuous != schedule.daa.len() {
        return Err(bad());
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
