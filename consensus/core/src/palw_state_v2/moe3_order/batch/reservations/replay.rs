//! Reconcile the forward journal at the child on either replay edge. A single
//! edit may aggregate several releases, or change the same owner's cross-book
//! escrow repeatedly. Only keys touched by this delta are accumulated.
use super::*;
use kaspa_math::Uint256;

const BAD: PalwStateV2Error = DeltaMismatch("market reservation delta disagrees with order escrow");
type Checked<T> = Result<T, PalwStateV2Error>;

// Each component is a sum of at most usize::MAX bounded native rows.
// Avoid a false overflow when a large hold is released and re-added.
#[derive(Default, PartialEq)]
struct Total(u128, u128, Uint256);

impl Total {
    fn add(&mut self, row: Row) {
        self.0 += u128::from(row.0);
        self.1 += u128::from(row.1);
        self.2 = self.2 + Uint256::from_u128(row.2);
    }
}

#[derive(Default)]
struct Balance {
    // old aggregate + new orders = new aggregate + old orders
    left: Total,
    right: Total,
    last: Option<Row>,
    touched_order: bool,
}

fn read(raw: Option<&[u8]>) -> Checked<Row> {
    let Some(raw) = raw else { return Ok(Row::default()) };
    let value: Row = borsh::from_slice(raw).map_err(|_| BAD)?;
    if value == Row::default() {
        return Err(BAD);
    }
    Ok(value)
}

pub(in crate::palw_state_v2::moe3_order::batch) fn check(child: &PalwChainStateV2, entries: &[PalwDeltaEntryV2]) -> Checked<()> {
    let mut changes = BTreeMap::<Vec<u8>, Balance>::new();
    let mut profile = None;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key.starts_with(OPEN) {
            let p = match profile {
                Some(p) => p,
                None => {
                    let (_, _, p): Clock = child.kernel_route.as_ref().ok_or(BAD)?.aux_row(TABLE, CLOCK).ok_or(BAD)?;
                    profile = Some(p);
                    p
                }
            };
            for (raw, add) in [(old, false), (new, true)] {
                let Some(raw) = raw else { continue };
                let row: Pending = borsh::from_slice(raw).map_err(|_| BAD)?;
                // Derive the same keys, lot rounding and cash/atom units as
                // the writer. Do not count seller income or a refund as cash.
                let patch = modify(|_| Ok(Row::default()), p, row, true)?.ok_or(BAD)?;
                for (k, amount) in patch.common.into_iter().chain(patch.funds) {
                    let b = changes.entry(k).or_default();
                    b.touched_order = true;
                    if add { b.left.add(amount) } else { b.right.add(amount) }
                }
            }
        } else if key.starts_with(PREFIX) {
            if !recognizes(key) {
                return Err(BAD);
            }
            let before = read(old.as_deref())?;
            let after = read(new.as_deref())?;
            let b = changes.entry(key.clone()).or_default();
            if let Some(last) = b.last.replace(after) {
                if last != before {
                    return Err(BAD);
                }
            } else {
                b.left.add(before);
            }
        }
    }
    for (key, mut b) in changes {
        if !b.touched_order {
            return Err(BAD);
        }
        if let Some(last) = b.last {
            if selected_row(child.kernel_route.as_ref().ok_or(BAD)?, key)? != last {
                return Err(BAD);
            }
            b.right.add(last);
        }
        // A coalesced replacement may leave a price, count or aggregate
        // unchanged and therefore have no physical write for that key.
        if b.left != b.right {
            return Err(BAD);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    fn h(v: u64) -> Hash64 {
        Hash64::from_u64_word(v)
    }

    #[test]
    fn multi_book_replay_requires_every_cash_position_and_release_index_in_the_same_delta() {
        let p = Profile {
            activation_daa: 10,
            max_step_ms: 500,
            lot_atoms: 3,
            max_tick: 300,
            max_orders: 8,
            max_lots: 30,
            listing: None,
            mdc: None,
        };
        let owner = h(9);
        let order = |model, buy, lots| -> Pending { ((h(model), owner, 0, buy), (5, lots, 1000, PERIOD_MS), (22, false)) };
        let rows = [order(1, true, 3), order(2, true, 2), order(3, false, 4), order(3, false, 2)];
        let mut parent = PalwChainStateV2::genesis();
        let mut route = Route::new(palw_kernel_route_policy_v1(h(10), h(11)), None, Default::default());
        route.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&(1u64, 2u64, p)).unwrap());
        let mut before = Changes::new();
        for (i, row) in rows.iter().copied().enumerate() {
            rebuild(&mut before, p, row).unwrap();
            route.aux.insert((TABLE, index(OPEN, h(20 + i as u64))), borsh::to_vec(&row).unwrap());
        }
        for (key, value) in &before {
            route.aux.insert((TABLE, key.clone()), borsh::to_vec(value).unwrap());
        }
        route.rebuild_market_schedule().unwrap();
        parent.kernel_route = Some(route);
        let left = [1, 0, 0, 1];
        let changes = plan_execution(&parent, p, rows.into_iter().zip(left), None).unwrap();
        let mut entries = Vec::new();
        let mut write = |key: Vec<u8>, new: Option<Vec<u8>>| {
            let old = parent.kernel_route.as_ref().unwrap().aux.get(&(TABLE, key.clone())).cloned();
            entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new });
        };
        for (key, row) in changes {
            write(key, (row != Row::default()).then(|| borsh::to_vec(&row).unwrap()));
        }
        for (i, (mut row, lots)) in rows.into_iter().zip(left).enumerate() {
            row.1.1 = lots;
            write(index(OPEN, h(20 + i as u64)), (lots != 0).then(|| borsh::to_vec(&row).unwrap()));
        }
        let bytes = borsh::to_vec(&entries).unwrap();
        let reload = || borsh::from_slice::<Vec<PalwDeltaEntryV2>>(&bytes).unwrap();
        let mut child = parent.clone();
        for e in &entries {
            apply_delta_entry(&mut child, e, false).unwrap();
        }
        check(&child, &reload()).unwrap();
        let route = child.kernel_route.as_ref().unwrap();
        assert_eq!(selected_row(route, cash(owner)).unwrap().2, 500);
        assert_eq!(selected_row(route, account(h(3), owner)).unwrap().2, 3);
        for missing in [cash(owner), account(h(3), owner), market(h(2)), price(h(1), 5), TOTAL.to_vec(), index(OPEN, h(21))] {
            let mut cut = reload();
            cut.retain(|e| !matches!(e, PalwDeltaEntryV2::KernelRouteRow { key, .. } if *key == missing));
            assert!(check(&child, &cut).is_err());
        }
        let mut foreign = child.clone();
        foreign.kernel_route.as_mut().unwrap().aux.insert((TABLE, cash(owner)), borsh::to_vec(&(0u64, 0u64, 501u128)).unwrap());
        assert!(check(&foreign, &entries).is_err());
        for e in entries.iter().rev() {
            apply_delta_entry(&mut child, e, true).unwrap();
        }
        assert_eq!(child.state_root(), parent.state_root());
        for e in &entries {
            apply_delta_entry(&mut child, e, false).unwrap();
        }
        check(&child, &entries).unwrap();
    }
}
