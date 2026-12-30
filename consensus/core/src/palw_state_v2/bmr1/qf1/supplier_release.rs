//! An original GC2CRT03 response lease and the native expiry queue have
//! independent clocks. The DAA sweep precedes selected Court updates.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected supplier release schedule")
}

// There is exactly one way to revisit a held supplier. Unlike Miner and
// Panel it never has a shortened notice-only expiry.
pub(in crate::palw_state_v2) fn check_supplier_schedule(
    route: &Route,
    claim: Hash64,
    end: u64,
    held: bool,
    locked: bool,
) -> io::Result<()> {
    let queued = route.aux.get(&(TABLE, expiry(end, claim, SUPPLIER))).map(|v| borsh::from_slice::<bool>(v)).transpose()?;
    let deferred = route.aux.get(&(TABLE, deferred_key(claim, SUPPLIER))).map(|v| borsh::from_slice::<u64>(v)).transpose()?;
    match (held, queued, deferred) {
        (true, Some(true), None) => Ok(()),
        (true, None, Some(at)) if at == end => Ok(()),
        (false, None, None) if locked => Ok(()),
        _ => Err(invalid()),
    }
}

// Snapshot reads know the correct expiry per contract, but a lookup by
// that key alone cannot exclude another expiry for the same supplier.
pub(in crate::palw_state_v2) fn check_supplier_expiries(route: &Route, mut tracked: impl FnMut(Hash64) -> bool) -> io::Result<()> {
    let prefix = row(EXPIRY, &[]);
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.clone())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(&prefix))
    {
        let suffix = &key[prefix.len()..];
        if suffix.len() != 73 || suffix[72] != SUPPLIER {
            continue;
        }
        let claim = Hash64::from_bytes(suffix[8..72].try_into().map_err(|_| invalid())?);
        if !tracked(claim) {
            continue;
        }
        let c: Contract = route.aux_row(TABLE, &row(SUPPLIER, claim.as_byte_slice())).ok_or_else(invalid)?;
        if *key != expiry(c.deadline, claim, SUPPLIER) || !borsh::from_slice::<bool>(raw)? {
            return Err(invalid());
        }
    }
    Ok(())
}

// Only use this on an installed tip. During the fold the early sweep
// and late Court observation can legitimately see different clocks.
pub(in crate::palw_state_v2) fn check_supplier_tip(route: &Route, claim: Hash64, end: u64, now: u64) -> io::Result<()> {
    if route.aux.contains_key(&(TABLE, expiry(end, claim, SUPPLIER))) != (now < end) {
        return Err(invalid());
    }
    Ok(())
}

// At the first selected lock the ordinary sweep may already have moved
// this exact duty to the retry queue. Reconsider only that duty, after its
// final receipts. Other holds continue to use the existing fair cursor.
pub(in crate::palw_state_v2) fn revisit_supplier_at_lock(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let c: Contract = read(&b.state, row(SUPPLIER, claim.as_byte_slice()))?.ok_or(INVALID)?;
    let retry = deferred_key(claim, SUPPLIER);
    let Some(at) = read::<u64>(&b.state, retry.clone())? else {
        return if now < c.deadline { Ok(()) } else { Err(INVALID) };
    };
    if now < c.deadline || at != c.deadline || !b.state.qf1_has_post_final_contract(claim) {
        return Err(INVALID);
    }
    if !still_owed(&b.state, claim, SUPPLIER, c)? {
        release(b, claim, SUPPLIER, c)?;
        b.write_kernel_row(TABLE, retry, None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn supplier_schedule_retains_one_original_retry_until_both_cuts() {
        let h = Hash64::from_u64_word;
        let claim = h(3);
        let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let due = (TABLE, expiry(100, claim, SUPPLIER));
        let retry = (TABLE, deferred_key(claim, SUPPLIER));
        let check = |r: &Route, held, locked| check_supplier_schedule(r, claim, 100, held, locked).is_ok();
        assert!(!check(&r, true, false));
        r.aux.insert(due.clone(), borsh::to_vec(&false).unwrap());
        assert!(!check(&r, true, false));
        r.aux.insert(due.clone(), borsh::to_vec(&true).unwrap());
        assert!(check(&r, true, false));
        assert!(check(&r, true, true));
        assert!(!check(&r, false, true));
        assert!(check_supplier_tip(&r, claim, 100, 99).is_ok());
        assert!(check_supplier_tip(&r, claim, 100, 100).is_err());
        r.aux.insert(retry.clone(), borsh::to_vec(&100u64).unwrap());
        assert!(!check(&r, true, true));
        r.aux.remove(&due);
        assert!(check_supplier_tip(&r, claim, 100, 99).is_err());
        assert!(check_supplier_tip(&r, claim, 100, 100).is_ok());
        let extra = (TABLE, expiry(101, claim, SUPPLIER));
        r.aux.insert(extra.clone(), borsh::to_vec(&true).unwrap());
        assert!(check_supplier_expiries(&r, |c| c == claim).is_err());
        assert!(check_supplier_expiries(&r, |c| c != claim).is_ok());
        r.aux.remove(&extra);
        assert!(check(&r, true, false));
        assert!(check(&r, true, true));
        assert!(!check(&r, false, true));
        r.aux.insert(retry.clone(), borsh::to_vec(&101u64).unwrap());
        assert!(!check(&r, true, true));
        r.aux.remove(&retry);
        assert!(!check(&r, false, false));
        assert!(check(&r, false, true));
        r.aux.insert(retry, borsh::to_vec(&100u64).unwrap());
        assert!(check(&r, true, false));
    }
}

// The journal is in forward order both before undo and after redo.
// Require the native pointer removal and the corresponding queue removal
// on the very same edge. A jump over both cuts can enqueue and dequeue
// the retry in one update.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Reserve,
    Enqueue,
    Dequeue,
    Defer,
    Release,
    Retire,
}

fn valid_steps(steps: &[Step], now: u64, end: u64, created: bool, held: bool, lock_in_block: bool) -> bool {
    use Step::*;
    match steps {
        [Reserve, Enqueue] => created && now < end && held,
        [Dequeue, Defer] => !created && now >= end && held,
        [Release, Dequeue] => !created && now >= end && !held && !lock_in_block,
        [Release, Retire] => !created && now >= end && !held,
        [Dequeue, Defer, Release, Retire] => !created && now >= end && !held && lock_in_block,
        _ => false,
    }
}

pub(in crate::palw_state_v2) fn check_supplier_edges(
    state: &PalwChainStateV2,
    delta: &crate::palw_state_v2::PalwStateDeltaV2,
) -> io::Result<()> {
    use crate::palw_state_v2::{PalwDeltaEntryV2 as Entry, qf1_terminal_court::selected_v3};
    use Step::*;
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut events = std::collections::BTreeMap::<Hash64, Vec<Step>>::new();
    for e in &delta.entries {
        let Entry::KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
        let insert = new.is_some();
        let (bytes, step) = if crate::palw_bmr1::is_duty_pointer(TABLE, key) && key[1] == Duty::Qf1Supplier.tag() {
            (&key[2..66], if insert { Reserve } else { Release })
        } else if let Some((&tag, suffix)) = key.strip_prefix(PREFIX).and_then(|p| p.split_first()) {
            match tag {
                EXPIRY if suffix.len() == 73 && suffix[72] == SUPPLIER => (&suffix[8..72], if insert { Enqueue } else { Dequeue }),
                DEFERRED_RELEASE if suffix.len() == 65 && suffix[64] == SUPPLIER => {
                    (&suffix[..64], if insert { Defer } else { Retire })
                }
                _ => continue,
            }
        } else {
            continue;
        };
        let claim = Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?);
        if !selected_v3::tracks_supplier(route, claim) {
            continue;
        }
        let c: Contract = route.aux_row(TABLE, &row(SUPPLIER, claim.as_byte_slice())).ok_or_else(invalid)?;
        let raw = old.as_ref().or(new.as_ref()).ok_or_else(invalid)?;
        if old.is_some() == insert
            || !match step {
                Reserve | Release => {
                    *key == Duty::Qf1Supplier.key(claim, c.bond)
                        && borsh::from_slice::<(PalwBondKeyV2, u64)>(raw)? == (c.bond, c.index)
                }
                Enqueue | Dequeue => *key == expiry(c.deadline, claim, SUPPLIER) && borsh::from_slice::<bool>(raw)?,
                Defer | Retire => borsh::from_slice::<u64>(raw)? == c.deadline,
            }
        {
            return Err(invalid());
        }
        let list = events.entry(claim).or_default();
        if list.len() >= 4 {
            return Err(invalid());
        }
        list.push(step);
    }
    for (claim, steps) in events {
        let row = state.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let end = state.qf1_deadlines(claim).and_then(|clock| clock.liability_until.checked_add(1)).ok_or_else(invalid)?;
        let held = state.gc2_court_material_account_v3(claim)?.and_then(|a| a.responses).ok_or_else(invalid)?.held;
        if !valid_steps(
            &steps,
            delta.point.daa_score,
            end,
            row.original.block == delta.point.block,
            held,
            row.locked.is_some_and(|p| p.block == delta.point.block),
        ) {
            return Err(invalid());
        }
    }
    Ok(())
}

#[test]
fn supplier_release_replays_height_first_lock_first_and_coincident_cuts() {
    use Step::*;
    assert!(valid_steps(&[Reserve, Enqueue], 99, 100, true, true, false));
    assert!(valid_steps(&[Dequeue, Defer], 100, 100, false, true, false));
    assert!(valid_steps(&[Release, Retire], 103, 100, false, false, true));
    assert!(valid_steps(&[Release, Retire], 105, 100, false, false, false));
    assert!(valid_steps(&[Release, Dequeue], 100, 100, false, false, false));
    assert!(valid_steps(&[Dequeue, Defer, Release, Retire], 102, 100, false, false, true));
    assert!(!valid_steps(&[Release, Dequeue], 100, 100, false, false, true));
    assert!(!valid_steps(&[Release, Dequeue], 99, 100, false, false, false));
    assert!(!valid_steps(&[Dequeue, Defer, Release, Retire], 100, 100, false, false, false));
    assert!(!valid_steps(&[Release, Retire, Release, Retire], 101, 100, false, false, false));
    assert!(!valid_steps(&[Release], 101, 100, false, false, false));
    assert!(!valid_steps(&[Dequeue, Defer], 101, 100, false, false, false));
}
