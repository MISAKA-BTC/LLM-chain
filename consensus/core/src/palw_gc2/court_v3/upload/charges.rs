//! Internal accounting evidence. The payer's ordinary fee input is never
//! consumed from the dedicated grant or included in recovery amounts.
use super::*;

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
        if stored != e.stored || self.fees != quote.settle(remaining, self.measured_units, stored, &self.failed)? {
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
