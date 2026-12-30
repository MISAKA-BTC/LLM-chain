//! Preflight for the subset of paid filings naming a *registered* dedicated
//! service source. Check the original signer keys again when reading a retained
//! filing. This does not turn a registration or a candidate into a payment.
use super::*;
use court::upload::{self, Book, Funding, Part, Start};

impl State {
    fn registered_funding(&self, book: &Book, start: &Start, f: &Funding<'_>) -> io::Result<Contract> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let CheckedSelection { row, commitment, registered: original, contract, .. } =
            self.court_selection_with_commitment(book.times.claim)?.ok_or_else(invalid)?;
        start.check_original(row.claim, row.original.block, commitment)?;
        let authority = court::registration::by_id(contract.scope.profile, original.accepted_daa)?.ok_or_else(invalid)?;
        let source = contract.sources.iter().find(|s| s.id == start.source).ok_or_else(invalid)?;
        start.check_service(source, f.ordinary_source, f.service_balance)?;
        if contract.scope != book.scope
            || contract.limits != book.times.limits
            || book.times.manifest != contract.scope.manifest
            || book.times.original != row.original.block
            || book.times.g14.is_none_or(|w| row.g14.is_none_or(|(p, _)| w.origin.ms < p.ms))
            || book.times.certified != row.certificate_position()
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
        let row = self.gc2_selected_court_v3(book.times.claim)?.ok_or_else(invalid)?;
        origin::reopen(self, &row)?;
        self.start_with_reopened_origin(&row, book, start, first, f, g14, economic)
    }

    fn start_with_reopened_origin(
        &self,
        row: &Selected,
        book: &Book,
        start: Start,
        first: Part,
        f: Funding<'_>,
        g14: court::Publication,
        economic: Option<court::Publication>,
    ) -> io::Result<()> {
        book.times.check_receipts(Some(g14), economic, false)?;
        self.registered_funding(book, &start, &f)?;
        self.check_published_price_v3(book, &start, g14, economic)?;
        let tip = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        let receipts = std::iter::once(g14).chain(economic).flat_map(|p| [(p.accepted, false), (p.supply_start, false)]);
        let anchors = [Some(row.original), row.g14.map(|p| p.0), row.certificate.map(|p| p.0)].into_iter().flatten();
        check_positions(tip, first.accepted, anchors, receipts)?;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let reservation = read::<Hash64>(route, SOURCE, start.source)?.ok_or_else(invalid)?;
        if row.claim != book.times.claim
            || reservation != row.reservation
            || read::<u64>(route, ACTIVE, reservation)?.is_none()
            || tip.ms > first.accepted.ms
            || tip.ms < book.times.clock
        {
            return Err(invalid());
        }
        let accepted = first.accepted;
        let entry = book.prepare(start, first, f)?;
        capacity::check_upload(route, book, f.carried, Some((&entry.start.booked, accepted)))
    }

    /// Recheck retained approvals before using a registered service grant.
    /// The balance is the original opening, never an inferred current balance.
    pub fn check_gc2_court_escrow_v3(&self, book: &Book, id: upload::Case, f: &Funding<'_>) -> io::Result<()> {
        self.gc2_court_escrow_basis_v3(book, id, f).map(drop)
    }

    pub(crate) fn gc2_court_escrow_basis_v3(&self, book: &Book, id: upload::Case, f: &Funding<'_>) -> io::Result<Book> {
        book.occupancy_before_sweep()?;
        book.check_capacity(f.calendar, f.carried, None, false)?;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        capacity::check_upload(route, book, f.carried, None)?;
        self.check_retained_grant(book, id, f)?;
        let selected = self.gc2_court_service_v3(book.times.claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        check_selected_grant(&selected, book, id)?;
        Ok(selected)
    }

    fn check_retained_grant(&self, book: &Book, id: upload::Case, f: &Funding<'_>) -> io::Result<()> {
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

// The native judge can be looking at the ready prefix just before
// the selected release. Match its complete paid prefix, including the
// signed provider allocation, without requiring that later ruling yet.
fn check_selected_grant(selected: &Book, book: &Book, id: upload::Case) -> io::Result<()> {
    let actual = selected.entries.get(&id).ok_or_else(invalid)?;
    let supplied = book.entries.get(&id).ok_or_else(invalid)?;
    if selected.scope != book.scope
        || selected.times.claim != book.times.claim
        || selected.times.lease != book.times.lease
        || supplied.start != actual.start
        || supplied.ordinary_source != actual.ordinary_source
        || supplied.origin != actual.origin
        || supplied.window != actual.window
        || supplied.parts != actual.parts
        || supplied.supply_fault != actual.supply_fault
        || match (book.releases.get(&id), selected.releases.get(&id)) {
            (None, Some(r)) => {
                supplied.status != upload::Status::Ready || !matches!(r.status, upload::Status::Dismissed | upload::Status::Refuted)
            }
            (given, expected) => given != expected,
        }
    {
        return Err(invalid());
    }
    Ok(())
}

fn check_step_points(
    parent: Observed,
    parent_point: &Point,
    child: Observed,
    delta: &PalwStateDeltaV2,
    cut: court::Position,
) -> io::Result<()> {
    if !child.follows(parent)
        || child.block == parent.block
        || (child.block, child.daa) != (delta.point.block, delta.point.daa_score)
        || (child.block, child.ms) != (cut.block, cut.ms)
    {
        return Err(invalid());
    }
    let mut points = delta.entries.iter().filter_map(|e| match e {
        Entry::LastPoint { old, new } => Some((old, new)),
        _ => None,
    });
    let Some((Some(old), Some(new))) = points.next() else { return Err(invalid()) };
    if points.next().is_some()
        || old != parent_point
        || (old.block, old.daa_score) != (parent.block, parent.daa)
        || new != &delta.point
    {
        return Err(invalid());
    }
    Ok(())
}

/// Cross-check supplied publication coordinates against the actual
/// parent/child cut and every known selected clock. Equality of clock or
/// DAA is not an inclusion proof. Older unknown blocks still require the
/// authenticated lease and publication originals from the carrier reader.
fn check_positions(
    previous: Observed,
    cut: court::Position,
    anchors: impl IntoIterator<Item = Observed>,
    supplied: impl IntoIterator<Item = (court::Position, bool)>,
) -> io::Result<()> {
    let mut clocks = BTreeMap::new();
    for at in std::iter::once(previous).chain(anchors) {
        if clocks.insert(at.block, at.ms).is_some_and(|ms| ms != at.ms) {
            return Err(invalid());
        }
    }
    if cut.block == Hash64::default() || clocks.get(&cut.block).is_some_and(|ms| *ms != cut.ms) {
        return Err(invalid());
    }
    for (at, already_seen) in supplied {
        if at.block == Hash64::default()
            || clocks.insert(at.block, at.ms).is_some_and(|ms| ms != at.ms)
            || if at.block == cut.block {
                already_seen || at.ms != cut.ms || (at.group, at.order) > (cut.group, cut.order)
            } else {
                at.ms > previous.ms
            }
        {
            return Err(invalid());
        }
    }
    Ok(())
}

impl State {
    /// Forward check for either redo or pre-undo. This verifies a supplied
    /// upload-only transition between two selected states. No payment or
    /// publication can be reconstructed from a clock or authorization alone.
    pub fn check_gc2_court_upload_step_v3<'a>(
        &self,
        parent: &State,
        delta: &PalwStateDeltaV2,
        before: Book,
        after: &'a Book,
        step: &upload::UploadStep<'_>,
    ) -> io::Result<BTreeMap<Hash64, &'a upload::Release>> {
        Ok(self
            .gc2_court_upload_charges_v3(parent, delta, before, after, step)?
            .into_iter()
            .filter_map(|(id, change)| change.terminal.filter(|r| r.fees.refund != 0).map(|r| (id, r)))
            .collect())
    }

    /// Reopen the parent and all grants before exposing even one new
    /// charge. No bearer of these read-only records can use them to spend.
    pub fn gc2_court_upload_charges_v3<'a>(
        &self,
        parent: &State,
        delta: &PalwStateDeltaV2,
        before: Book,
        after: &'a Book,
        step: &upload::UploadStep<'_>,
    ) -> io::Result<BTreeMap<Hash64, upload::Charges<'a>>> {
        let parent_point = parent.last_point().ok_or_else(invalid)?;
        let previous = Observed::new(parent_point, parent)?;
        let now = Observed::new(&delta.point, self)?;
        check_step_points(previous, parent_point, now, delta, step.sweep)?;
        if clocks::previous(&delta.entries, &delta.point, now)? != previous {
            return Err(invalid());
        }
        let claim = before.times.claim;
        let old = parent.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let row = self.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let contract = self.gc2_court_registration_v3(row.reservation)?.ok_or_else(invalid)?;
        if old.original != row.original
            || old.reservation != row.reservation
            || before.scope != contract.scope
            || before.times.limits != contract.limits
            || before.times.certified != old.certificate_position()
            || after.times.certified != row.certificate_position()
            || row.g14.is_none_or(|(p, _)| step.g14.accepted.ms < p.ms)
            || row.missed.is_some() && step.economic.is_some()
            || before.times.g14.is_some() && old.g14.is_none()
            || old.work != row.work
            || before.times.clock > previous.ms
            || after.times.clock > now.ms
            || before.times.original != old.original.block
            || step.funding.len() != after.entries.len()
        {
            return Err(invalid());
        }
        // The whole step shares one selected EXEC/Original. Reopen once
        // before using any first part, even if publication was earlier.
        if before.times.g14.is_none()
            || before.times.economic.is_none() && step.economic.is_some()
            || step.records.iter().any(|r| matches!(r, upload::UploadRecord::First(..)))
        {
            origin::reopen(self, &row)?;
        }
        let native = self.gc2_court_material_account_v3(claim)?.ok_or_else(invalid)?;
        let anchors = [
            Some(row.original),
            row.g14.map(|v| v.0),
            row.certificate.map(|v| v.0),
            row.adverse.map(|v| v.0),
            row.missed.map(|v| v.0),
            row.locked,
        ]
        .into_iter()
        .flatten()
        .chain(native.charges.values().map(|fee| Observed { block: fee.block, daa: fee.daa, ms: fee.ms }));
        let supplied = [(Some(step.g14), before.times.g14.is_some()), (step.economic, before.times.economic.is_some())]
            .into_iter()
            .filter_map(|(receipt, old)| receipt.map(|p| (p, old)))
            .flat_map(|(p, old)| [(p.accepted, old), (p.supply_start, old)])
            .chain(after.times.certified.map(|(_, at)| (at, before.times.certified.is_some())));
        check_positions(previous, step.sweep, anchors, supplied)?;
        let charges = after.charges_since(&before)?;
        if charges.values().any(|change| {
            let here = |at: court::Position| at.block == now.block && at.ms == now.ms;
            change.parts.iter().any(|p| !here(p.accepted)) || change.terminal.is_some_and(|r| !here(r.accepted))
        }) {
            return Err(invalid());
        }
        // The owner supplies the independent signed approvals even for
        // closed generations. A missing prefix cannot be treated as empty.
        // Reconstruct the union by reservation identity. A repeated
        // reference need not arrive in the same order on every grant.
        let mut carried = BTreeMap::new();
        for id in after.entries.keys() {
            let f = step.funding.get(id).ok_or_else(invalid)?;
            for b in f.carried {
                if carried.insert(b.id, b).is_some_and(|prior| prior != b) {
                    return Err(invalid());
                }
            }
            self.check_retained_grant(after, *id, f)?;
        }
        let carried: Vec<_> = carried.into_values().cloned().collect();
        after.check_capacity(&contract.calendar, &carried, None, false)?;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        capacity::check_upload(route, after, &carried, None)?;
        // Re-run the native plan. Unlike a standalone upload sweep it
        // includes same-block judgments and their actual payout deltas.
        // Neither supplied book is authoritative, even at an equal clock.
        docket::check_upload_change((parent, previous, &before), (self, now, after), delta, step)?;
        Ok(charges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escrow_reopens_the_selected_provider_and_cannot_import_a_forfeiture() {
        let h = Hash64::from_u64_word;
        let (prefix, part) = upload::test_filing_prefix();
        let id = part.case;
        let at = court::Position { block: h(98), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        let mut selected = prefix.clone();
        selected.sweep(at, &[(id, BTreeSet::new())].into()).unwrap();
        check_selected_grant(&selected, &selected, id).unwrap();
        check_selected_grant(&prefix, &prefix, id).unwrap();
        assert!(check_selected_grant(&selected, &prefix, id).is_err());

        let mut repriced = prefix.clone();
        let q = &mut repriced.entries.get_mut(&id).unwrap().start.quote;
        q.providers[0].recipient = h(91);
        assert_eq!(q.total().unwrap(), prefix.entries[&id].start.quote.total().unwrap());
        assert!(check_selected_grant(&prefix, &repriced, id).is_err());

        let mut redirected = prefix;
        redirected.sweep(at, &[(id, BTreeSet::from([h(31)]))].into()).unwrap();
        assert!(redirected.releases[&id].fees.refund > selected.releases[&id].fees.refund);
        assert!(check_selected_grant(&selected, &redirected, id).is_err());
    }

    #[test]
    fn a_same_clock_sibling_or_missing_last_point_cannot_claim_an_upload_or_refund() {
        let h = Hash64::from_u64_word;
        let point = |id| Point { block: h(id), daa_score: 7, blue_score: id, subsidy: 0 };
        let observed = |id| Observed { block: h(id), daa: 7, ms: 90 };
        let cut = court::Position { block: h(4), group: 1, order: 8, ms: 90 };
        let mut d = PalwStateDeltaV2 { point: point(4), entries: vec![Entry::LastPoint { old: Some(point(3)), new: Some(point(4)) }] };
        check_step_points(observed(3), &point(3), observed(4), &d, cut).unwrap();
        assert!(check_step_points(observed(5), &point(5), observed(4), &d, cut).is_err());
        assert!(check_step_points(observed(3), &point(3), observed(6), &d, cut).is_err());
        assert!(check_step_points(observed(3), &point(3), observed(4), &d, court::Position { ms: 91, ..cut }).is_err());
        assert!(check_step_points(observed(3), &Point { subsidy: 1, ..point(3) }, observed(4), &d, cut).is_err());
        d.entries.clear();
        assert!(check_step_points(observed(3), &point(3), observed(4), &d, cut).is_err());
    }

    #[test]
    fn publication_cannot_reference_a_future_group_clock_gap_or_relabel_a_parent_receipt() {
        let h = Hash64::from_u64_word;
        let parent = Observed { block: h(4), daa: 10, ms: 100 };
        let cut = court::Position { block: h(5), group: 2, order: 3, ms: 104 };
        let prior = court::Position { block: h(3), group: 0, order: 1, ms: 99 };
        let saved = Observed { block: prior.block, daa: 9, ms: prior.ms };
        check_positions(parent, cut, [saved], [(prior, true), (cut, false)]).unwrap();
        let forged_first = court::Position { block: parent.block, ..cut };
        assert!(check_positions(parent, forged_first, [saved], [(prior, true)]).is_err());
        assert!(check_positions(parent, court::Position { block: prior.block, ..cut }, [saved], []).is_err());
        assert!(check_positions(parent, cut, [saved], [(court::Position { ms: 100, ..prior }, true)]).is_err());
        assert!(check_positions(parent, cut, [], [(court::Position { order: 4, ..cut }, false)]).is_err());
        assert!(check_positions(parent, cut, [], [(court::Position { block: h(6), ms: 101, ..cut }, false)]).is_err());
        let equal = court::Position { ms: 100, ..cut };
        assert!(check_positions(parent, equal, [], [(equal, true)]).is_err());
    }
}
