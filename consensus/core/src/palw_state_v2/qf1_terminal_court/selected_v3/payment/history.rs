//! Reverse the actual reporter budget tick. A retired temporary income
//! receipt can be reopened only with both the native retirement and its
//! physical payout. Never search a coinbase by value or recipient.
use super::*;
use crate::{
    api::{CourtDrainV3, CourtReporterV3},
    palw_bond_budget_v1::{PALW_BUDGET_TABLE_CLAIMS_V1 as CLAIMS, PalwBudgetClaimRowV1 as Debt, PalwBudgetVectorV1 as Vector},
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_state_v2::{PalwBondKeyV2 as Bond, PalwPayoutV2 as Payout, PalwStateParamsV2 as Params},
};

pub(in super::super) mod grant;
mod material;
mod one_shot;
mod reveal;
mod tick;
mod window;
pub(in crate::palw_state_v2) use tick::check_reporter_tick;

struct Held<T>(T, Option<NativeDemandLeaseV1>);

fn add<K: Ord, T>(map: &mut BTreeMap<K, Held<T>>, key: K, value: T) -> io::Result<()> {
    let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<K, Held<T>>() as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
    let std::collections::btree_map::Entry::Vacant(slot) = map.entry(key) else { return Err(invalid()) };
    let entry = slot.insert(Held(value, lease));
    if let Some(l) = &entry.1 {
        l.materialized_v1();
    }
    Ok(())
}

struct Award {
    offence: Hash64,
    claim: Hash64,
    payee: Hash64,
    next: Option<Debt>,
    decision: Observed,
    import: material::Import,
}

#[derive(Default)]
pub(in super::super) struct Trace {
    // Even without an award the original ruling can consume a lot.
    // Hold only the selected receipt until its first transition is seen.
    rulings: BTreeMap<Hash64, Held<Option<(Observed, Qf1RefutationReceipt)>>>,
    awards: BTreeMap<Hash64, Held<Award>>,
    migrated: bool,
    reserves: BTreeMap<Hash64, Held<reveal::Reserve>>,
    reveal_end: Option<u64>,
    singles: BTreeMap<Hash64, Held<one_shot::Right>>,
    decisions: BTreeMap<Hash64, Held<(u64, usize)>>,
    payees: BTreeMap<Hash64, Held<()>>,
    bonds: BTreeMap<Bond, Held<()>>,
    // Candidates survive only to their corresponding earlier queue
    // insertion, including when an unrelated user has the same payee.
    outputs: BTreeMap<Hash64, Held<(Hash64, CourtDrainV3, usize)>>,
    retired: BTreeMap<Hash64, Held<(Hash64, Debt, Option<material::Receipt>, usize)>>,
    expired: BTreeMap<Hash64, Held<(Hash64, Debt, material::Expiry)>>,
    observed: Option<CourtReporterV3>,
}

impl Trace {
    pub(in super::super) fn tracks_drain(&self, key: Hash64, payload: Hash64) -> bool {
        self.singles.contains_key(&key) || self.payees.contains_key(&payload)
    }

    fn register(&mut self, claim: Hash64, offence: Hash64, payee: Hash64, debt: Debt, decision: Observed) -> io::Result<()> {
        if !self.bonds.contains_key(&debt.bond) {
            add(&mut self.bonds, debt.bond, ())?;
        }
        if !self.payees.contains_key(&payee) {
            add(&mut self.payees, payee, ())?;
        }
        self.expect_issue(decision)?;
        add(
            &mut self.awards,
            native_reporter_binding_id_v1(offence),
            Award { offence, claim, payee, next: Some(debt), decision, import: material::Import::Absent },
        )
    }

    fn expect_issue(&mut self, decision: Observed) -> io::Result<()> {
        if let Some(Held((daa, left), _)) = self.decisions.get_mut(&decision.block) {
            if *daa != decision.daa {
                return Err(invalid());
            }
            *left = left.checked_add(1).ok_or_else(invalid)?;
        } else {
            add(&mut self.decisions, decision.block, (decision.daa, 1))?;
        }
        Ok(())
    }

    fn issued(&mut self, decision: Observed) -> io::Result<()> {
        let Held((_, left), _) = self.decisions.get_mut(&decision.block).ok_or_else(invalid)?;
        *left = left.checked_sub(1).ok_or_else(invalid)?;
        Ok(())
    }

    pub(in super::super) fn include(&mut self, state: &State, claim: Hash64, decision: Observed, display: bool) -> io::Result<bool> {
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        let selected = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
        let ruling = selected.adverse.ok_or_else(invalid)?;
        if selected.claim != claim || ruling.0 != decision || ruling.1.decision != decision.block {
            return Err(invalid());
        }
        add(&mut self.rulings, claim, Some(ruling))?;
        let observed = basis::basis(state, claim, |item, funded| {
            self.include_reserve(state, item, decision)?;
            if item.awarded == 0 {
                return Ok(());
            }
            let Some((_, debt)) = funded else {
                return self.register_single(state, item, decision);
            };
            if debt.accepted_daa < decision.daa {
                return Err(invalid());
            }
            self.register(claim, item.offence, item.beneficiary.ok_or_else(invalid)?, debt, decision)?;
            Ok(())
        })?;
        // Extend the undo walk even when there is no funded award.
        if display && let Some((basis, funded, redeemed)) = observed {
            let report = CourtReporterV3 { basis, funded, redeemed, paid: 0, queued: 0, tranches: 0, history: basis };
            if self.observed.replace(report).is_some() {
                return Err(invalid());
            }
        }
        Ok(observed.is_some())
    }

    // Called in the existing reverse CLAIM pass after the native child
    // check has reconciled the bond, lot, balance and consumed offence.
    pub(in super::super) fn cross_ruling(
        &mut self,
        claim: Hash64,
        point: &Point,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
    ) -> io::Result<()> {
        let Some(Held(expected, _)) = self.rulings.get_mut(&claim) else { return Ok(()) };
        let child: Selected = borsh::from_slice(new.ok_or_else(invalid)?)?;
        if child.claim != claim || child.adverse != *expected {
            return Err(invalid());
        }
        let before = old.map(borsh::from_slice::<Selected>).transpose()?;
        if before.is_some_and(|row| row.claim != claim) {
            return Err(invalid());
        }
        let previous = before.and_then(|row| row.adverse);
        if previous != *expected {
            let (at, _) = expected.as_ref().ok_or_else(invalid)?;
            if previous.is_some() || (point.block, point.daa_score) != (at.block, at.daa) {
                return Err(invalid());
            }
            *expected = None;
        }
        Ok(())
    }

    pub(in super::super) fn finish(&self) -> io::Result<Option<CourtReporterV3>> {
        if self.rulings.values().any(|r| r.0.is_some())
            || !self.decisions.is_empty()
            || self.reveal_end.is_some()
            || self.reserves.values().any(|r| !r.0.complete())
            || self.awards.values().any(|a| a.0.next.is_some())
            || self.singles.values().any(|right| !right.0.complete())
            || self.observed.is_some_and(|v| v.paid.checked_add(v.queued) != Some(v.redeemed))
        {
            return Err(invalid());
        }
        Ok(self.observed)
    }

    pub(in super::super) fn rewind(
        &mut self,
        tip: &State,
        point: &Point,
        entries: &[Entry],
        payout: Option<(Hash64, Option<u32>)>,
        params: &Params,
    ) -> io::Result<()> {
        if !self.reserves.is_empty() {
            self.rewind_reserves(point, entries, params.window_receipt())?;
        }
        if !self.singles.is_empty() {
            self.rewind_singles(point, entries, payout, params)?;
        }
        if self.awards.is_empty() {
            return self.close_decision(point);
        }
        let now = point.daa_score;
        let window = params.bond_budget().ok_or_else(invalid)?.policy.window_daa;
        // Read progress in reverse before discarding candidate outputs.
        // Native redeem writes the debt followed by its income in one
        // journal, then the original fence marker (when active) and payout.
        let mut stop = entries.len();
        for (i, e) in entries.iter().enumerate().rev() {
            if let Entry::BondBudgetHeader { old: Some(before), new: Some(after) } = e
                && before.version < PALW_BOND_BUDGET_STATE_VERSION_V3
                && after.version == PALW_BOND_BUDGET_STATE_VERSION_V3
            {
                // Later redemptions, even on this very tick, have already
                // been unwound. This is the original remaining principal.
                if self.migrated || !params.material_income_active_at(now) {
                    return Err(invalid());
                }
                self.check_import(&entries[i + 1..], params)?;
                self.migrated = true;
                continue;
            }
            let Entry::BondBudgetRow { table: CLAIMS, key, old, new } = e else { continue };
            let key = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
            let Some(Held(a, _)) = self.awards.get_mut(&key) else { continue };
            let next = a.next.take().ok_or_else(invalid)?;
            if now < next.accepted_daa || new.as_deref() != Some(borsh::to_vec(&next)?.as_slice()) {
                return Err(invalid());
            }
            let rooted = params.material_income_active_at(next.accepted_daa);
            let run = &entries[i + 1..stop];
            let Some(old) = old else {
                // A later winner reveal cannot convert an existing
                // one-shot right to a permanent tranche debt.
                if next.consumed != Vector::ZERO || now != next.accepted_daa || !params.reporter_income_active_at(a.decision.daa) {
                    return Err(invalid());
                }
                let root = rooted.then_some(a.claim);
                grant::check(
                    &entries[..stop],
                    i,
                    a.offence,
                    a.payee,
                    a.decision.daa,
                    next,
                    root,
                    params.settlement_once_active_at(now),
                )?;
                let book = tip.bond_budget().ok_or_else(invalid)?;
                if book.header.version >= PALW_BOND_BUDGET_STATE_VERSION_V3 || rooted {
                    let debt = *book.claims.get(&key).ok_or_else(invalid)?;
                    if !rooted && !self.migrated {
                        return Err(invalid());
                    }
                    material::current(tip, a.claim, key, debt)?;
                }
                let decision = a.decision;
                self.issued(decision)?;
                stop = i;
                continue;
            };
            let previous: Debt = borsh::from_slice(old)?;
            let tranche = Tranche::from_progress(key, a.payee, previous, next)?;
            let (queue, income) = (tranche.queue, tranche.income);
            tranche.check_creation(run, now, window, params.settlement_once_active_at(now))?;
            let drain = self.outputs.remove(&queue).map(|v| v.0);
            let retired = self.retired.remove(&income).map(|v| v.0);
            // The budget tick consumes only queues already drained into
            // this coinbase. Compare journal positions, not output indices:
            // a compact payout may not have a separate physical index.
            if let (Some((_, _, drained)), Some((_, _, _, confirmed))) = (drain, retired)
                && drained >= confirmed
            {
                return Err(invalid());
            }
            let drain = drain.map(|(payee, output, _)| (payee, output));
            let payment = retired.map(|(block, row, _, _)| (block, row));
            let output = tranche.payment(point, tip.pending_payout(&queue).copied(), drain, payment)?;
            let live = tip.bond_budget_native_queue_income_v1(queue, &next.bond);
            // An absent cache entry must reopen through its actual expiry
            // delta. A sufficiently late tip alone never substitutes for it.
            let expired = self.expired.remove(&income).map(|v| v.0);
            // The material fence rebinds a funded reporter remainder
            // using its consumed verdict before enabling later transfers.
            // An older queue remains a separate legacy cash receipt.
            if params.material_income_active_at(now) {
                let stage = match (retired, expired) {
                    (None, None) => material::Stage::Queued,
                    (Some((_, _, Some(r), _)), None) => material::Stage::Paid(r),
                    (Some((_, _, Some(r), _)), Some((_, _, material::Expiry::One(end)))) if r == end => material::Stage::Expired(r),
                    _ => return Err(invalid()),
                };
                tranche.check_material(run, Some(a.claim), next, tip, now, stage)?;
            }
            match (payment, live.copied(), expired.map(|r| r.1)) {
                (Some((_, paid)), Some(r), None) | (Some((_, paid)), None, Some(r)) if r == paid => {}
                (None, Some(r), None) if r == tranche.receipt(now, now.checked_add(window).ok_or_else(invalid)?, true) => {}
                _ => return Err(invalid()),
            }
            if let Some(r) = &mut self.observed {
                tranche.record(r, point.block, output)?;
            }
            a.next = Some(previous);
            stop = i;
        }
        // Unmatched creations belong to other duties. Never carry an
        // output back across a reuse of its own key.
        for e in entries {
            match e {
                Entry::Payout { key, new: Some(_), .. } => {
                    self.outputs.remove(key);
                }
                Entry::BondBudgetRow { table: CLAIMS, key, old: None, .. } => {
                    let id = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                    self.retired.remove(&id);
                    self.expired.remove(&id);
                }
                _ => {}
            }
        }
        // Drains on this block precede its own new credits.
        let mut end = payout.and_then(|v| v.1);
        for (index, e) in entries.iter().enumerate().rev() {
            match e {
                Entry::Payout { key, old: Some(p), new: None } => {
                    if let Some(index) = &mut end {
                        *index = index.checked_sub(1).ok_or_else(invalid)?;
                    }
                    if self.payees.contains_key(&p.payload) {
                        let (transaction, _) = payout.ok_or_else(invalid)?;
                        let output = CourtDrainV3 { transaction, block: point.block, index: end, value: p.amount };
                        add(&mut self.outputs, *key, (p.payload, output, index))?;
                    }
                }
                Entry::BondBudgetRow { table: CLAIMS, key, old: Some(old), new: None } => {
                    let row: Debt = borsh::from_slice(old)?;
                    if row.origin == Origin::NativeIncomeQueued
                        && !row.live
                        && row.in_window
                        && self.bonds.contains_key(&row.bond)
                        && row.reuse_not_before <= now
                    {
                        let id = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                        if window::expired(&entries[..index], id, row) {
                            add(&mut self.expired, id, (point.block, row, material::Expiry::Missing))?;
                        }
                    }
                }
                Entry::BondBudgetRow { table: CLAIMS, key, old: Some(old), new: Some(new) } => {
                    let before: Debt = borsh::from_slice(old)?;
                    if before.origin != Origin::NativeIncomeQueued || !before.live || !self.bonds.contains_key(&before.bond) {
                        continue;
                    }
                    let after: Debt = borsh::from_slice(new)?;
                    // Other roles can retire credits for the same bond. Only
                    // a precise payment-window extension can match a drain.
                    if !after.live
                        && (Debt { live: false, ..before }) == after
                        && now.checked_add(window) == Some(after.reuse_not_before)
                    {
                        let id = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                        if window::paid(&entries[..index], id, before, window) {
                            let receipt = material::Receipt::payment(entries.get(index + 1), id, now, after.reuse_not_before);
                            add(&mut self.retired, id, (point.block, after, receipt, index))?;
                        }
                    }
                }
                _ => {
                    // The budget tick expires the material hold before
                    // releasing its income window. Reverse order keeps
                    // only the original, already metered candidate.
                    if let Some((id, receipt)) = material::Receipt::expiration(e)
                        && let Some(Held((block, _, prior), _)) = self.expired.get_mut(&id)
                        && *block == point.block
                    {
                        *prior = match *prior {
                            material::Expiry::Missing => material::Expiry::One(receipt),
                            _ => material::Expiry::Multiple,
                        };
                    }
                }
            }
        }
        self.close_decision(point)
    }

    fn close_decision(&mut self, point: &Point) -> io::Result<()> {
        if let Some(Held((daa, left), _)) = self.decisions.remove(&point.block)
            && (daa != point.daa_score || left != 0)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

struct Tranche {
    award: Hash64,
    offset: u64,
    credit: Payout,
    bond: Bond,
    queue: Hash64,
    income: Hash64,
}

impl Tranche {
    fn from_progress(award: Hash64, payload: Hash64, previous: Debt, next: Debt) -> io::Result<Self> {
        let offset = previous.consumed.reward_sompi;
        let amount = next.consumed.reward_sompi.checked_sub(offset).filter(|n| *n != 0).ok_or_else(invalid)?;
        if (Debt { consumed: Vector { reward_sompi: offset, ..Vector::ZERO }, ..next }) != previous {
            return Err(invalid());
        }
        let queue = reporter_tranche_queue_v1(award, offset);
        let income = native_queued_income_id_v1(queue, &next.bond);
        Ok(Self { award, offset, credit: Payout { payload, amount }, bond: next.bond, queue, income })
    }

    fn receipt(&self, at: u64, end: u64, live: bool) -> Debt {
        let amount = Vector { reward_sompi: self.credit.amount, ..Vector::ZERO };
        Debt {
            bond: self.bond,
            model: None,
            accepted_daa: at,
            reuse_not_before: end,
            reserved: amount,
            consumed: amount,
            origin: Origin::NativeIncomeQueued,
            open: false,
            live,
            in_window: true,
            liability_sompi: 0,
        }
    }

    fn check_creation(&self, run: &[Entry], now: u64, window: u64, fenced: bool) -> io::Result<()> {
        let Some(Entry::BondBudgetRow { table: CLAIMS, key, old: None, new: Some(bytes) }) = run.first() else {
            return Err(invalid());
        };
        let held = self.receipt(now, now.checked_add(window).ok_or_else(invalid)?, true);
        if key.as_slice() != self.income.as_byte_slice()
            || borsh::from_slice::<Debt>(bytes)? != held
            || !window::reserved(&run[1..], self.income, held)
        {
            return Err(invalid());
        }
        let expected = Obligation::with_party(Leg::ReporterAwardTranche, self.award.as_bytes(), [0; 64], self.offset);
        let marker_id = expected.id_v1();
        let mut marked = false;
        for e in &run[3..] {
            match e {
                Entry::KernelRouteRow { table: ONCE, key, old, new } if key.as_slice() == marker_id.as_slice() => {
                    let row: Marker = borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?;
                    row.validate_v1(key).map_err(|_| invalid())?;
                    if !fenced
                        || marked
                        || old.is_some()
                        || row.obligation != expected
                        || row.consumer != Consumer::BondBudgetTick
                        || row.amount != self.credit.amount
                        || row.debit != (Debit::Held { amount: row.amount })
                        || row.settled_daa != now
                    {
                        return Err(invalid());
                    }
                    marked = true;
                }
                Entry::Payout { key, old: None, new: Some(p) } if *key == self.queue && *p == self.credit && marked == fenced => {
                    return Ok(());
                }
                Entry::Payout { .. } | Entry::BondBudgetRow { table: CLAIMS, .. } => return Err(invalid()),
                _ => {}
            }
        }
        Err(invalid())
    }

    fn payment(
        &self,
        point: &Point,
        pending: Option<Payout>,
        drain: Option<(Hash64, CourtDrainV3)>,
        retired: Option<(Hash64, Debt)>,
    ) -> io::Result<Option<CourtDrainV3>> {
        match (pending, drain, retired) {
            (Some(p), None, None) if p == self.credit => Ok(None),
            (None, Some((payee, d)), Some((block, row)))
                if payee == self.credit.payload
                    && d.value == self.credit.amount
                    && d.block == block
                    && block != point.block
                    && ![block, d.transaction].contains(&Hash64::default())
                    && row == self.receipt(point.daa_score, row.reuse_not_before, false) =>
            {
                Ok(Some(d))
            }
            _ => Err(invalid()),
        }
    }

    fn record(&self, r: &mut CourtReporterV3, block: Hash64, drain: Option<CourtDrainV3>) -> io::Result<()> {
        let amount = if drain.is_some() { &mut r.paid } else { &mut r.queued };
        *amount = amount.checked_add(u128::from(self.credit.amount)).ok_or_else(invalid)?;
        r.tranches = r.tranches.checked_add(1).ok_or_else(invalid)?;
        let output = drain.map(|d| (d.block, d.transaction, d.index, d.value));
        r.history = court::hash(
            b"GC2CRT03/reporter-tranche/v1",
            &(r.history, block, self.award, self.offset, self.queue, self.income, self.credit, output),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
