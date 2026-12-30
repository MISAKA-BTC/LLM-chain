//! An original GC2CRT03 response lease and the native expiry queue have
//! independent clocks. The DAA sweep precedes selected Court updates.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use crate::palw_state_v2::PalwDeltaEntryV2 as Entry;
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

// move_hold writes source, lot and pointer. The role counter follows
// immediately in both directions. Other uses of the same bond before or
// after these four writes must not offset an incorrect supplier movement.
fn principal(entries: &[Entry], index: usize, c: Contract, reserve: bool) -> io::Result<()> {
    let start = index.checked_sub(2).ok_or_else(invalid)?;
    let [
        Entry::KernelRouteRow { table: TABLE, key: sk, old: sorig, new: Some(snext) },
        Entry::KernelRouteRow { table: TABLE, key: lk, old: lorig, new: Some(lnext) },
        _, // The caller checks the exact Qf1Supplier pointer and direction.
        Entry::KernelRouteRow { table: TABLE, key: bk, old: borig, new: bnext },
        ..,
    ] = entries.get(start..).ok_or_else(invalid)?
    else {
        return Err(invalid());
    };
    let before = sorig.as_deref().map(borsh::from_slice::<Source>).transpose()?;
    let after: Source = borsh::from_slice(snext)?;
    let held = selected_debits::supplier_lot(c, true);
    let old_lot = lorig.as_deref().map(borsh::from_slice::<Lot>).transpose()?;
    let balance = borig.as_deref().map(borsh::from_slice::<u64>).transpose()?.unwrap_or(0);
    let (expected, lot, next) = if reserve {
        // Admission checks actual collateral. Reopen only the nominal
        // reservation here, without consulting a later collateral balance.
        let old = before.unwrap_or(Source { funding: c.bond, owner: c.operator, reserved: 0, sequence: 0 });
        let source = Source {
            sequence: old.sequence.checked_add(1).ok_or_else(invalid)?,
            reserved: old.reserved.checked_add(c.cap).ok_or_else(invalid)?,
            ..old
        };
        if source.sequence != c.index || old_lot.is_some() {
            return Err(invalid());
        }
        (source, held, balance.checked_add(c.cap))
    } else {
        if old_lot != Some(held) {
            return Err(invalid());
        }
        let (source, lot) = before.ok_or_else(invalid)?.end_native_hold(held).map_err(|_| invalid())?;
        (source, lot, balance.checked_sub(c.cap))
    };
    let next = next.ok_or_else(invalid)?;
    if c.cap == 0
        || *sk != source_key(c.bond)
        || *lk != lot_key(c.bond, c.index)
        || *bk != balance_key(c.bond)
        || (after.funding, after.owner) != (c.bond, c.operator)
        || after != expected
        || after.reserved < next
        || borsh::from_slice::<Lot>(lnext)? != lot
        || bnext.as_deref().map(borsh::from_slice::<u64>).transpose()? != (next != 0).then_some(next)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_supplier_edges(
    state: &PalwChainStateV2,
    delta: &crate::palw_state_v2::PalwStateDeltaV2,
) -> io::Result<()> {
    use crate::palw_state_v2::qf1_terminal_court::selected_v3;
    use Step::*;
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut events = std::collections::BTreeMap::<Hash64, Vec<Step>>::new();
    for (index, e) in delta.entries.iter().enumerate() {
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
        if matches!(step, Reserve | Release) {
            principal(&delta.entries, index, c, insert)?;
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

#[test]
fn selected_supplier_moves_exact_principal_even_when_other_roles_share_the_source() {
    use crate::tx::TransactionOutpoint;

    fn change<T: BorshSerialize>(key: Vec<u8>, old: Option<T>, new: Option<T>) -> Entry {
        Entry::KernelRouteRow {
            table: TABLE,
            key,
            old: old.map(|v| borsh::to_vec(&v).unwrap()),
            new: new.map(|v| borsh::to_vec(&v).unwrap()),
        }
    }

    let h = Hash64::from_u64_word;
    let bond = PalwBondKeyV2(TransactionOutpoint::new(h(1), 7));
    let pointer = Duty::Qf1Supplier.key(h(2), bond);
    let mut c = Contract {
        block: h(3),
        execution: h(4),
        model: h(5),
        profile: h(6),
        actor: h(7),
        operator: h(7),
        payout_at_acceptance: h(8),
        bond,
        index: 1,
        cap: 31,
        deadline: 100,
    };
    for (reserved, balance) in [(0u64, 0u64), (18, 0), (70, 45)] {
        let old = Source { funding: bond, owner: c.operator, reserved, sequence: u64::from(reserved > 0) * 2 };
        let (open, lot) = old.reserve(101, c.model, Purpose::CommonService, c.cap, None).unwrap();
        let lot = Lot { held: true, ..lot };
        c.index = lot.index;
        let id = (bond, lot.index);
        let create = [
            change(source_key(bond), (reserved != 0).then_some(old), Some(open)),
            change(lot_key(bond, c.index), None, Some(lot)),
            change(pointer.clone(), None, Some(id)),
            change(balance_key(bond), (balance > 0).then_some(balance), Some(balance + c.cap)),
        ];
        principal(&create, 2, c, true).unwrap();
        assert!(principal(&create[..3], 2, c, true).is_err());
        assert!(principal(&create, 2, Contract { cap: 30, ..c }, true).is_err());
        assert!(principal(&create, 2, c, false).is_err());

        // A later non-QF1 reservation changes the shared source but
        // neither this lot nor the QF1 counter. Its release must not
        // disguise an incorrect change to the supplier's counter.
        let (mixed, _) = open.reserve(110, h(9), Purpose::Panel, 9, None).unwrap();
        let (left, closed) = mixed.end_native_hold(lot).unwrap();
        let release = [
            change(source_key(bond), Some(open), Some(mixed)),
            change(source_key(bond), Some(mixed), Some(left)),
            change(lot_key(bond, c.index), Some(lot), Some(closed)),
            change(pointer.clone(), Some(id), None),
            change(balance_key(bond), Some(balance + c.cap), (balance > 0).then_some(balance)),
            change(source_key(bond), Some(left), Some(Source { reserved, ..left })),
        ];
        principal(&release, 3, c, false).unwrap();
        for (position, wrong) in [
            (1, change(source_key(bond), Some(mixed), Some(Source { reserved, ..left }))),
            (2, change(lot_key(bond, c.index), Some(Lot { remaining: 30, sequence: 1, ..lot }), Some(closed))),
            (2, change(lot_key(bond, c.index), Some(lot), Some(Lot { sequence: 2, ..closed }))),
            (4, change(balance_key(bond), Some(balance + c.cap), Some(balance + 1))),
        ] {
            let mut altered = release.clone();
            altered[position] = wrong;
            assert!(principal(&altered, 3, c, false).is_err());
        }
    }
}
