//! Internal accounting evidence. The payer's ordinary fee input is never
//! consumed from the dedicated grant or included in recovery amounts.
use super::*;

impl Entry {
    /// A generic release can balance without being an end-of-block
    /// native disposition. Check the original selected destination before
    /// using its refund or provider reserves, also on reopening a slot.
    pub(crate) fn check_native_release(&self, release: &Release) -> io::Result<()> {
        let at = release.accepted;
        let start = &self.start;
        if release.case != start.case
            || (release.slot, release.generation) != (start.slot, start.generation)
            || (release.source, release.payer, release.refund) != (start.source, start.payer, start.refund)
            || release.ordinary_source != self.ordinary_source
            || release.status != self.status
            || (at.group, at.order) != (u32::MAX, u32::MAX)
            || self.supply_fault.is_some()
            || !release.failed.is_empty()
        {
            return Err(invalid());
        }
        match (release.status, release.adjudicator) {
            (Status::Dismissed | Status::Refuted, Some(to)) => self.check_native_judgment(at, to, &release.failed),
            (Status::Abandoned | Status::Inconclusive, None) => Ok(()),
            _ => Err(invalid()),
        }
    }

    /// The selected native fold adjudicates at the end of the block
    /// that completed the filing. A caller cannot replace its payee or
    /// certify an individual provider failure from a successful ruling.
    pub(crate) fn check_native_judgment(&self, at: Position, recipient: Hash64, failed: &BTreeSet<Hash64>) -> io::Result<()> {
        let last = self.parts.last().ok_or_else(invalid)?;
        if at != (Position { group: u32::MAX, order: u32::MAX, ..last.accepted })
            || recipient == Hash64::default()
            || recipient != last.fee_recipient
            || !failed.is_empty()
            || self.supply_fault.is_some()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Release {
    pub(super) fn verify(&self, scope: Scope, e: &Entry) -> io::Result<()> {
        let s = &e.start;
        let quote = &s.quote;
        if self.case != s.case
            || self.slot != s.slot
            || self.generation != s.generation
            || (self.source, self.payer, self.refund) != (s.source, s.payer, s.refund)
            || self.ordinary_source != e.ordinary_source
            || self.source == self.ordinary_source
            || !nonzero(&[self.source, self.ordinary_source, self.payer, self.refund, self.accepted.block])
            || self.delivery.len() != e.parts.len()
            || self.delivery.is_empty()
            || self.occupation != quote.occupation()?
            || e.parts.last().is_none_or(|p| !self.accepted.follows(p.accepted))
            || e.parts.first().is_none_or(|p| p.accepted != e.origin)
        {
            return Err(invalid());
        }
        let decided = matches!(self.status, Status::Dismissed | Status::Refuted);
        if decided {
            let judge = self.adjudicator.ok_or_else(invalid)?;
            let ruling = hash(
                TAG,
                &(scope, self.case, self.generation, self.accepted, self.status == Status::Refuted, judge, self.measured_units),
            )?;
            if judge == Hash64::default()
                || self.ruling != Some(ruling)
                || self.measured_units == 0
                || self.accepted.ms > e.window.resolve_end
                || e.parts.len() != s.digests.len()
            {
                return Err(invalid());
            }
        } else if self.ruling.is_some()
            || self.adjudicator.is_some()
            || self.measured_units != 0
            || !matches!(self.status, Status::Abandoned | Status::Inconclusive)
        {
            return Err(invalid());
        }
        let mut total = self.occupation;
        let mut stored = 0u64;
        let mut previous = e.origin;
        for (i, (part, &payment)) in e.parts.iter().zip(&self.delivery).enumerate() {
            let charge = *quote.delivery.get(i).ok_or_else(invalid)?;
            if part.case != self.case
                || part.generation != self.generation
                || part.index as usize != i
                || part.origin != e.origin
                || !part.accepted.follows(previous)
                || part.payer != self.payer
                || part.fee_recipient == Hash64::default()
                || payment != (part.accepted, part.fee_recipient, charge)
                || s.digests.get(i) != Some(&hash(TAG, &part.data)?)
            {
                return Err(invalid());
            }
            previous = part.accepted;
            stored = stored.checked_add(part.data.len() as u64).ok_or_else(invalid)?;
            total = total.checked_add(charge).ok_or_else(invalid)?;
        }
        let remaining = quote.total()?.checked_sub(total).ok_or_else(invalid)?;
        if stored != e.stored || self.fees != quote.settle_prefix(remaining, e.parts.len(), self.measured_units, stored, &self.failed)? {
            return Err(invalid());
        }
        let service = self.fees.storage.values().try_fold(self.fees.adjudication, |n, fee| n.checked_add(*fee)).ok_or_else(invalid)?;
        if service.checked_add(self.fees.refund) != Some(remaining) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Book {
    /// Recheck the terminal and every retained canonical part before
    /// exposing provider amounts. No caller-supplied outcome is accepted.
    /// A detached Book is only arithmetic evidence; the selected reader
    /// additionally authenticates the journal and the release transition.
    pub fn checked_storage(&self, id: Case) -> io::Result<(&Release, BTreeMap<Hash64, settlement::StorageAllocation>)> {
        let release = self.checked_release(id)?;
        let entry = self.entries.get(&id).ok_or_else(invalid)?;
        let shares = entry.start.quote.storage_allocation(entry.stored, &release.failed)?;
        Ok((release, shares))
    }

    /// A previous generation can be reused only after its own amount and
    /// destination evidence still matches the retained signed job.
    pub fn checked_release(&self, id: Case) -> io::Result<&Release> {
        self.check_prefix(id, true)?;
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let r = self.releases.get(&id).ok_or_else(invalid)?;
        if id != r.case
            || r.status != e.status
            || e.remaining != 0
            || r.accepted.ms > self.times.clock
            || !self.spent.contains(&r.source)
            || self.spent.contains(&r.ordinary_source)
            || r.ruling.is_some() && self.resolved.get(&id.violation).copied() != r.ruling
            || r.status == Status::Abandoned
                && (e.supply_fault.is_some() || e.parts.len() >= e.start.digests.len() || r.accepted.ms <= e.next_end)
            || r.status == Status::Inconclusive
                && (r.accepted.ms < self.times.limits.lock_ms || e.parts.len() < e.start.digests.len() && e.supply_fault.is_none())
        {
            return Err(invalid());
        }
        r.verify(self.scope, e)?;
        Ok(r)
    }
}

/// Exact amounts due, not proof of a transfer. The source and burn rule
/// belong to the signed registration. Never substitute the ordinary fee
/// input. Delivery spans borrow the part positions and signed fee table.
#[derive(Debug)]
pub struct Charges<'a> {
    pub start: &'a Start,
    pub opening: u64,
    pub occupation: u64,
    pub parts: &'a [Part],
    pub delivery: &'a [u64],
    pub terminal: Option<&'a Release>,
    pub remaining: u64,
}

impl<'a> Charges<'a> {
    pub(super) fn derive(e: &'a Entry, prior: Option<&Entry>, terminal: Option<&'a Release>) -> io::Result<Option<Self>> {
        let quote = &e.start.quote;
        let (opening, occupation, index) =
            if let Some(old) = prior { (old.remaining, 0, old.parts.len()) } else { (quote.total()?, quote.occupation()?, 0) };
        let parts = e.parts.get(index..).ok_or_else(invalid)?;
        let delivery = quote.delivery.get(index..e.parts.len()).ok_or_else(invalid)?;
        let mut remain = opening.checked_sub(occupation).ok_or_else(invalid)?;
        for fee in delivery {
            remain = remain.checked_sub(*fee).ok_or_else(invalid)?;
        }
        if let Some(end) = terminal {
            // Release.delivery is the entire historical stream; only
            // the suffix above is newly earned by this transition.
            remain = remain.checked_sub(end.fees.adjudication).ok_or_else(invalid)?;
            for amount in end.fees.storage.values() {
                remain = remain.checked_sub(*amount).ok_or_else(invalid)?;
            }
            remain = remain.checked_sub(end.fees.refund).ok_or_else(invalid)?;
        }
        if remain != e.remaining {
            return Err(invalid());
        }
        if parts.is_empty() && terminal.is_none() {
            return Ok(None);
        }
        Ok(Some(Self { start: &e.start, opening, occupation, parts, delivery, terminal, remaining: remain }))
    }
}

impl Book {
    /// One entry per changed dedicated source. A zero-refund settlement
    /// still records the adjudicator and providers. Idempotent on replay.
    pub fn charges_since<'a>(&'a self, before: &Self) -> io::Result<BTreeMap<Hash64, Charges<'a>>> {
        self.check_prefix_of_update(before)?;
        let mut out = BTreeMap::new();
        for (case, e) in &self.entries {
            if before.releases.contains_key(case) {
                continue;
            }
            if let Some(delta) = Charges::derive(e, before.entries.get(case), self.releases.get(case))?
                && (delta.parts.iter().any(|p| p.accepted.ms < before.times.clock)
                    || delta.terminal.is_some_and(|r| r.accepted.ms < before.times.clock)
                    || out.insert(e.start.source, delta).is_some())
            {
                return Err(invalid());
            }
        }
        Ok(out)
    }
}
