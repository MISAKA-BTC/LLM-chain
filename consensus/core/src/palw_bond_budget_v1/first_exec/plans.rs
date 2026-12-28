//! Planned first EXECs never grant a spending right. Two bounded journal
//! rows retain the complete model and proposal identities across epoch rolls.
use super::*;

const PLAN: u64 = u64::MAX - 5;
const SOURCE: u64 = u64::MAX - 6;
const RETURNS: u64 = u64::MAX - 7;
const LIMIT: u64 = first_lead::t12::EXEC_V4_MAX_PRICES;

pub(super) fn auxiliary(r: &Row) -> bool {
    matches!(r.reserved_sompi, PLAN | SOURCE | RETURNS)
}

fn slot(i: u64) -> Hash64 {
    keyed64(b"MISAKA/first-exec/planned-slot/v1", &[&i.to_le_bytes()])
}
fn source(id: Hash64) -> Hash64 {
    keyed64(b"MISAKA/first-exec/planned-source/v1", &[id.as_byte_slice()])
}
fn returns() -> Hash64 {
    keyed64(b"MISAKA/first-exec/planned-returns/v1", &[])
}

#[derive(Clone, Copy)]
struct Plan {
    slot: Hash64,
    // epoch = exclusive DAA deadline, weight = model, capital = quote | held
    hold: Row,
    // epoch = last increment, weight = anchor, capital = new money in that epoch
    from: Row,
}

impl Plan {
    fn store(self, b: &mut Book, j: &mut Writes) {
        put_row(b, self.slot, self.hold, j);
        put_row(b, source(model(&self.hold)), self.from, j);
    }
    fn remove(self, b: &mut Book, j: &mut Writes) {
        for k in [self.slot, source(model(&self.hold))] {
            put(&mut b.models, PALW_BUDGET_TABLE_MODELS_V1, &k, None, j);
        }
    }
}

fn records(b: &Book) -> Result<Vec<Plan>, &'static str> {
    let mut out = Vec::new();
    let mut direct = 0u64;
    let mut quote = None;
    for i in 0..LIMIT {
        let k = slot(i);
        let Some(&hold) = b.models.get(&k) else { continue };
        let id = model(&hold);
        let from = *b.models.get(&source(id)).ok_or("missing first EXEC proposal anchor")?;
        let epoch = b.header.allocation.ok_or("missing first EXEC proposal epoch")?.index;
        if hold.reserved_sompi != PLAN
            || from.reserved_sompi != SOURCE
            || id == Hash64::default()
            || model(&from) == Hash64::default()
            || hold.epoch == 0
            || from.epoch > epoch
            || (hold.capital != 0 && !consistent_price(&mut quote, hold.capital))
            || from.capital > u128::from(hold.capital as u64)
            || out.iter().any(|p: &Plan| model(&p.hold) == id || p.from.weight == from.weight)
        {
            return Err("invalid first EXEC proposal");
        }
        if from.epoch == epoch {
            direct = direct.checked_add(from.capital as u64).ok_or("first EXEC proposal debits overflow")?;
        }
        out.push(Plan { slot: k, hold, from });
    }
    if let Some(price) = quote {
        let control = b.models.get(&pool()).ok_or("missing first EXEC proposal pool")?;
        let epoch = b.header.allocation.ok_or("missing first EXEC proposal epoch")?.index;
        if control.reserved_sompi != MARKER || control.epoch > epoch || control.capital >> 64 > u128::from(price)
            || direct > deduction(b, epoch)
        {
            return Err("unbacked first EXEC proposal funding");
        }
        checked_gross(b, epoch, 0)?;
    }
    out.sort_unstable_by_key(|p| model(&p.hold));
    Ok(out)
}

pub(super) fn match_selected(b: &Book, matches: impl Fn(Hash64, Hash64, u64) -> bool) -> bool {
    records(b).is_ok_and(|rows| rows.iter().all(|p| matches(model(&p.hold), model(&p.from), p.hold.epoch)))
}

// Both a proposal and an admitted, still-preparing listing occupy one
// slot. The pool itself is never a listing, even with a partial standby.
fn occupied(b: &Book) -> usize {
    let pk = pool();
    b.models
        .iter()
        .filter(|(k, r)| {
            r.reserved_sompi == PLAN
                || (**k != pk && listing_record(r) && r.capital != QUEUED && r.capital < LAPSED && (!funded(r) || r.epoch == WAIT_READY))
        })
        .take(LIMIT as usize + 1)
        .count()
}

#[cfg(test)]
pub(super) fn has_room(b: &Book) -> bool {
    has_room_for(b, LIMIT)
}

pub(super) fn has_room_for(b: &Book, slots: u64) -> bool {
    occupied(b) < slots as usize
}

#[cfg(test)]
pub(crate) fn plan_opening(b: &mut Book, id: Hash64, anchor: Hash64, deadline: u64, j: &mut Writes) -> Result<(), &'static str> {
    plan_with_limit(b, id, anchor, deadline, LIMIT, j)
}

pub(crate) fn plan_with_limit(b: &mut Book, id: Hash64, anchor: Hash64, deadline: u64, slots: u64, j: &mut Writes) -> Result<(), &'static str> {
    if !(1..=LIMIT).contains(&slots) {
        return Err("invalid first EXEC preparation limit");
    }
    if id == Hash64::default() || anchor == Hash64::default() || deadline == 0 {
        return Err("empty first EXEC proposal");
    }
    // Saturation never vetoes BFT or a listing. Such a listing can use the
    // ordinary opening queue. Already committed or used markets cannot replan.
    let plans = records(b)?;
    if first_lead::has_history(b, id) || b.models.contains_key(&key(id))
        || plans.iter().any(|p| model(&p.hold) == id || model(&p.from) == anchor)
    {
        return Ok(());
    }
    if !has_room_for(b, slots) {
        return Ok(());
    }
    let Some(k) = (0..LIMIT).map(slot).find(|k| !b.models.contains_key(k)) else { return Ok(()) };
    if b.models.contains_key(&source(id)) {
        return Err("conflicting first EXEC proposal source");
    }
    Plan {
        slot: k,
        hold: Row { reserved_sompi: PLAN, ..row(deadline, id, 0) },
        from: Row { reserved_sompi: SOURCE, ..row(0, anchor, 0) },
    }
    .store(b, j);
    Ok(())
}

// Only a first authorized market opening can call this. Keep the exact
// principal, including any partial funding, without debiting a second time.
pub(super) fn take(b: &mut Book, id: Hash64, j: &mut Writes) -> Result<u128, &'static str> {
    let Some(p) = records(b)?.into_iter().find(|p| model(&p.hold) == id) else { return Ok(0) };
    p.remove(b, j);
    Ok(if p.hold.capital as u64 == 0 { 0 } else { p.hold.capital })
}

pub(super) fn refunded(b: &Book, epoch: u64) -> u64 {
    b.models.get(&returns()).filter(|r| r.reserved_sompi == RETURNS && r.epoch == epoch).map_or(0, |r| r.capital as u64)
}

// The caller has already accrued this selected block. Prior gross transfers
// must fit the balance *before* it, including direct funds since refunded.
// A release swaps net debit for returned amount and never restores capacity.
pub(super) fn checked_gross(b: &Book, epoch: u64, increment: u64) -> Result<u64, &'static str> {
    let allocation = b.header.allocation.filter(|e| e.index == epoch).ok_or("wrong first EXEC accounting epoch")?;
    let prior = allocation.accrued_sompi.checked_sub(increment).ok_or("first EXEC increment exceeds actual income")?;
    let control = b.models.get(&pool());
    if control.is_some_and(|r| r.reserved_sompi != MARKER || r.epoch > epoch) {
        return Err("invalid first EXEC funding epoch");
    }
    if b.models.get(&returns()).is_some_and(|r| {
        r.reserved_sompi != RETURNS || control.is_none_or(|p| p.epoch < r.epoch)
            || r.capital > u128::from(u64::MAX) || model(r) != Hash64::default()
    }) {
        return Err("invalid first EXEC refund ledger");
    }
    deduction(b, epoch).checked_add(refunded(b, epoch))
        .filter(|&gross| gross <= prior).ok_or("first EXEC gross exceeds prior realized income")
}

fn release(b: &mut Book, p: Plan, j: &mut Writes) -> Result<(), &'static str> {
    let epoch = b.header.allocation.ok_or("missing first EXEC epoch")?.index;
    let held = p.hold.capital as u64;
    if held != 0 {
        let mut control = *b.models.get(&pool()).ok_or("missing first EXEC pool")?;
        let refund = if p.from.epoch == epoch { p.from.capital as u64 } else { 0 };
        if refund > 0 {
            if control.epoch != epoch {
                return Err("stale first EXEC refund");
            }
            let debit = (control.capital as u64).checked_sub(refund).ok_or("excess first EXEC refund")?;
            control.capital = (control.capital >> 64 << 64) | u128::from(debit);
            let gross_return = refunded(b, epoch).checked_add(refund).ok_or("first EXEC refund overflow")?;
            put_row(b, returns(), Row { reserved_sompi: RETURNS, ..row(epoch, Hash64::default(), gross_return.into()) }, j);
        }
        // Standby and older contributions were already excluded. Never credit
        // them to this epoch. Keep at most one unassigned price, let excess lapse.
        let bank = ((control.capital >> 64) + u128::from(held - refund)).min(p.hold.capital >> 64);
        control.capital = (bank << 64) | u128::from(control.capital as u64);
        put_row(b, pool(), control, j);
    }
    p.remove(b, j);
    Ok(())
}

pub(crate) fn reject_plan(b: &mut Book, id: Hash64, anchor: Hash64, j: &mut Writes) -> Result<(), &'static str> {
    if let Some(p) = records(b)?.into_iter().find(|p| model(&p.hold) == id && model(&p.from) == anchor) {
        release(b, p, j)?;
    }
    Ok(())
}

pub(super) fn prune(b: &mut Book, now: u64, live: impl Fn(Hash64, Hash64) -> bool, j: &mut Writes) -> Result<(), &'static str> {
    for p in records(b)? {
        if now >= p.hold.epoch || !live(model(&p.hold), model(&p.from)) {
            release(b, p, j)?;
        }
    }
    Ok(())
}

// Fund from existing unassigned capacity first. Only the remaining new
// carve can create a deduction. A plan never takes an admitted model's slot.
pub(super) fn fill(
    b: &mut Book,
    epoch: u64,
    price: u64,
    bank: &mut u64,
    fresh: &mut u64,
    j: &mut Writes,
) -> Result<bool, &'static str> {
    let plans = records(b)?;
    let any = !plans.is_empty();
    for mut p in plans {
        if *bank == 0 && *fresh == 0 {
            break;
        }
        let held = p.hold.capital as u64;
        if held > 0 && p.hold.capital >> 64 != u128::from(price) {
            return Err("changed planned EXEC price");
        }
        let need = price.checked_sub(held).ok_or("overfunded planned EXEC")?;
        if need == 0 {
            continue;
        }
        let reused = need.min(*bank);
        let new = (need - reused).min(*fresh);
        *bank -= reused;
        *fresh -= new;
        p.hold.capital = (u128::from(price) << 64) | u128::from(held + reused + new);
        if p.from.epoch != epoch {
            p.from.epoch = epoch;
            p.from.capital = 0;
        }
        p.from.capital += u128::from(new);
        p.store(b, j);
    }
    Ok(any)
}

pub(super) fn view(b: &Book, selected: Option<&Hash64>) -> Option<Vec<serde_json::Value>> {
    Some(
        records(b)
            .ok()?
            .into_iter()
            .filter(|p| selected.is_none_or(|want| *want == model(&p.hold)))
            .map(|p| {
                serde_json::json!({
                    "model": model(&p.hold), "anchor": model(&p.from), "deadlineExclusiveDaa": p.hold.epoch,
                    "fundedSompi": p.hold.capital as u64
                })
            })
            .collect(),
    )
}

pub(super) fn valid_for_release(b: &Book, epoch: u64, now: u64, quote: u64, slots: u64) -> bool {
    let pk = pool();
    let Some(control) = b.models.get(&pk) else { return false };
    valid(b, epoch, now)
        && occupied(b) <= slots as usize
        && control.capital >> 64 <= u128::from(quote)
        && deduction(b, epoch).checked_add(refunded(b, epoch))
            .is_some_and(|gross| u128::from(gross) <= u128::from(quote) * u128::from(slots))
        && b.models.iter().all(|(key, r)| {
            if r.reserved_sompi == PLAN || (listing_record(r) && *key != pk) {
                !first_lead::has_history(b, model(r))
                    && (matches!(r.capital, QUEUED | USED | LAPSED) || r.capital >> 64 == u128::from(quote))
            } else {
                true
            }
        })
}

pub(super) fn valid(b: &Book, epoch: u64, now: u64) -> bool {
    let Ok(plans) = records(b) else { return false };
    let refund = b.models.get(&returns());
    let total = b.models.values().filter(|r| auxiliary(r)).count();
    if occupied(b) > LIMIT as usize || total != plans.len() * 2 + usize::from(refund.is_some()) {
        return false;
    }
    let Ok(gross) = checked_gross(b, epoch, 0) else { return false };
    // The price is pinned for the profile. The checkpoint alone can check
    // agreement of all funded rows, never choose a price for an empty book.
    let mut price = None;
    for p in plans {
        if p.hold.epoch <= now || p.from.epoch > epoch || b.models.contains_key(&key(model(&p.hold))) {
            return false;
        }
        if p.hold.capital != 0 && !consistent_price(&mut price, p.hold.capital) {
            return false;
        }
    }
    let pk = pool();
    let Some(control) = b.models.get(&pk).filter(|r| r.reserved_sompi == MARKER && r.epoch == epoch) else { return false };
    for (k, row) in b.models.iter().filter(|(k, r)| **k != pk && listing_record(r)) {
        // A duplicate or detached tombstone must not restore another first
        // right under the canonical key. A partial has a rank, not a clock.
        let id = model(row);
        if id == Hash64::default() || *k != key(id) {
            return false;
        }
        let valid = match row.capital {
            USED | LAPSED => row.reserved_sompi == MARKER,
            QUEUED => row.reserved_sompi != TRANSFERRED_PARTIAL && row.epoch != WAIT_READY,
            capital if consistent_price(&mut price, capital) => {
                if funded(row) {
                    row.reserved_sompi != TRANSFERRED_PARTIAL && (row.epoch == WAIT_READY || live(row, epoch))
                } else {
                    row.epoch != WAIT_READY
                }
            }
            _ => false,
        };
        if !valid {
            return false;
        }
    }
    let standby = (control.capital >> 64) as u64;
    standby <= crate::constants::MAX_SOMPI
        && price.is_none_or(|p| standby <= p && p.checked_mul(LIMIT).is_some_and(|limit| gross <= limit))
}

fn consistent_price(price: &mut Option<u64>, capital: u128) -> bool {
    let target = (capital >> 64) as u64;
    let held = capital as u64;
    held > 0 && held <= target && target <= crate::constants::MAX_SOMPI && *price.get_or_insert(target) == target
}

pub(super) fn check_opening(b: &Book, id: Hash64, anchor: Hash64, now: u64) -> Result<(), &'static str> {
    if id == Hash64::default() || anchor == Hash64::default() || records(b)?.iter().any(|p| {
        let same_model = model(&p.hold) == id;
        let same_anchor = model(&p.from) == anchor;
        same_model != same_anchor || (same_model && now >= p.hold.epoch)
    }) {
        return Err("first EXEC opening differs from original proposal or deadline");
    }
    Ok(())
}
