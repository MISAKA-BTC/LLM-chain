//! Reconcile the forward journal at the child on either replay edge. A single
//! edit may aggregate several releases, or change the same owner's cross-book
//! escrow repeatedly. Only keys touched by this delta are accumulated.
use super::*;

const BAD: PalwStateV2Error = DeltaMismatch("market reservation delta disagrees with order escrow");
type Checked<T> = Result<T, PalwStateV2Error>;

// Rewind physical writes first. The planner can write an aggregate before
// or after OPEN, and may combine several makers into one edit. Only repeated
// writes need extra space, bounded by the number of journal entries.
struct Balance {
    running: Row,
    goal: Row,
    intermediate: Vec<Row>,
    touched_order: bool,
}

impl Balance {
    fn from_child(goal: Row) -> Self {
        Self { running: goal, goal, intermediate: Vec::new(), touched_order: false }
    }

    fn advance(&mut self, value: Row, complete: bool) {
        self.running = value;
        self.touched_order = true;
        // A partial maker is one OPEN edit. Its transient full removal
        // is private to the planner and cannot justify a persisted release.
        if complete && self.intermediate.last() == Some(&value) {
            self.intermediate.pop();
        }
    }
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
    for entry in entries.iter().rev() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if !key.starts_with(PREFIX) {
            continue;
        }
        if !recognizes(key) {
            return Err(BAD);
        }
        let before = read(old.as_deref())?;
        let after = read(new.as_deref())?;
        if let Some(b) = changes.get_mut(key) {
            if b.running != after {
                return Err(BAD);
            }
            b.intermediate.try_reserve(1).map_err(|_| {
                PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<Row>(
                    "market reservation replay",
                    "allocator refused intermediate holds",
                ))
            })?;
            b.intermediate.push(after);
            b.running = before;
        } else {
            let goal = selected_row(child.kernel_route.as_ref().ok_or(BAD)?, key.clone())?;
            if goal != after {
                return Err(BAD);
            }
            let mut b = Balance::from_child(goal);
            b.running = before;
            changes.insert(key.clone(), b);
        }
    }

    let mut profile = None;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if !key.starts_with(OPEN) {
            continue;
        }
        let route = child.kernel_route.as_ref().ok_or(BAD)?;
        let p = match profile {
            Some(p) => p,
            None => {
                let (_, _, p): Clock = route.aux_row(TABLE, CLOCK).ok_or(BAD)?;
                profile = Some(p);
                p
            }
        };
        for (raw, add) in [(old, false), (new, true)] {
            let Some(raw) = raw else { continue };
            let row: Pending = borsh::from_slice(raw).map_err(|_| BAD)?;
            // Derive the same keys, caps, lot rounding and units as admission.
            // An unchanged aggregate has no edit. Start from its child value.
            let patch = modify(
                |key| {
                    if let Some(b) = changes.get(&key.1) {
                        return Ok(b.running);
                    }
                    let value = selected_row(route, key.1.clone())?;
                    changes.insert(key.1.clone(), Balance::from_child(value));
                    Ok(value)
                },
                p,
                row,
                add,
            )?
            .ok_or(BAD)?;
            for (k, value) in patch.common.into_iter().chain(patch.funds) {
                changes.get_mut(&k).ok_or(BAD)?.advance(value, add || new.is_none());
            }
        }
    }
    if changes.values().any(|b| !b.touched_order || b.running != b.goal || !b.intermediate.is_empty()) {
        return Err(BAD);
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

        // Initial cash 2500 -> 1500 after the first partial maker -> 500.
        // A coalesced edit and the two physical writes are both legitimate.
        // The private release to 1000 before re-reserving the residual is not.
        let split = |key: Vec<u8>, value: Row| {
            let mut edits = reload();
            let i = edits.iter().position(|e| matches!(e, PalwDeltaEntryV2::KernelRouteRow { key: k, .. } if k == &key)).unwrap();
            let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut edits[i] else { unreachable!() };
            let intermediate = (value != Row::default()).then(|| borsh::to_vec(&value).unwrap());
            let end = std::mem::replace(new, intermediate.clone());
            edits.insert(i + 1, PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: intermediate, new: end });
            edits
        };
        check(&child, &split(cash(owner), (0, 0, 1500))).unwrap();
        for amount in [0, 1000, 2000, 3000] {
            assert!(check(&child, &split(cash(owner), (0, 0, amount))).is_err());
        }
        // The two sells release four lots then one, leaving one lot.
        check(&child, &split(account(h(3), owner), (0, 2, 6))).unwrap();
        assert!(check(&child, &split(account(h(3), owner), (0, 3, 9))).is_err());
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
