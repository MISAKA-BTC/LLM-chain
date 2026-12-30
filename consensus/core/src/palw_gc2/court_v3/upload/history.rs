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
        self.check_timeline()?;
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
        self.check_retained_prefix(before)
    }

    /// Compare two already selected books without replaying every historical
    /// upload. The caller still checks the new parts and their debits.
    pub(crate) fn check_retained_prefix(&self, before: &Self) -> io::Result<()> {
        if self.scope != before.scope
            || self.times.claim != before.times.claim
            || self.times.original != before.times.original
            || self.times.limits != before.times.limits
            || self.times.lease != before.times.lease
            || self.times.clock < before.times.clock
            || before.times.g14.is_none() && self.times.g14.is_some_and(|w| w.origin.ms < before.times.clock)
            || before.times.economic.is_none() && self.times.economic.is_some_and(|w| w.origin.ms < before.times.clock)
            || before.times.certified.is_none() && self.times.certified.is_some_and(|p| p.1.ms < before.times.clock)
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

impl Book {
    /// Detect skipped sweeps wherever another retained event witnesses the
    /// intervening update. Empty updates and equal-clock ancestry require the
    /// native parent/child replay and cannot be inferred from a snapshot.
    fn check_timeline(&self) -> io::Result<()> {
        type Event = (Hash64, u32, u32, bool, u64);
        if self.entries.is_empty() {
            return Ok(());
        }
        let n = self.entries.len();
        let r = self.releases.len();
        let parts = self.entries.values().try_fold(0usize, |n, e| n.checked_add(e.parts.len())).ok_or_else(invalid)?;
        let count = parts.checked_add(r).and_then(|n| n.checked_add(3)).ok_or_else(invalid)?;
        let bytes = count
            .checked_mul(std::mem::size_of::<Event>())
            .and_then(|b| b.checked_add(n.checked_mul(std::mem::size_of::<Hash64>())?))
            .and_then(|b| b.checked_add(r.checked_mul(std::mem::size_of::<(u64, Position)>())?))
            .ok_or_else(invalid)?;
        let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let mut events = Vec::<Event>::new();
        let mut inputs = Vec::<Hash64>::new();
        let mut due = Vec::<(u64, Position)>::new();
        events.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        inputs.try_reserve_exact(n).map_err(|_| io::ErrorKind::OutOfMemory)?;
        due.try_reserve_exact(r).map_err(|_| io::ErrorKind::OutOfMemory)?;
        let event = |p: Position, part| (p.block, p.group, p.order, part, p.ms);
        let times = &self.times;
        let positions = [times.g14.map(|w| w.origin), times.certified.map(|p| p.1), times.economic.map(|w| w.origin)];
        events.extend(positions.into_iter().flatten().map(|p| event(p, false)));
        for (case, e) in &self.entries {
            inputs.push(e.ordinary_source);
            events.extend(e.parts.iter().map(|p| event(p.accepted, true)));
            if let Some(release) = self.releases.get(case) {
                events.push(event(release.accepted, false));
                match release.status {
                    Status::Abandoned => due.push((e.next_end.checked_add(1).ok_or_else(invalid)?, release.accepted)),
                    Status::Inconclusive => {
                        if times.failure.is_none() {
                            return Err(invalid());
                        }
                        due.push((times.limits.lock_ms, release.accepted));
                    }
                    _ => {}
                }
            }
        }
        if let Some(owner) = lease.as_ref() {
            owner.materialized_v1();
        }
        inputs.sort_unstable();
        events.sort_unstable();
        due.sort_unstable_by_key(|p| p.0);
        if inputs.windows(2).any(|pair| pair[0] == pair[1])
            || events.windows(2).any(|pair| {
                let (a, b) = (&pair[0], &pair[1]);
                a.0 == b.0 && (a.4 != b.4 || a.3 && b.3 && (a.1, a.2) == (b.1, b.2))
            })
            || due.windows(2).any(|pair| pair[1].0 <= pair[0].1.ms && pair[1].1 != pair[0].1)
        {
            return Err(invalid());
        }
        for (_, _, _, _, ms) in events {
            let i = due.partition_point(|p| p.0 <= ms);
            if i != 0 && ms < due[i - 1].1.ms {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
