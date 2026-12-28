//! RFC-0012 §3.5. A first EXEC reservation is never a payment.
//! Auxiliary model rows share the existing journal, undo and carriage.
use super::*;
mod plans;
mod schedule;
pub use schedule::{GenesisExec, Schedule};
pub(crate) use plans::plan_with_limit;
#[cfg(test)]
pub(crate) use plans::plan_opening;
pub(crate) use plans::reject_plan;
use crate::palw_state_v2::PalwChainStateV2;
type Row = PalwModelBudgetRowV1;
type Book = PalwBondBudgetStateV1;
type Writes = Vec<PalwBudgetWriteV1>;
const MARKER: u64 = u64::MAX - 3;
// Only a new authenticated opening can create this kind of record.
const NEW_LISTING: u64 = u64::MAX - 4;
// A partial transfer keeps its rank like any other opening, but unlike
// ordinary work it may be topped up while another listing waits for Ready.
// The adjacent three markers (-5..-7) belong to the proposal journal.
const TRANSFERRED_PARTIAL: u64 = u64::MAX - 8;
const WAIT_READY: u64 = u64::MAX;
const QUEUED: u128 = 0;
const USED: u128 = u128::MAX;
const LAPSED: u128 = u128::MAX - 1;

// Pool = (epoch, chosen model, standby << 64 | current epoch deduction).
// Model = (opening rank or first ready epoch, model, target << 64 | funded).
pub(super) fn pool() -> Hash64 {
    keyed64(b"MISAKA/first-exec/pool/v1", &[])
}
pub(super) fn key(id: Hash64) -> Hash64 {
    keyed64(b"MISAKA/first-exec/model/v1", &[id.as_byte_slice()])
}
fn model(r: &Row) -> Hash64 {
    Hash64::from_bytes(r.weight.to_le_bytes())
}
fn row(epoch: u64, id: Hash64, capital: u128) -> Row {
    Row { epoch, weight: PalwAllocationWeightV1::from_le_bytes(id.as_bytes()), capital, reserved_sompi: MARKER }
}
pub(super) fn is_record(r: &Row) -> bool {
    listing_record(r) || plans::auxiliary(r)
}
fn listing_record(r: &Row) -> bool {
    matches!(r.reserved_sompi, MARKER | NEW_LISTING | TRANSFERRED_PARTIAL)
}
fn put_row(b: &mut Book, k: Hash64, r: Row, j: &mut Writes) {
    if b.models.get(&k) != Some(&r) {
        put(&mut b.models, PALW_BUDGET_TABLE_MODELS_V1, &k, Some(r), j);
    }
}
fn entry(b: &Book, id: Hash64) -> Option<Row> {
    b.models.get(&key(id)).copied().filter(|r| listing_record(r) && model(r) == id)
}
// Presence survives a normal first spend and expiry. A model already
// assigned to §3.5 cannot obtain a second §3.2 grant when capital arrives.
pub(super) fn has_history(b: &Book, id: Hash64) -> bool {
    b.models.contains_key(&key(id))
}
pub(crate) fn needs_census(b: &Book) -> bool {
    !b.models.contains_key(&pool())
}
pub(crate) fn pool_at_epoch(b: &Book, epoch: u64) -> bool {
    b.models.get(&pool()).is_some_and(|r| r.reserved_sompi == MARKER && r.epoch == epoch)
}
pub(crate) fn current_pool(b: &Book, mirror: &PalwBondBudgetMirrorV1, daa: u64) -> bool {
    b.header.policy_digest == mirror.policy.digest()
        && b.header.allocation.is_some_and(|e| {
            e.start_daa <= daa && mirror.allocation_epoch_at(daa) == Some(e.index) && pool_at_epoch(b, e.index)
        })
}

pub(super) fn plans_match(b: &Book, epoch: u64, now: u64) -> bool {
    plans::valid(b, epoch, now)
}
pub(super) fn deduction(b: &Book, epoch: u64) -> u64 {
    b.models.get(&pool()).filter(|r| r.reserved_sompi == MARKER && r.epoch == epoch).map_or(0, |r| r.capital as u64)
}
fn eligible(b: &Book, id: Hash64, epoch: u64) -> bool {
    // A first paid slot has its own previously funded allocation. No
    // registrant capital is pledged for it. The funding bond must still sign.
    if entry(b, id).is_some_and(|r| matches!(r.reserved_sompi, NEW_LISTING | TRANSFERRED_PARTIAL) && r.capital < LAPSED) {
        return true;
    }
    b.models.get(&id).is_some_and(|r| r.epoch == epoch && !Book::is_allocation_aux_row_v1(r) && r.capital > 0 && !r.weight.is_zero())
}
fn funded(r: &Row) -> bool {
    r.capital != QUEUED && r.capital < LAPSED && r.capital >> 64 == u128::from(r.capital as u64)
}
fn live(r: &Row, epoch: u64) -> bool {
    funded(r) && r.epoch <= epoch && epoch - r.epoch < first_lead::t12::EXEC_V4_EPOCHS
}
fn enroll(b: &mut Book, id: Hash64, rank: u64, used: bool, j: &mut Writes) {
    if !b.models.contains_key(&key(id)) {
        put_row(b, key(id), row(rank, id, if used { USED } else { QUEUED }), j);
    }
}
pub(crate) fn on_admitted_opening(
    b: &mut Book, id: Hash64, position: u64, anchor: Hash64, now: u64, j: &mut Writes,
) -> Result<(), &'static str> {
    plans::check_opening(b, id, anchor, now)?;
    on_opening(b, id, position, j)
}
// The journal reserves ranks 0..7 for the historical cohort. This
// encoding is independent of the number of models on a fresh chain.
pub(crate) fn opening_rank(position: u64) -> Option<u64> {
    position.checked_add(7).filter(|rank| *rank != WAIT_READY)
}
pub(crate) fn on_opening(b: &mut Book, id: Hash64, position: u64, j: &mut Writes) -> Result<(), &'static str> {
    let rank = opening_rank(position).ok_or("first EXEC market position overflow")?;
    if first_lead::has_history(b, id) {
        return Err("a first Lead market cannot be opened again as a new first EXEC listing");
    }
    if !b.models.contains_key(&key(id)) {
        let held = plans::take(b, id, j)?;
        // Retain opening order while a transferred proposal needs funding.
        // Only a complete price may enter the Ready wait or start its clock.
        let mut r = row(rank, id, held);
        r.reserved_sompi = NEW_LISTING;
        if funded(&r) {
            r.epoch = WAIT_READY;
        } else if held != 0 {
            r.reserved_sompi = TRANSFERRED_PARTIAL;
        }
        put_row(b, key(id), r, j);
    }
    Ok(())
}

pub fn census_digest(block: Hash64, daa: u64, cohort: &[(u64, Hash64)], unused: u8) -> Hash64 {
    keyed64(b"MISAKA/first-exec/census/v1", &[&enc(&(block, daa, cohort, unused))])
}

// The manifest covers the prefix through the selected checkpoint. A jump
// beyond retention makes the suffix unverifiable and disables migration.
fn migrate(
    b: &mut Book,
    state: &PalwChainStateV2,
    mirror: &PalwBondBudgetMirrorV1,
    f: first_lead::Testnet12Fence,
    now: u64,
    cut: Option<u64>,
    j: &mut Writes,
) {
    let Some(h) = f.exec_history else { return };
    if now < h.through_daa || now - h.through_daa >= mirror.policy.window_daa {
        return;
    }
    let mut cohort = Vec::new();
    for id in state.class_ids() {
        let Some((block, vote)) = state.effective_admission_receipt_at_cut(id, h.through_daa, cut) else { continue };
        let Some(rank) = f.openings.iter().position(|v| v.is_some_and(|(_, k)| k == block)) else { continue };
        if vote.yes
            && vote.proposal.generation == 1
            && vote.proposal.model == id
            && state.moe3_market(id).is_some()
            && !state.moe3_legacy_market_pending(id)
            && state.first_lead_market_position(id).is_none()
        {
            cohort.push((rank as u64, id));
        }
    }
    cohort.sort_unstable();
    migrate_cohort(b, h, cohort, j);
}

fn migrate_cohort(b: &mut Book, h: first_lead::ExecHistory, cohort: Vec<(u64, Hash64)>, j: &mut Writes) {
    if cohort.is_empty()
        || cohort.len() > 7
        || h.unused_mask >> cohort.len() != 0
        || census_digest(h.selected_block, h.through_daa, &cohort, h.unused_mask) != h.census
    {
        return;
    }
    let mut mask = h.unused_mask;
    // Include later selected blocks at the checkpoint DAA. Retirement,
    // cancellation and handoff keep the original owner in the budget window
    // even after the model's reserved amount goes back to zero.
    for claim in b.claims.values() {
        if claim.accepted_daa < h.through_daa
            || !(claim.origin.moe2_exec_expiry().is_some()
                || matches!(claim.origin, PalwBudgetOriginV1::Attempt | PalwBudgetOriginV1::Rider))
        {
            continue;
        }
        let Some((id, _)) = claim.model else { return };
        if let Some(i) = cohort.iter().position(|x| x.1 == id) {
            mask &= !(1 << i);
        }
    }
    for (i, (rank, id)) in cohort.into_iter().enumerate() {
        let spent = mask & (1 << i) == 0 || b.models.get(&id).is_some_and(|r| r.reserved_sompi != 0);
        enroll(b, id, rank, spent, j);
    }
}
// A previous generation's receipt cannot open a new reservation clock.
pub(crate) fn current_ready(state: &PalwChainStateV2, now: u64) -> std::io::Result<bool> {
    if let Some(elapsed) = state.selected_rate_clock_ms()?
        && let Some(blue) = state.last_point().and_then(|point| point.blue_score.checked_add(1))
        && let Some(ready) = state.first_exec_resident_ready(elapsed, blue, now)?
    {
        return Ok(ready);
    }
    common_ready(state, now)
}

fn common_ready(state: &PalwChainStateV2, now: u64) -> std::io::Result<bool> {
    let (id, plan) = if let Some(round) = state.tb1_current_common_handover()? {
        let Some(receipt) = state.tb1_common_handover(round)? else { return Ok(false) };
        if receipt.round() != round {
            return Ok(false);
        }
        (receipt.assignment, receipt.plan)
    } else if let Some(receipt) = state.tb1_common_initial_recovery()? {
        (receipt.terms.assignment(), receipt.terms.plan)
    } else {
        return Ok(false);
    };
    let exec = &plan.rounds[0];
    Ok(now < exec.release_from_daa
        && state.last_point().is_some_and(|pt| pt.blue_score < exec.vss_and_freeze_blue[5])
        && state.tb1_common_joint_ready(id)?.is_some_and(|r| r.plan == id))
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn tick(
    b: &mut Book,
    state: &PalwChainStateV2,
    mirror: &PalwBondBudgetMirrorV1,
    f: impl Into<Schedule>,
    price: u64,
    now: u64,
    cut: Option<u64>,
    carve: u64,
    j: &mut Writes,
) -> Result<(), &'static str> {
    tick_at(b, state, mirror, f.into(), price, now, cut, carve, None, j)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_at(
    b: &mut Book,
    state: &PalwChainStateV2,
    mirror: &PalwBondBudgetMirrorV1,
    f: Schedule,
    price: u64,
    now: u64,
    cut: Option<u64>,
    carve: u64,
    resident_ready: Option<bool>,
    j: &mut Writes,
) -> Result<(), &'static str> {
    if !f.active_at(now) {
        return Ok(());
    }
    let epoch = b.header.allocation.ok_or("missing first EXEC allocation")?;
    if mirror.allocation_epoch_at(now) != Some(epoch.index)
        || price == 0
        || price > crate::constants::MAX_SOMPI
        || b.header.policy_digest != mirror.policy.digest()
    {
        return Err("invalid first EXEC policy");
    }
    // Check the original increment before any policy cap, migration or
    // expiry changes the journal. A zero-increment replay adds no income.
    plans::checked_gross(b, epoch.index, carve)?;
    // Current MAD2 retains the pending proposal or its first YES. A
    // missing live anchor is not evidence that a refund became due.
    if cut.is_some_and(|activation| now >= activation)
        && !plans::match_selected(b, |id, anchor, deadline| {
            state.first_exec_proposal_deadline(id, anchor, now) == (now < deadline).then_some(deadline)
        })
    {
        return Err("first EXEC proposal differs from selected admission history");
    }
    let mut carve = carve;
    if let Schedule::Genesis(exec, policy) = f {
        exec.validate(policy)?;
        policy.validate(mirror)?;
        if exec.reward_sompi != price {
            return Err("first EXEC reward changed from the Genesis contract");
        }
        // A later cut or many blocks at one DAA may find the fixed epoch
        // already fully allocated. Never claw back existing ordinary room.
        let before = epoch.accrued_sompi.checked_sub(carve).ok_or("first EXEC increment exceeds actual income")?;
        let prior_room = first_lead::ordinary(b, epoch.index, before, false);
        let remaining = policy.epoch_reward_limit.checked_sub(policy.dedicated_reward)
            .and_then(|v| v.checked_sub(deduction(b, epoch.index)))
            .and_then(|v| v.checked_sub(prior_room)).ok_or("first EXEC exceeds unallocated epoch funds")?;
        carve = carve.min(remaining);
    } else if let Schedule::Migration(fence) = f && needs_census(b) {
        migrate(b, state, mirror, fence, now, cut, j);
    }
    plans::prune(b, now, |id, anchor| state.first_exec_plan_live(id, anchor, now), j)?;
    let ready = match resident_ready {
        Some(ready) => ready,
        None => current_ready(state, now).map_err(|_| "invalid selected TB1 service")?,
    };
    advance_with_limit(b, epoch.index, price, f.slots(), carve, ready, |id| state.model_mining_authorized_at_cut(id, now, cut), j)
}

#[cfg(test)]
fn advance(b: &mut Book, epoch: u64, price: u64, carve: u64, ready: bool, authorized: impl Fn(Hash64) -> bool, j: &mut Writes)
    -> Result<(), &'static str>
{
    advance_with_limit(b, epoch, price, first_lead::t12::EXEC_V4_MAX_PRICES, carve, ready, authorized, j)
}

#[allow(clippy::too_many_arguments)]
fn advance_with_limit(
    b: &mut Book,
    epoch: u64,
    price: u64,
    slots: u64,
    carve: u64,
    ready: bool,
    authorized: impl Fn(Hash64) -> bool,
    j: &mut Writes,
) -> Result<(), &'static str> {
    let pk = pool();
    let prior = b.models.get(&pk).copied();
    if price == 0 || price > crate::constants::MAX_SOMPI || !(1..=first_lead::t12::EXEC_V4_MAX_PRICES).contains(&slots) {
        return Err("invalid first EXEC funding limits");
    }
    if prior.is_some_and(|p| p.reserved_sompi != MARKER || p.epoch > epoch || p.capital >> 64 > u128::from(price)) {
        return Err("first EXEC pool conflict");
    }
    let roll = prior.is_none_or(|p| p.epoch < epoch);
    let mut control = prior.filter(|_| !roll).unwrap_or_else(|| {
        // The high half is a single unassigned slot. Carry it exactly once.
        let bank = prior.map_or(0, |p| p.capital >> 64);
        row(epoch, Hash64::default(), bank << 64)
    });
    // The standby may refill after assignment, including in the same epoch.
    // Bound diversion even if several markets open in a burst.
    let limit = price.checked_mul(slots).ok_or("first EXEC cap overflow")?;
    let gross = plans::checked_gross(b, epoch, carve)?;
    let carve = carve.min(limit.checked_sub(gross).ok_or("first EXEC gross exceeds limit")?);
    // Derive the surviving partial reservation before routing this carve.
    // A stale pointer must not skip queued listings when the old owner loses
    // authorization in this very block. Its past debits stay deducted.
    let can_start = carve != 0 || control.capital >> 64 != 0;
    let mut partials = Vec::new();
    // At most the scheduled fresh prices plus one standby price can reach
    // previously empty listings. An existing partial occupies its own slot.
    let mut queued = std::collections::BinaryHeap::new();
    let mut awaiting_service = false;
    let mut updates = Vec::new();
    for (k, r) in b.models.iter().filter(|(_, r)| listing_record(r) && r.capital < LAPSED) {
        if *k == pk || (r.capital == QUEUED && (!can_start || awaiting_service)) {
            continue;
        }
        let id = model(r);
        if id == Hash64::default() || *k != key(id) {
            return Err("invalid first EXEC identity");
        }
        if r.capital != QUEUED
            && (r.capital >> 64 != u128::from(price) || r.capital as u64 == 0 || r.capital as u64 > price)
        {
            return Err("invalid first EXEC listing funding");
        }
        let valid = eligible(b, id, epoch) && authorized(id);
        if r.capital == QUEUED {
            if valid {
                let candidate = (r.epoch, id);
                if queued.len() < slots as usize + 1 {
                    queued.push(candidate);
                } else if let Some(mut last) = queued.peek_mut()
                    && *last > candidate
                {
                    *last = candidate;
                }
            }
        } else if !valid || (funded(r) && r.epoch != WAIT_READY && !live(r, epoch)) {
            updates.push((*k, row(epoch, id, LAPSED)));
        } else if !funded(r) {
            if partials.len() == slots as usize {
                return Err("too many partial first EXEC listings");
            }
            partials.push((r.epoch, id));
        } else if !ready && r.epoch == WAIT_READY {
            awaiting_service = true;
        } else if ready && r.epoch == WAIT_READY {
            // Starting the clock must preserve eligibility before ordinary allocation.
            updates.push((*k, Row { epoch, ..*r }));
        }
    }
    for (k, r) in updates {
        put_row(b, k, r, j);
    }
    // Only newly realized worker capital may replenish this reserve. A
    // previous epoch's unused prefunding remains outside ordinary balances.
    let mut bank = (control.capital >> 64) as u64;
    let mut debit = control.capital as u64;
    let mut fresh = carve;
    control.weight = PalwAllocationWeightV1::ZERO;
    // Compare openings by selected position and full ID across both
    // queues. Reconsider the first blocked listing when a partial reaches
    // Ready and frees a slot. Its original rank survives the epoch roll.
    partials.sort_unstable();
    let mut partials = partials.into_iter().peekable();
    let mut queued = queued.into_sorted_vec().into_iter().peekable();
    while bank != 0 || fresh != 0 {
        let start_queued = !awaiting_service
            && queued.peek().is_some_and(|q| partials.peek().is_none_or(|p| q < p))
            && ((ready && bank.saturating_add(fresh) >= price) || plans::has_room_for(b, slots));
        let next = if start_queued { queued.next() } else { partials.next() };
        let Some((_, id)) = next else { break };
        let mut r = entry(b, id).ok_or("missing first EXEC choice")?;
        if awaiting_service && r.reserved_sompi != TRANSFERRED_PARTIAL {
            continue;
        }
        if r.capital == QUEUED {
            r.capital = u128::from(price) << 64;
        }
        let target = (r.capital >> 64) as u64;
        if target != price { return Err("changed first EXEC price"); }
        let need = target.checked_sub(r.capital as u64).ok_or("first EXEC overfunded")?;
        let reused = need.min(bank);
        bank -= reused;
        let n = fresh.min(need - reused);
        fresh -= n;
        r.capital += u128::from(n + reused);
        if funded(&r) {
            if r.reserved_sompi == TRANSFERRED_PARTIAL {
                r.reserved_sompi = NEW_LISTING;
            }
            r.epoch = if ready { epoch } else { WAIT_READY };
            awaiting_service |= !ready;
        }
        control.weight = PalwAllocationWeightV1::from_le_bytes(id.as_bytes());
        put_row(b, key(id), r, j);
    }
    let planned = plans::fill(b, epoch, price, &mut bank, &mut fresh, j)?;
    if !planned && !awaiting_service && model(&control) == Hash64::default() {
        let n = fresh.min(price.checked_sub(bank).ok_or("first EXEC excess bank")?);
        bank += n;
        fresh -= n;
    }
    debit = debit.checked_add(carve - fresh).ok_or("first EXEC overflow")?;
    if debit > b.header.allocation.ok_or("missing first EXEC allocation")?.accrued_sompi {
        return Err("first EXEC exceeds worker carve");
    }
    control.capital = (u128::from(bank) << 64) | u128::from(debit);
    put_row(b, pk, control, j);
    Ok(())
}
pub(super) fn mark_used(b: &mut Book, id: Hash64, epoch: u64, j: &mut Writes) {
    if first_lead::split(b, epoch, false).is_some() && !first_lead::actual_carve(b, epoch)
        && first_lead::consume_ordinary(b, id, j)
    {
        return;
    }
    if needs_census(b) {
        return;
    }
    if entry(b, id).is_none_or(|r| r.capital < LAPSED) {
        put_row(b, key(id), row(epoch, id, USED), j);
    }
}

impl PalwBondBudgetStateV1 {
    /// Only signed, model-bound EXEC reservations can consume the dedicated debit.
    /// None means normal admission must still run in full.
    #[allow(clippy::too_many_arguments)]
    pub fn reserve_first_exec_v1(
        &mut self,
        policy: &PalwBondBudgetPolicyV1,
        capital: u64,
        claim_id: Hash64,
        bond: PalwBondKeyV2,
        id: Hash64,
        daa: u64,
        ask: PalwBudgetAskV1,
        origin: PalwBudgetOriginV1,
        j: &mut Writes,
    ) -> Result<Option<u64>, PalwBudgetRefusalV1> {
        let Some(e) = self.header.allocation else { return Ok(None) };
        if !matches(self, id, ask.reward_sompi)
            || !matches!(origin, PalwBudgetOriginV1::Moe2ExecBound { .. } | PalwBudgetOriginV1::FastJobOffer { .. })
            || ask.block_units != 0
            || ask.final_weight != 0
        {
            return Ok(None);
        }
        let rate = u128::from(palw_bond_budget_export_cap_v1(policy, 1000));
        if policy.digest() != self.header.policy_digest
            || rate == 0
            || ask.liability_sompi != (u128::from(ask.reward_sompi) * 1000).div_ceil(rate)
            || daa < e.start_daa
            || !pool_at_epoch(self, e.index)
        {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        let mode = PalwHoldModeV1::for_origin(origin);
        let grant = self.preview_claim_moded_v1(policy, capital, bond, None, ask, mode)?;
        if grant.reward_sompi != ask.reward_sompi {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        self.reserve_liable_moded_v1(
            policy,
            capital,
            claim_id,
            bond,
            Some((id, first_lead::DEDICATED_DEBIT)),
            daa,
            grant,
            ask.liability_sompi,
            origin,
            true,
            mode,
            j,
        )?;
        mark_used(self, id, e.index, j);
        Ok(Some(first_lead::DEDICATED_DEBIT))
    }
}

/// One pass over the retained reservation window for the status reader.
/// Ordinary jobs and dedicated block Leads do not identify the first EXEC.
/// A terminal model marker alone cannot reconstruct an aged-out reservation.
pub(crate) fn selected_debits<'a>(
    b: &'a Book, selected: Option<&Hash64>,
) -> std::collections::BTreeMap<Hash64, Option<(Hash64, &'a PalwBudgetClaimRowV1)>> {
    let mut debits = std::collections::BTreeMap::new();
    for (&key, claim) in &b.claims {
        let Some((model, first_lead::DEDICATED_DEBIT)) = claim.model else { continue };
        if selected.is_some_and(|id| *id != model) || claim.origin.moe2_exec_expiry().is_none() { continue; }
        let valid = entry(b, model).is_some_and(|r| r.capital == USED)
            && claim.reserved.claims == 1 && claim.reserved.block_units == 0 && claim.reserved.final_weight == 0;
        debits.entry(model).and_modify(|old| *old = None).or_insert(valid.then_some((key, claim)));
    }
    debits
}

/// Keep new listings visible before the first ordinary model allocation.
#[cfg(test)]
fn pool_view(b: &Book, selected: Option<&Hash64>, roll_pending: bool, limit: usize) -> Option<serde_json::Value> {
    pool_view_with(b, selected, limit, |id| view(b, id, roll_pending))
}

pub(crate) fn pool_view_with(
    b: &Book, selected: Option<&Hash64>, limit: usize, observe: impl Fn(Hash64) -> Option<serde_json::Value>,
) -> Option<serde_json::Value> {
    let e = b.header.allocation?;
    let pk = pool();
    let r = b.models.get(&pk).filter(|r| r.reserved_sompi == MARKER && r.epoch == e.index)?;
    let mut items = Vec::new();
    let mut count = 0usize;
    for (k, record) in b.models.iter().filter(|(_, x)| listing_record(x)) {
        if *k == pk {
            continue;
        }
        let id = model(record);
        if selected.is_some_and(|want| *want != id) {
            continue;
        }
        count += 1;
        if items.len() < limit {
            let mut item = observe(id)?;
            item["model"] = serde_json::json!(id);
            items.push(item);
        }
    }
    let planned = plans::view(b, selected)?;
    if selected.is_some() && count == 0 && planned.is_empty() {
        return None;
    }
    Some(serde_json::json!({
       "epoch":e.index,"standbySompi":(r.capital>>64) as u64,
       "planned":planned,"refundedSompi":plans::refunded(b,e.index),
       "deductedSompi":r.capital as u64,"ordinaryAccruedSompi":first_lead::ordinary(b, e.index, e.accrued_sompi, false),
       "truncated":count>items.len(),"count":count,"models":items
    }))
}

pub(super) fn matches(b: &Book, id: Hash64, reward: u64) -> bool {
    let Some(e) = b.header.allocation else { return false };
    entry(b, id).is_some_and(|r| live(&r, e.index) && eligible(b, id, e.index) && reward == r.capital as u64)
}

// Keep the funded amount and original expiry visible through a service
// outage. Neither an old Ready nor a live budget authorizes a new Job.
pub(crate) fn intake_view(
    b: &Book, id: Hash64, roll_pending: bool, authorized: bool, ready: Option<bool>,
) -> Option<serde_json::Value> {
    let mut observation = view(b, id, roll_pending)?;
    observation["miningAuthorized"] = serde_json::json!(authorized);
    observation["jointReady"] = serde_json::json!(ready);
    if !authorized || ready != Some(true) {
        observation["budgetReady"] = serde_json::json!(false);
    }
    Some(observation)
}

pub(crate) fn view(b: &Book, id: Hash64, roll_pending: bool) -> Option<serde_json::Value> {
    let r = entry(b, id)?;
    let e = b.header.allocation?;
    let active = r.capital != QUEUED && r.capital < LAPSED;
    let started = funded(&r) && r.epoch != WAIT_READY;
    let status = match r.capital {
        QUEUED => "queued",
        USED => "used",
        LAPSED => "expired",
        _ if !funded(&r) => "funding",
        _ if !started => "waitingForJointReady",
        _ if live(&r, e.index) => "reserved",
        _ => "expired",
    };
    Some(serde_json::json!({
      "status":status,
      "rewardSompi":active.then_some((r.capital>>64) as u64),
      "fundedSompi":active.then_some(r.capital as u64),
      "expiresExclusiveEpoch":if started {r.epoch.checked_add(first_lead::t12::EXEC_V4_EPOCHS)}else{None},
      "budgetReady":!roll_pending&&pool_at_epoch(b,e.index)&&live(&r,e.index)&&eligible(b,id,e.index),
      "requiresSignedQuoteAndServiceChecks":true
    }))
}

/// Isolate the reserve and Final folds from BFT and the network in unit tests.
/// Preconditions here are only the selected market opening and joint Ready.
/// The caller must still reserve the slot through the regular EXEC entry point.
#[cfg(test)]
pub(crate) fn prefunded_listing_for_test(b: &mut Book, id: Hash64, price: u64) {
    let mut journal = Vec::new();
    let epoch = b.header.allocation.unwrap().index;
    b.accrue(price, &mut journal);
    advance(b, epoch, price, price, true, |_| false, &mut journal).unwrap();
    on_opening(b, id, 0, &mut journal).unwrap();
    advance(b, epoch, price, 0, true, |m| m == id, &mut journal).unwrap();
    assert_eq!(b.model_available(&id), 0);
    assert!(matches(b, id, price));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;
    include!("first_exec/planned_tests.rs");
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn bond() -> PalwBondKeyV2 {
        PalwBondKeyV2(TransactionOutpoint::new(h(100), 1))
    }
    fn book() -> (PalwBondBudgetPolicyV1, Book) {
        let p = crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1();
        let mut b = Book::new(0, &p);
        let alloc = palw_model_bond_allocation_estimate_v1();
        b.assign(&alloc, bond(), &[(h(1), 7000), (h(2), 7000)], 1, 14000, 0, |_| true, &mut vec![]).unwrap();
        roll(&mut b, 2);
        (p, b)
    }
    fn roll(b: &mut Book, e: u64) {
        b.roll_epoch_v3(
            &palw_model_bond_allocation_estimate_v1(),
            e,
            e * 720,
            |_| (14000, true),
            &BTreeMap::new(),
            |_, a| a,
            &mut vec![],
        );
    }
    #[test]
    fn genesis_exec_has_its_own_boundary_and_no_migration_census() {
        let (policy, mut b) = book();
        let mirror = PalwBondBudgetMirrorV1 {
            from_daa: 0, policy, allocation: Some((0, palw_model_bond_allocation_estimate_v1())),
        };
        let card = first_lead::Policy {
            activation: 0, epoch_daa: 720, epoch_reward_limit: 100, dedicated_leads: 1,
            dedicated_reward: 5, lead_reward: 5, lifetime_daa: 720, budget_digest: mirror.policy.digest(),
        };
        let exec = GenesisExec { activation_daa: 1450, reward_sompi: 5, slots: 2 };
        let schedule = Schedule::Genesis(exec, card);
        assert!(!schedule.active_at(1449));
        assert!(schedule.active_at(1450));
        assert!(schedule.active_at(1451));
        assert!(!schedule.exec_checkpoint_matches(1449, Some(&b)));
        first_lead::Rule {
            plans: vec![], epoch: 2, first_blocks: PALW_BUDGET_BLOCK_UNIT_V1, first_reward: 5, total_reward: 100, actual_carve: false,
        }.apply(&mut b, &mirror, 1449, |_| true, &mut vec![]).unwrap();
        assert!(schedule.exec_checkpoint_matches(1449, Some(&b)));
        assert!(!schedule.exec_checkpoint_matches(1450, Some(&b)));
        assert!(GenesisExec { activation_daa: u64::MAX - 1, ..exec }.validate(card).is_err());
        let parent = PalwChainStateV2::genesis();
        let mut j = vec![];
        b.accrue(20, &mut j);
        tick(&mut b, &parent, &mirror, schedule, 5, 1449, Some(1), 20, &mut j).unwrap();
        assert!(needs_census(&b));
        b.accrue(3, &mut j);
        tick(&mut b, &parent, &mirror, schedule, 5, 1450, Some(1), 3, &mut j).unwrap();
        assert_eq!(deduction(&b, 2), 3);
        assert!(entry(&b, h(1)).is_none() && entry(&b, h(2)).is_none());
        assert!(!schedule.exec_checkpoint_matches(1449, Some(&b)));
        assert!(schedule.exec_checkpoint_matches(1450, Some(&b)));
        assert!(schedule.exec_checkpoint_matches(1451, Some(&b)));
        assert!(!schedule.exec_checkpoint_matches(2160, Some(&b)));
        let mut wrong = b.clone();
        wrong.header.policy_digest = h(203);
        assert!(!schedule.exec_checkpoint_matches(1451, Some(&wrong)));
        assert!(tick(&mut b, &parent, &mirror, schedule, 6, 1451, Some(1), 2, &mut j).is_err());
        for slots in [0, 8] {
            assert!(GenesisExec { slots, ..exec }.validate(card).is_err());
        }
        for i in 0..3 {
            plan_with_limit(&mut b, h(30 + i), h(40 + i), 1700, schedule.slots(), &mut j).unwrap();
        }
        assert_eq!(plans::view(&b, None).unwrap().len(), 2);
        assert!(schedule.exec_checkpoint_matches(1451, Some(&b)));
        let smaller = Schedule::Genesis(GenesisExec { slots: 1, ..exec }, card);
        assert!(!smaller.exec_checkpoint_matches(1451, Some(&b)));

        // A structurally valid budget alone cannot establish a current
        // proposal. Do not release its funds on missing admission history.
        let before = b.clone();
        j.clear();
        assert!(tick(&mut b, &parent, &mirror, schedule, 5, 1451, Some(1), 0, &mut j).is_err());
        assert_eq!(b, before);
        assert!(j.is_empty());
    }

    fn step(b: &mut Book, carve: u64, ready: bool) {
        let e = b.header.allocation.unwrap().index;
        b.accrue(carve, &mut vec![]);
        for id in [h(1), h(2)] {
            enroll(b, id, 1, false, &mut vec![]);
        }
        advance(b, e, 5, carve, ready, |_| true, &mut vec![]).unwrap();
    }
    #[test]
    fn first_exec_standby_funds_listing_without_an_assignment_or_daa_step() {
        let (_, mut b) = book();
        let id = h(9);
        let e = b.header.allocation.unwrap().index;
        assert!(b.model_row(&id).is_none());
        b.accrue(9, &mut vec![]);
        advance(&mut b, e, 5, 9, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(deduction(&b, e), 5);
        on_opening(&mut b, h(10), 0, &mut vec![]).unwrap();
        on_opening(&mut b, id, 0, &mut vec![]).unwrap();
        advance(&mut b, e, 5, 0, true, |_| true, &mut vec![]).unwrap();
        let winner = id.min(h(10));
        assert_eq!(view(&b, winner, false).unwrap()["budgetReady"], true);
        assert_eq!(entry(&b, id.max(h(10))).unwrap().capital, QUEUED);
        assert_eq!(deduction(&b, e), 5);
        assert_eq!(b.model_available(&winner), 0);
        let status = pool_view(&b, Some(&winner), false, 1).unwrap();
        assert_eq!(status["models"][0]["budgetReady"], true);
        assert_eq!(status["standbySompi"], 0);
        assert_eq!(status["ordinaryAccruedSompi"], 4);
        b.accrue(5, &mut vec![]);
        advance(&mut b, e, 5, 5, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(view(&b, id.max(h(10)), false).unwrap()["budgetReady"], true);
        assert_eq!(deduction(&b, e), 10);
        mark_used(&mut b, winner, e, &mut vec![]);
        on_opening(&mut b, winner, 1, &mut vec![]).unwrap();
        assert_eq!(entry(&b, winner).unwrap().capital, USED);
    }
    #[test]
    fn first_exec_standby_is_bounded_and_cannot_be_refilled_from_prior_ordinary_income() {
        let (_, mut b) = book();
        let epoch = b.header.allocation.unwrap().index;
        b.accrue(100, &mut vec![]);
        for i in 1..=10 {
            let id = h(1000 + i);
            on_opening(&mut b, id, i, &mut vec![]).unwrap();
            b.accrue(9, &mut vec![]);
            advance(&mut b, epoch, 5, 9, true, |_| true, &mut vec![]).unwrap();
            assert_eq!(deduction(&b, epoch), i.min(7) * 5);
            assert_eq!(view(&b, id, false).unwrap()["budgetReady"], i <= 7);
            assert!(b.header.allocation.unwrap().accrued_sompi - deduction(&b, epoch) >= 100);
        }
        let before = b.clone();
        advance(&mut b, epoch, 5, 0, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(b, before);
    }
    #[test]
    fn first_exec_intake_view_separates_current_service_from_protected_money() {
        let (_, mut b) = book();
        let id = h(90);
        prefunded_listing_for_test(&mut b, id, 5);
        for (authorized, ready) in [(true, None), (true, Some(false)), (false, Some(true)), (true, Some(true))] {
            let observation = intake_view(&b, id, false, authorized, ready).unwrap();
            assert_eq!(observation["budgetReady"], authorized && ready == Some(true));
            assert_eq!(observation["fundedSompi"], 5);
            assert_eq!(observation["status"], "reserved");
        }
        b.models.remove(&pool());
        assert_eq!(intake_view(&b, id, false, true, Some(true)).unwrap()["budgetReady"], false);
    }

    #[test]
    fn first_exec_stopped_market_and_ordinary_use_cannot_reopen() {
        let (_, mut b) = book();
        let id = h(90);
        let epoch = b.header.allocation.unwrap().index;
        on_opening(&mut b, id, 0, &mut vec![]).unwrap();
        b.accrue(5, &mut vec![]);
        advance(&mut b, epoch, 5, 5, true, |_| false, &mut vec![]).unwrap();
        assert_eq!(view(&b, id, false).unwrap()["budgetReady"], false);
        advance(&mut b, epoch, 5, 0, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(view(&b, id, false).unwrap()["budgetReady"], true);
        advance(&mut b, epoch, 5, 0, true, |_| false, &mut vec![]).unwrap();
        on_opening(&mut b, id, 1, &mut vec![]).unwrap();
        assert_eq!(view(&b, id, false).unwrap()["status"], "expired");
        mark_used(&mut b, h(91), epoch, &mut vec![]);
        on_opening(&mut b, h(91), 2, &mut vec![]).unwrap();
        assert_eq!(view(&b, h(91), false).unwrap()["status"], "used");
    }
    #[test]
    fn first_exec_migration_retains_zero_reward_attempt_and_rider_at_the_pin_daa() {
        for origin in [PalwBudgetOriginV1::Attempt, PalwBudgetOriginV1::Rider] {
            let (p, mut b) = book();
            let mut j = vec![];
            let id = h(7);
            assert!(b.model_row(&id).is_none());
            let ask = PalwBudgetAskV1 { block_units: 1, ..Default::default() };
            let grant = b
                .reserve_claim_v1(&p, crate::constants::MAX_SOMPI, h(21), bond(), Some(id), 1441, ask, origin, &mut j)
                .unwrap();
            assert_eq!(grant.reward_sompi, 0);
            if origin == PalwBudgetOriginV1::Attempt {
                assert_eq!(b.consume(&h(21), PalwBudgetDimV1::BlockUnits, 1, true, &mut j), Some(Ok(1)));
                b.transfer_block_units_v1(&h(21), 1, &mut j).unwrap();
                assert_eq!(b.claim_row(&h(21)).unwrap().reserved.block_units, 0);
            }
            b.forget(&h(21), &mut j);
            b.release_due(1441 + p.window_daa - 1, &mut j);
            assert!(!b.claim_row(&h(21)).unwrap().live);
            assert_only_owner_spent(&b, id, 1441);
            b.release_due(1441 + p.window_daa, &mut j);
            assert!(b.claim_row(&h(21)).is_none());
        }
    }

    fn assert_only_owner_spent(book: &Book, id: Hash64, through_daa: u64) {
        let cohort = vec![(0, id), (1, h(2))];
        let history = first_lead::ExecHistory {
            through_daa,
            selected_block: h(50),
            census: census_digest(h(50), through_daa, &cohort, 3),
            unused_mask: 3,
        };
        let mut b = book.clone();
        migrate_cohort(&mut b, history, cohort, &mut vec![]);
        assert_eq!(entry(&b, id).unwrap().capital, USED);
        assert_eq!(entry(&b, h(2)).unwrap().capital, QUEUED);
    }

    #[test]
    fn first_exec_migration_unknown_owner_aborts_before_enrolling_any_market() {
        let (p, mut b) = book();
        let mut j = vec![];
        let cap = crate::constants::MAX_SOMPI;
        b.reserve_claim_v1(&p, cap, h(21), bond(), None, 1441, PalwBudgetAskV1::default(), PalwBudgetOriginV1::Attempt, &mut j).unwrap();
        let cohort = vec![(0, h(1)), (1, h(2))];
        let history = first_lead::ExecHistory {
            through_daa: 1441,
            selected_block: h(50),
            census: census_digest(h(50), 1441, &cohort, 3),
            unused_mask: 3,
        };
        j.clear();
        migrate_cohort(&mut b, history, cohort, &mut j);
        assert!(j.is_empty());
    }

    #[test]
    fn first_exec_migration_counts_expired_exec_cancelled_offer_and_rekeyed_offer_once() {
        use crate::palw_model_market_v1::moe2::{
            Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan,
            settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
        };
        let (p, mut base) = book();
        let id = h(1);
        let mut j = vec![];
        base.accrue(100, &mut j);
        let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
        let slot = Moe2ExecSlot {
            registration: h(10).as_bytes(),
            slot: 0,
            close: h(11),
            close_daa: 1443,
            quote: Moe2PreDrawQuote {
                funding_bond: bond(),
                model: id,
                artifact_root: h(12),
                policy: p.digest(),
                quote_anchor: h(13),
                valid_from: 1442,
                deadline: 1450,
                limits: Moe2QuantityLimits {
                    max_reward: 5,
                    max_purchase_sompi: 0,
                    min_out: 0,
                    max_purchase_units: 0,
                    max_lp_sompi: 0,
                    max_lp_units: 0,
                },
                plan: Moe2WorkerPlan::Moe3Atoms,
                price_limits: Moe2PriceLimits { max_output_slippage_bps: 0, max_purchase_impact_bps: 0 },
            },
        };
        let cap = crate::constants::MAX_SOMPI;
        let mut exec = base.clone();
        let key = slot.reservation_key();
        slot.reserve_budget(&mut exec, &p, cap, ask, &mut j).unwrap();
        exec.release_due(1451, &mut j);
        assert!(!exec.claim_row(&key).unwrap().live);
        exec.release_due(2160, &mut j);
        roll(&mut exec, 3);
        assert_eq!(exec.model_row(&id).unwrap().reserved_sompi, 0);
        assert_only_owner_spent(&exec, id, 1441);

        let offer = h(41);
        let old = h(42);
        let source_anchor = slot.quote.quote_anchor;
        let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 1451, offer, source_anchor };
        base.reserve_claim_v1(&p, cap, old, bond(), Some(id), 1442, ask, origin, &mut j).unwrap();
        let mut cancelled = base.clone();
        assert_eq!(cancelled.expire_unawarded_exec_reward(&old, &mut j), Ok(5));
        assert_eq!(cancelled.model_row(&id).unwrap().reserved_sompi, 0);
        assert_only_owner_spent(&cancelled, id, 1441);
        base.adopt_fast_job_offer_v1(old, offer, source_anchor, &slot, ask, &mut j).unwrap();
        assert!(base.claim_row(&old).is_none());
        assert_eq!(base.claim_row(&key).unwrap().accepted_daa, 1442);
        assert_eq!(base.expire_unawarded_exec_reward(&key, &mut j), Ok(5));
        base.release_due(1451, &mut j);
        assert_eq!(base.model_row(&id).unwrap().reserved_sompi, 0);
        assert_only_owner_spent(&base, id, 1441);
    }

    #[test]
    fn first_exec_census_matches_offline_ledger_reader() {
        let cohort = [(0, Hash64::from_bytes([0x22; 64])), (1, Hash64::from_bytes([0x33; 64]))];
        let block = Hash64::from_bytes([0x11; 64]);
        assert_eq!(
            census_digest(block, 33520, &cohort, 2).to_string(),
            "d2affca366e06d1d3e6d6ebca7fac8f0524b7ef2541a08e073e8da1656cc9289b8d356aac6a3ef9ca2e6bb1c9fa5d2e9cc430b5af18201e0e1290c7056d15c36"
        );
        assert_ne!(census_digest(block, 33520, &cohort, 1), census_digest(block, 33520, &cohort, 2));
    }
    #[test]
    fn first_exec_partial_lapse_routes_only_the_new_carve_to_the_next_listing_or_standby() {
        for queued in [true, false] {
            let (_, mut b) = book();
            let e = b.header.allocation.unwrap().index;
            let (lost, next) = (h(50), h(51));
            on_opening(&mut b, lost, 0, &mut vec![]).unwrap();
            if queued {
                on_opening(&mut b, next, 1, &mut vec![]).unwrap();
            }
            b.accrue(3, &mut vec![]);
            advance(&mut b, e, 5, 3, true, |_| true, &mut vec![]).unwrap();
            assert_eq!(entry(&b, lost).unwrap().capital as u64, 3);
            b.accrue(4, &mut vec![]);
            let before = b.clone();
            let mut journal = vec![];
            advance(&mut b, e, 5, 4, true, |m| m != lost, &mut journal).unwrap();
            assert_eq!(entry(&b, lost).unwrap().capital, LAPSED);
            assert_eq!(deduction(&b, e), 7);
            if queued {
                assert_eq!(entry(&b, next).unwrap().capital as u64, 4);
                assert!(!matches(&b, next, 5));
            }
            assert_eq!(b.models[&pool()].capital >> 64, if queued { 0 } else { 4 });
            let after = b.clone();
            for write in journal.iter().rev() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = write else { panic!() };
                b.apply_row(*table, key, old, new, true).unwrap();
            }
            assert_eq!(b, before);
            advance(&mut b, e, 5, 4, true, |m| m != lost, &mut vec![]).unwrap();
            assert_eq!(b, after);
            roll(&mut b, e + 1);
            if !queued {
                on_opening(&mut b, next, 1, &mut vec![]).unwrap();
            }
            b.accrue(5, &mut vec![]);
            advance(&mut b, e + 1, 5, 5, true, |_| true, &mut vec![]).unwrap();
            assert_eq!(deduction(&b, e + 1), 1);
            assert!(matches(&b, next, 5));
            assert_eq!(entry(&b, lost).unwrap().capital, LAPSED);
        }
    }

    #[test]
    fn first_exec_ready_at_epoch_end_starts_without_new_carve_or_another_listing() {
        let (_, mut b) = book();
        let e = b.header.allocation.unwrap().index;
        let first = h(70).min(h(71));
        let second = h(70).max(h(71));
        for id in [second, first] {
            on_opening(&mut b, id, 0, &mut vec![]).unwrap();
        }
        b.accrue(5, &mut vec![]);
        advance(&mut b, e, 5, 5, false, |_| true, &mut vec![]).unwrap();
        assert!(!matches(&b, first, 5));
        // The block that accepts PREPARED has already credited its carve.
        b.accrue(5, &mut vec![]);
        advance(&mut b, e, 5, 5, false, |_| true, &mut vec![]).unwrap();
        advance(&mut b, e, 5, 0, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(entry(&b, first).unwrap().epoch, e);
        assert!(matches(&b, first, 5));
        assert_eq!(entry(&b, second).unwrap().capital, QUEUED);
        assert_eq!(deduction(&b, e), 5);
        assert_eq!(b.models[&pool()].capital >> 64, 0);
        roll(&mut b, e + 1);
        b.accrue(5, &mut vec![]);
        advance(&mut b, e + 1, 5, 5, true, |_| true, &mut vec![]).unwrap();
        assert!(matches(&b, first, 5) && matches(&b, second, 5));
        roll(&mut b, e + 2);
        advance(&mut b, e + 2, 5, 0, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(entry(&b, first).unwrap().capital, LAPSED);
        assert!(matches(&b, second, 5));
        assert_eq!(deduction(&b, e + 2), 0);
    }

    #[test]
    fn first_exec_delayed_ready_keeps_unallocated_listing_and_bounds_backlog() {
        let (_, mut b) = book();
        let e = b.header.allocation.unwrap().index;
        let id = h(81);
        let other = h(82);
        on_opening(&mut b, id, 0, &mut vec![]).unwrap();
        on_opening(&mut b, other, 1, &mut vec![]).unwrap();
        for _ in 0..3 {
            b.accrue(5, &mut vec![]);
            advance(&mut b, e, 5, 5, false, |_| true, &mut vec![]).unwrap();
            assert_eq!(view(&b, id, false).unwrap()["status"], "waitingForJointReady");
            assert!(!matches(&b, id, 5));
            assert_eq!(deduction(&b, e), 5);
            assert_eq!(entry(&b, other).unwrap().capital, QUEUED);
        }
        advance(&mut b, e, 5, 0, true, |_| true, &mut vec![]).unwrap();
        assert!(matches(&b, id, 5));
        assert!(b.model_row(&id).is_none());
        assert_eq!(deduction(&b, e), 5);
        assert!(!matches(&b, other, 5));
    }
    #[test]
    fn first_exec_prefunded_job_transfers_at_the_listing_daa() {
        let (p, mut b) = book();
        let epoch = b.header.allocation.unwrap().index;
        let id = h(89);
        let price = 444_562_014_000;
        b.accrue(price, &mut vec![]);
        advance(&mut b, epoch, price, price, true, |_| true, &mut vec![]).unwrap();
        assert_eq!(pool_view(&b, None, false, 1).unwrap()["standbySompi"], price);
        on_opening(&mut b, id, 1, &mut vec![]).unwrap();
        advance(&mut b, epoch, price, 0, true, |_| true, &mut vec![]).unwrap();
        let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 1520, offer: h(71), source_anchor: h(72) };
        let ask = PalwBudgetAskV1 { reward_sompi: price, liability_sompi: 1_778_248_056_000, ..Default::default() };
        assert_eq!(b.model_available(&id), 0);
        let mut j = vec![];
        assert_eq!(
            b.reserve_first_exec_v1(&p, crate::constants::MAX_SOMPI, h(22), bond(), id, 1440, ask, origin, &mut j),
            Ok(Some(u64::MAX))
        );
        assert_eq!(b.claim_row(&h(22)).unwrap().reserved.reward_sompi, price);
        assert_eq!(deduction(&b, epoch), price);
        assert_eq!(view(&b, id, false).unwrap()["status"], "used");
    }
    #[test]
    fn first_exec_partial_before_roll_then_wait_for_tb1_and_expire_once() {
        let (_, mut b) = book();
        b.accrue(100, &mut vec![]);
        step(&mut b, 3, false);
        let id = h(1).min(h(2));
        let other = h(1).max(h(2));
        assert_eq!(b.model_available(&id), 50);
        assert_eq!(entry(&b, id).unwrap().capital as u64, 3);
        assert_eq!(entry(&b, other).unwrap().capital, QUEUED);
        roll(&mut b, 3);
        step(&mut b, 4, false);
        assert_eq!(deduction(&b, 3), 2);
        assert_eq!(b.model_available(&id), 1);
        assert_eq!(view(&b, id, false).unwrap()["status"], "waitingForJointReady");
        roll(&mut b, 4);
        step(&mut b, 5, true);
        assert_eq!(deduction(&b, 4), 5);
        for m in [id, other] {
            assert_eq!(view(&b, m, false).unwrap()["budgetReady"], true);
            assert_eq!(view(&b, m, true).unwrap()["budgetReady"], false);
        }
        roll(&mut b, 5);
        step(&mut b, 2, true);
        assert!(live(&entry(&b, id).unwrap(), 5));
        assert_eq!(deduction(&b, 5), 2); // standby for a future opening
        roll(&mut b, 6);
        step(&mut b, 5, true);
        assert_eq!(entry(&b, id).unwrap().capital, LAPSED);
        enroll(&mut b, id, 0, false, &mut vec![]);
        assert_eq!(entry(&b, id).unwrap().capital, LAPSED);
    }
    #[test]
    fn first_exec_exact_liability_replay_and_single_debit() {
        let (p, mut b) = book();
        step(&mut b, 5, true);
        let id = h(1).min(h(2));
        let origin = PalwBudgetOriginV1::Moe2ExecBound { expires_at: 2200, close: h(19), slot: 1 };
        let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
        let mut j = vec![];
        let before = b.clone();
        let reserve = |b: &mut Book, a, cap, j: &mut Writes| b.reserve_first_exec_v1(&p, cap, h(20), bond(), id, 1441, a, origin, j);
        let cap = crate::constants::MAX_SOMPI;
        assert_eq!(reserve(&mut b, PalwBudgetAskV1 { block_units: 1, ..ask }, cap, &mut j), Ok(None));
        assert!(reserve(&mut b, PalwBudgetAskV1 { liability_sompi: 19, ..ask }, cap, &mut j).is_err());
        assert!(reserve(&mut b, ask, 0, &mut j).is_err());
        assert!(j.is_empty());
        assert_eq!(reserve(&mut b, ask, cap, &mut j), Ok(Some(u64::MAX)));
        assert_eq!(reserve(&mut b, ask, cap, &mut j), Ok(None));
        assert_eq!(b.models[&id].reserved_sompi, 0);
        assert_eq!(b.claim_row(&h(20)).unwrap().model, Some((id, u64::MAX)));
        let after = b.clone();
        for undo in [true, false] {
            for i in 0..j.len() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = &j[if undo { j.len() - i - 1 } else { i }] else { panic!() };
                b.apply_row(*table, key, old, new, undo).unwrap();
            }
            assert!(b == if undo { before.clone() } else { after.clone() });
        }
        roll(&mut b, 3);
        step(&mut b, 5, true);
        assert_eq!(entry(&b, id).unwrap().capital, USED);
        assert_eq!(b.claim_row(&h(20)).unwrap().model, Some((id, u64::MAX)));
    }
}
