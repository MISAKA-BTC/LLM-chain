//! Replay a retained book including already released generations. Fee
//! calculations are obligations; the native settlement reader must confirm
//! transfers separately. No new authorization is derived here.
use super::*;

impl Book {
    pub(super) fn check_history(&self, swept: bool) -> io::Result<Occupancy> {
        let limits = self.times.limits;
        self.times.check()?;
        if self.entries.len() as u64 > limits.cases()?
            || self.slots.len() > limits.parts.cases_per_claim as usize
            || self.spent.len() != self.entries.len()
            || self.releases.len() > self.entries.len()
            || self.resolved.len() > self.releases.len()
            || self.times.manifest != self.scope.manifest
        {
            return Err(invalid());
        }
        let mut order = BTreeMap::new();
        let mut sources = BTreeSet::new();
        let mut active_ids = BTreeSet::new();
        let mut rulings = BTreeSet::new();
        let mut usage = Occupancy::default();
        for (&id, e) in &self.entries {
            let s = &e.start;
            if !sources.insert(s.source) || order.insert((s.slot, s.generation), id).is_some() {
                return Err(invalid());
            }
            if self.releases.contains_key(&id) {
                let release = self.checked_release(id)?;
                if release.ruling.is_some() && !rulings.insert(id.violation) {
                    return Err(invalid());
                }
            } else {
                if !active_ids.insert(s.booked.id) {
                    return Err(invalid());
                }
                self.check_unreleased(id)?;
                // Between acceptance and the final sweep, other updates at
                // the same clock can be pending. Never restore such a half step.
                if swept
                    && (self.times.clock >= limits.lock_ms
                        || (self.times.clock > e.window.resolve_end) != (e.status == Status::NoSlashHold)
                        || e.parts.len() < s.digests.len() && e.supply_fault.is_none() && self.times.clock > e.next_end)
                {
                    return Err(invalid());
                }
            }
            usage.include(e, self.releases.contains_key(&id))?;
        }
        if usage.released != self.releases.len() as u64 || rulings.len() != self.resolved.len() || sources != self.spent {
            return Err(invalid());
        }
        let mut last = BTreeMap::<u32, Slot>::new();
        for ((slot, generation), id) in order {
            let origin = self.entries[&id].origin;
            if let Some(old) = last.get(&slot) {
                let released = self.releases.get(&old.case).ok_or_else(invalid)?;
                if old.generation.checked_add(1) != Some(generation)
                    || origin.ms / 1000 <= old.first_second
                    || origin.block == released.accepted.block
                    || !origin.follows(released.accepted)
                {
                    return Err(invalid());
                }
            } else if generation != 1 {
                return Err(invalid());
            }
            last.insert(
                slot,
                Slot {
                    generation,
                    first_second: origin.ms / 1000,
                    case: id,
                    released: self.releases.get(&id).map(|r| r.accepted.block),
                },
            );
        }
        if last != self.slots {
            return Err(invalid());
        }
        usage.unused = limits.parts.cases_per_claim.checked_sub(usage.active).ok_or_else(invalid)?;
        Ok(usage)
    }

    /// Require a completed selected update. The original signatures,
    /// publication receipts and ancestry are checked by the caller.
    pub fn check_snapshot(&self) -> io::Result<()> {
        self.occupancy().map(|_| ())
    }

    /// Report one newly due refund per original dedicated source. Replaying
    /// an unchanged receipt creates nothing. No lookup by payer or by amount.
    pub fn refunds_since<'a>(&'a self, before: &Self) -> io::Result<BTreeMap<Hash64, &'a Release>> {
        Ok(self
            .charges_since(before)?
            .into_iter()
            .filter_map(|(source, change)| change.terminal.filter(|r| r.fees.refund != 0).map(|row| (source, row)))
            .collect())
    }

    pub(super) fn check_prefix_of_update(&self, before: &Self) -> io::Result<()> {
        before.check_snapshot()?;
        self.check_snapshot()?;
        if self.scope != before.scope
            || self.times.claim != before.times.claim
            || self.times.original != before.times.original
            || self.times.limits != before.times.limits
            || self.times.lease != before.times.lease
            || self.times.clock < before.times.clock
            || before.times.g14.is_some() && before.times.g14 != self.times.g14
            || before.times.economic.is_some() && before.times.economic != self.times.economic
            || before.times.certified.is_some() && before.times.certified != self.times.certified
            || before.times.failure.is_some() && before.times.failure != self.times.failure
        {
            return Err(invalid());
        }
        for (id, old) in &before.entries {
            let new = self.entries.get(id).ok_or_else(invalid)?;
            if new.start != old.start
                || new.origin != old.origin
                || new.ordinary_source != old.ordinary_source
                || !new.parts.starts_with(&old.parts)
                || old.supply_fault.is_some() && new.supply_fault != old.supply_fault
                || before.releases.get(id).is_some_and(|r| self.releases.get(id) != Some(r) || new != old)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

/// Borrow independent records from the authenticated owner of a selected
/// update. No encoding, unchecked admission token or new terminal authority.
pub enum UploadRecord<'a> {
    First(&'a Start, &'a Part),
    Next(&'a Part),
    SupplyFailure { case: Case, accepted: Position, receipt: Hash64 },
}

pub struct UploadStep<'a> {
    pub g14: Publication,
    pub economic: Option<Publication>,
    pub records: &'a [UploadRecord<'a>],
    pub funding: &'a BTreeMap<Case, Funding<'a>>,
    pub failed_storage: &'a BTreeMap<Case, BTreeSet<Hash64>>,
    pub sweep: Position,
}

impl Book {
    /// A block's publication facts must have been accepted first. Fold
    /// original parts and supply failures before evaluating any timeout.
    /// The caller owns this scratch projection on error.
    pub(crate) fn replay_upload<'a>(
        &mut self,
        step: &UploadStep<'a>,
        mut first: impl FnMut(&Book, &Start, &Part, Funding<'a>) -> io::Result<()>,
    ) -> io::Result<()> {
        let cut = step.sweep;
        let mut previous = None;
        for record in step.records {
            let at = match record {
                UploadRecord::First(_, part) | UploadRecord::Next(part) => part.accepted,
                UploadRecord::SupplyFailure { accepted, .. } => *accepted,
            };
            let position = (at.group, at.order);
            if at.block != cut.block || !cut.follows(at) || previous.is_some_and(|p| p >= position) {
                return Err(invalid());
            }
            previous = Some(position);
            match record {
                UploadRecord::First(start, part) => {
                    let f = *step.funding.get(&start.case).ok_or_else(invalid)?;
                    first(self, start, part, f)?;
                    self.open((**start).clone(), (**part).clone(), f)?;
                }
                UploadRecord::Next(part) => self.append((**part).clone())?,
                UploadRecord::SupplyFailure { case, receipt, .. } => self.record_supply_failure(*case, at, *receipt)?,
            }
        }
        self.sweep(cut, step.failed_storage)
    }
}
