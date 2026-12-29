//! Preflight for the subset of paid filings naming a *registered* dedicated
//! service source. Check the original signer keys again when reading a retained
//! filing. This does not turn a registration or a candidate into a payment.
use super::*;
use court::upload::{self, Book, Funding, Part, Start};

impl State {
    fn registered_funding(&self, book: &Book, start: &Start, f: &Funding<'_>) -> io::Result<Contract> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let row = self.gc2_selected_court_v3(book.times.claim)?.ok_or_else(invalid)?;
        let (original, contract) = registration(route, row.reservation)?;
        let authority = court::registration::by_id(contract.scope.profile, original.accepted_daa)?.ok_or_else(invalid)?;
        let source = contract.sources.iter().find(|s| s.id == start.source).ok_or_else(invalid)?;
        start.check_service(source, f.ordinary_source, f.service_balance)?;
        if contract.scope != book.scope
            || contract.limits != book.times.limits
            || book.times.manifest != contract.scope.manifest
            || book.times.original != row.original.block
            || start.case.violation.claim != row.claim
            || start.case.violation.original != row.original.block
            || book.times.g14.is_none_or(|w| row.g14.is_none_or(|(p, _)| w.origin.ms < p.ms))
            || book.times.certified.map(|(id, p)| (id, p.block, p.ms)) != row.certificate.map(|(p, id)| (id, p.block, p.ms))
            || book.times.economic.is_some() && row.missed.is_some()
            || f.calendar != &contract.calendar
            || f.service_source != source.id
            || f.payer != start.payer
            || f.refund != start.refund
            || f.prover != start.prover
            || f.quote != &start.quote
            || f.reservation != &start.booked
            || read::<Hash64>(route, SOURCE, f.ordinary_source)?.is_some()
            || !f.principals.contains_key(&start.claimant)
            || !f.principals.contains_key(&start.payer)
            || f.principals
                .iter()
                .any(|(actor, public)| !authority.signer_keys.iter().any(|(id, key)| actor == id && public.as_slice() == *key))
        {
            return Err(invalid());
        }
        Ok(contract)
    }

    /// Require the two signed approvals, part zero and the entire quote in
    /// one step. The caller supplies authenticated publication/fee inputs
    /// and the selected ordinary fee source. No native debit is implied.
    pub fn check_gc2_court_start_v3(
        &self,
        book: &Book,
        start: Start,
        first: Part,
        f: Funding<'_>,
        g14: court::Publication,
        economic: Option<court::Publication>,
    ) -> io::Result<()> {
        book.times.check_receipts(Some(g14), economic, false)?;
        let contract = self.registered_funding(book, &start, &f)?;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let reservation = read::<Hash64>(route, SOURCE, start.source)?.ok_or_else(invalid)?;
        if read::<u64>(route, ACTIVE, reservation)?.is_none()
            || self.selected_rate_clock_ms()?.is_none_or(|ms| ms > first.accepted.ms || ms < book.times.clock)
        {
            return Err(invalid());
        }
        let lo = contract.calendar.intervals.first().ok_or_else(invalid)?.0;
        let hi = contract.calendar.intervals.last().ok_or_else(invalid)?.1;
        let mut carried = f.carried.to_vec();
        for (id, _) in rows(route, ACTIVE) {
            for mut obligation in registration(route, id)?.1.reservations {
                if obligation.start <= hi && obligation.end >= lo {
                    obligation.start = obligation.start.max(lo);
                    obligation.end = obligation.end.min(hi);
                    carried.push(obligation);
                }
            }
        }
        // The projection has no durable side effects. Within it, the existing
        // calendar deduplicates exact obligations, rejecting a changed row.
        book.prepare(start, first, Funding { carried: &carried, ..f }).map(|_| ())
    }

    /// Recheck retained approvals before using a registered service grant.
    /// The balance is the original opening, never an inferred current balance.
    pub fn check_gc2_court_escrow_v3(&self, book: &Book, id: upload::Case, f: &Funding<'_>) -> io::Result<()> {
        let e = book.entries.get(&id).ok_or_else(invalid)?;
        if e.start.case != id || f.ordinary_source != e.ordinary_source {
            return Err(invalid());
        }
        self.registered_funding(book, &e.start, f)?;
        upload::authorize(&(book.scope, &e.start), f.principals, f.approved)?;
        if book.releases.contains_key(&id) {
            book.checked_release(id)?;
        } else {
            book.check_unreleased(id)?;
        }
        Ok(())
    }
}
