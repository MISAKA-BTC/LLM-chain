//! A failed publication fixes the signed per-source dispositions. No local
//! balance, fee estimate or zero Prior is substituted for original accounting.
use super::*;
use court::{
    settlement::{Asset, Prior, Receipt, Source, history::Input},
    upload::{Book, Status},
};

/// Use the original schedule even when the current profile has changed.
/// The source index and selected deadline are the two reversible owners;
/// the schedule itself is already stored in the signed registration.
pub(super) fn fixed<'a>(row: &Selected, plan: &'a court::settlement::Plan, sources: &[Source]) -> io::Result<Option<&'a [Source]>> {
    plan.check(sources)?;
    let Some((at, why)) = row.missed else { return Ok(None) };
    let expected = if row.certificate.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified };
    if why != expected || !at.follows(row.original) || row.certificate.is_some_and(|(p, _)| !at.follows(p)) {
        return Err(invalid());
    }
    Ok(Some(&plan.variants[why as usize]))
}

/// A current account alone cannot say which fees and liabilities existed
/// at the first failed publication. Equal clocks on separate blocks do not
/// make the later transactions part of the first block.
pub(super) fn current(
    route: &Route,
    row: &Selected,
    limits: court::Limits,
    now: Option<Observed>,
    account: &mut court::MaterialAccount,
) -> io::Result<()> {
    let (published, filings, locked) = docket::check_observations(route, row, limits, account)?;
    let mut outcome = if published {
        if let Some(now) = now {
            row.checked_publication(now, limits, true)?;
        }
        None
    } else {
        reconstruct(row, limits, now, account)?
    };
    if filings != 0 {
        let failure = outcome.as_mut().ok_or_else(invalid)?;
        failure.pending_at_cut = failure.pending_at_cut.checked_add(filings).ok_or_else(invalid)?;
    }
    // A material-only duty can reach L on an otherwise quiet docket.
    // Project the same first terminal in the writer, replay and account
    // reader. The case count belongs to the original lock, not the tip.
    account.failure = outcome;
    if row.locked.is_some() {
        account.failure = lock_failure(row, account, published, locked)?;
    }
    Ok(())
}

pub(super) fn reconstruct(
    row: &Selected,
    limits: court::Limits,
    now: Option<Observed>,
    account: &court::MaterialAccount,
) -> io::Result<Option<court::FailureRecord>> {
    if let Some(tip) = now {
        row.checked_through(tip, limits)?;
    }
    let Some((cut, terminal)) = row.missed else { return Ok(None) };
    let expected = if row.certificate.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified };
    if terminal != expected
        || cut.ms <= limits.publication_ms
        || !cut.follows(row.original)
        || row.certificate.is_some_and(|(at, _)| !cut.follows(at))
        || row.locked.is_some_and(|lock| lock.ms < limits.lock_ms || !lock.follows(cut))
        || cut.ms >= limits.lock_ms && row.locked != Some(cut)
    {
        return Err(invalid());
    }
    let after = |at: Observed| -> io::Result<bool> {
        if !at.follows(row.original) || now.is_some_and(|tip| !tip.follows(at)) || row.locked.is_some_and(|lock| !lock.follows(at)) {
            return Err(invalid());
        }
        if at.ms <= limits.publication_ms || at.block == cut.block {
            if !cut.follows(at) {
                return Err(invalid());
            }
            Ok(false)
        } else {
            if !at.follows(cut) {
                return Err(invalid());
            }
            Ok(true)
        }
    };
    let mut result = court::FailureRecord {
        fixed: cut,
        terminal,
        lock: row.locked,
        native_fees_at_cut: 0,
        native_fees_after_cut: 0,
        pending_at_cut: 0,
        inconclusive_at_lock: 0,
        adverse_after_cut: row.adverse.map(|(at, _)| after(at)).transpose()?.unwrap_or(false),
    };
    for charge in account.charges.values() {
        let at = Observed { block: charge.block, daa: charge.daa, ms: charge.ms };
        let sum = if after(at)? { &mut result.native_fees_after_cut } else { &mut result.native_fees_at_cut };
        *sum = sum.checked_add(charge.amount).ok_or_else(invalid)?;
    }
    for d in account.duties.values() {
        if d.inconclusive.is_some() && (d.inconclusive != row.locked || d.reply.is_some())
            || d.reply.is_none() && d.inconclusive != row.locked
        {
            return Err(invalid());
        }
        let later = after(d.requested)?;
        let late_reply = d.reply.map(after).transpose()?;
        if later && late_reply == Some(false) {
            return Err(invalid());
        }
        if !later && late_reply != Some(false) {
            result.pending_at_cut = result.pending_at_cut.checked_add(1).ok_or_else(invalid)?;
        }
        if d.inconclusive.is_some() {
            result.inconclusive_at_lock = result.inconclusive_at_lock.checked_add(1).ok_or_else(invalid)?;
        }
    }
    if result.native_fees_at_cut.checked_add(result.native_fees_after_cut) != Some(account.paid()?) {
        return Err(invalid());
    }
    Ok(Some(result))
}

/// Material requests and qualified cases are independent. A missed first
/// publication keeps its original class, even if an unresolved case later
/// reaches L too. A successful publication instead fixes the first cut at L.
pub(super) fn lock_failure(
    row: &Selected,
    account: &court::MaterialAccount,
    published: bool,
    cases: u64,
) -> io::Result<Option<court::FailureRecord>> {
    let lock = row.locked.ok_or_else(invalid)?;
    if !published {
        let mut prior = account.failure.ok_or_else(invalid)?;
        if row.missed != Some((prior.fixed, prior.terminal)) || prior.lock != Some(lock) {
            return Err(invalid());
        }
        prior.inconclusive_at_lock = prior.inconclusive_at_lock.checked_add(cases).ok_or_else(invalid)?;
        // On a single crossing, all on-time answers precede the sweep.
        // No later duty or charge can appear between the two cuts.
        if prior.fixed == lock && (prior.pending_at_cut != prior.inconclusive_at_lock || prior.native_fees_after_cut != 0) {
            return Err(invalid());
        }
        return Ok(Some(prior));
    }
    if row.missed.is_some() || row.certificate.is_none() || account.failure.is_some() {
        return Err(invalid());
    }
    let mut unresolved = cases;
    for duty in account.duties.values() {
        if !lock.follows(duty.requested) || duty.reply.is_some_and(|p| !lock.follows(p) || !p.follows(duty.requested)) {
            return Err(invalid());
        }
        match (duty.reply, duty.inconclusive) {
            (None, Some(at)) if at == lock => unresolved = unresolved.checked_add(1).ok_or_else(invalid)?,
            (Some(_), None) => (),
            _ => return Err(invalid()),
        }
    }
    if unresolved == 0 {
        return Ok(None);
    }
    if account.charges.values().any(|c| !lock.follows(Observed { block: c.block, ms: c.ms, daa: c.daa })) {
        return Err(invalid());
    }
    Ok(Some(court::FailureRecord {
        fixed: lock,
        terminal: Failure::Inconclusive,
        lock: Some(lock),
        native_fees_at_cut: account.paid()?,
        native_fees_after_cut: 0,
        pending_at_cut: unresolved,
        inconclusive_at_lock: unresolved,
        adverse_after_cut: false,
    }))
}

pub(super) fn locked_cases(row: &Selected, book: &Book) -> io::Result<u64> {
    let lock = row.locked.ok_or_else(invalid)?;
    if book.entries.len() != book.releases.len() {
        return Err(invalid());
    }
    let mut count = 0u64;
    for r in book.releases.values().filter(|r| r.status == Status::Inconclusive) {
        if (r.accepted.block, r.accepted.ms) != (lock.block, lock.ms) {
            return Err(invalid());
        }
        count = count.checked_add(1).ok_or_else(invalid)?;
    }
    if book.times.failure != row.missed.map(|(_, f)| f).or((count != 0).then_some(Failure::Inconclusive)) {
        return Err(invalid());
    }
    Ok(count)
}

/// A dedicated debit has its own irreversible source identity. A general
/// failure receipt can acknowledge the deduction only, never settle it again.
/// An unverified storage reserve is neither a payout nor a refund credit.
pub(super) fn dedicated_prior(
    opening: u64,
    burned: u64,
    held: u64,
    credits: impl IntoIterator<Item = u64>,
    paid_at_cut: u64,
    prior: Prior,
) -> io::Result<()> {
    let due = credits.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
    if prior != Prior::dedicated(opening, burned, held, due, paid_at_cut, prior.credited)? {
        return Err(invalid());
    }
    Ok(())
}

// A panel fact cannot substitute for a supplier's signed publication.
// Clock and terminal state differ across the sweep; the original receipt
// coordinates and the registered lease do not.
fn check_publications(p: &court::Publications, suppliers: Hash64, book: Option<&Book>) -> io::Result<()> {
    let evidence = book.map(|b| &b.times);
    if p.lease != suppliers
        || p.g14 != evidence.and_then(|t| t.g14)
        // C1 is bound directly to the selected row in check_failure_at_cut_v3.
        // If supply never started there is no independent docket copy.
        || evidence.is_some_and(|t| p.certified != t.certified)
        || p.economic != evidence.and_then(|t| t.economic)
        || evidence.is_some_and(|t| (t.lease, t.claim, t.original, t.manifest) != (p.lease, p.claim, p.original, p.manifest))
    {
        return Err(invalid());
    }
    Ok(())
}

// Failure is folded after the accepting transaction stream. The optional
// case reference is a filing digest plus its original generation, never a
// free salt for another receipt over the same source.
fn check_terminal_context(book: Option<&Book>, case: Hash64, generation: u64, point: court::Position, at: Observed) -> io::Result<()> {
    if point != (court::Position { block: at.block, ms: at.ms, group: u32::MAX, order: u32::MAX }) {
        return Err(invalid());
    }
    if case == Hash64::default() && generation == 0 {
        return Ok(());
    }
    let book = book.ok_or_else(invalid)?;
    let mut matching = book.entries.iter().filter(|(key, entry)| key.digest == case && entry.start.generation == generation);
    let (id, entry) = matching.next().ok_or_else(invalid)?;
    let release = book.releases.get(id).ok_or_else(invalid)?;
    if case == Hash64::default()
        || generation == 0
        || matching.next().is_some()
        || entry.start.case != *id
        || release.case != *id
        || release.generation != generation
        || release.source != entry.start.source
        || release.accepted.ms > at.ms
    {
        return Err(invalid());
    }
    Ok(())
}

fn check_dedicated(book: &Book, input: &Input<'_>, cash: Option<&BTreeMap<Hash64, Prior>>) -> io::Result<()> {
    let sources: BTreeMap<_, _> = input.sources.iter().map(|s| (s.id, s)).collect();
    if sources.len() != input.sources.len() || cash.is_some_and(|rows| rows.len() != book.entries.len()) {
        return Err(invalid());
    }
    for (&id, entry) in &book.entries {
        let source = entry.start.source;
        let grant = sources.get(&source).ok_or_else(invalid)?;
        entry.start.check_service(grant, entry.ordinary_source, grant.opening)?;
        let prior = *input.prior.get(&source).ok_or_else(invalid)?;
        let paid_at_cut = match cash {
            Some(rows) if rows.get(&source) == Some(&prior) => prior.paid,
            // A new deposit is posted after the coinbase on this edge.
            None if entry.origin.block == input.point.block => 0,
            _ => return Err(invalid()),
        };
        if !book.releases.contains_key(&id) {
            // An economic publication can fail during a valid G14 filing.
            // Only its accepted delivery prefix and occupation have accrued.
            // Keep every residual unit under this filing's original cursor.
            book.check_unreleased(id)?;
            let last = entry.parts.last().ok_or_else(invalid)?.accepted;
            if !input.unresolved
                || entry.start.economic
                || book.times.economic.is_some()
                || !matches!(book.times.failure, Some(Failure::NotCertified | Failure::CertifiedUnsettled))
                || input.point.ms != book.times.clock
                || input.point.ms >= book.times.limits.lock_ms
                || last.ms > input.point.ms
                || last.block == input.point.block
                    && (last.ms != input.point.ms || (last.group, last.order) > (input.point.group, input.point.order))
                || last.ms > book.times.limits.publication_ms && last.block != input.point.block
                || entry.status == Status::Uploading && entry.supply_fault.is_none() && input.point.ms > entry.next_end
            {
                return Err(invalid());
            }
            dedicated_prior(
                grant.opening,
                entry.start.quote.occupation()?,
                entry.remaining,
                entry.start.quote.delivery.iter().take(entry.parts.len()).copied(),
                paid_at_cut,
                prior,
            )?;
            continue;
        }
        let (r, storage) = book.checked_storage(id)?;
        let held = storage
            .values()
            .try_fold(0u64, |n, portion| {
                use court::settlement::StorageAllocation;
                match portion {
                    StorageAllocation::Reserved(amount) => n.checked_add(*amount),
                    StorageAllocation::Zero => Some(n),
                    StorageAllocation::Returned(_) => None,
                }
            })
            .ok_or_else(invalid)?;
        if r.source != source
            || r.accepted.ms > input.point.ms
            // Equal RateClock readings alone cannot establish ancestry.
            // The history reader replays through this exact selected tip.
            || cash.is_none() && r.accepted.ms == input.point.ms && r.accepted.block != input.point.block
            || r.accepted.block == input.point.block
                && (r.accepted.ms != input.point.ms || (r.accepted.group, r.accepted.order) > (input.point.group, input.point.order))
        {
            return Err(invalid());
        }
        dedicated_prior(
            grant.opening,
            r.occupation,
            held,
            r.delivery.iter().map(|v| v.2).chain([r.fees.adjudication, r.fees.refund]),
            paid_at_cut,
            prior,
        )?;
    }
    Ok(())
}

/// The first lock may coincide with the missed-publication update. A
/// distinct later lock must instead start from the recorded failed prefix;
/// replaying a pre-publication snapshot directly at L would erase the cut.
pub(super) fn check_prior_cut(
    fixed: &court::FailureRecord,
    at: Observed,
    publication_clock: u64,
    previous_failure: Option<Failure>,
    limits: court::Limits,
) -> io::Result<()> {
    let valid = if at == fixed.fixed {
        previous_failure.is_none()
            && if fixed.terminal == Failure::Inconclusive {
                fixed.lock == Some(at) && publication_clock < limits.lock_ms
            } else {
                publication_clock <= limits.publication_ms
            }
    } else {
        Some(at) == fixed.lock
            && previous_failure == Some(fixed.terminal)
            && (fixed.fixed.ms..limits.lock_ms).contains(&publication_clock)
    };
    if !valid {
        return Err(invalid());
    }
    Ok(())
}

/// Facts available on the selected child itself, before attaching any
/// third-party Priors. Both forward batch verification and retained undo
/// open this same record. A native lot is never assigned by amount alone.
pub(super) struct FundingCut {
    contract: Contract,
    row: Selected,
    fixed: court::FailureRecord,
    pending: bool,
    native: Vec<court::settlement::Collection>,
}

fn expected_at(mut tip: court::FailureRecord, at: Observed) -> io::Result<court::FailureRecord> {
    if tip.lock == Some(at) {
        return Ok(tip);
    }
    if at != tip.fixed || tip.terminal == Failure::Inconclusive {
        return Err(invalid());
    }
    // The earlier publication state does not know about a subsequent
    // lock, answers, fees, or later first successful refutation.
    tip.lock = None;
    tip.native_fees_after_cut = 0;
    tip.inconclusive_at_lock = 0;
    tip.adverse_after_cut = false;
    Ok(tip)
}

impl FundingCut {
    pub(super) fn reopen(state: &State, claim: Hash64) -> io::Result<Self> {
        let selection = state.court_selection_with_commitment(claim)?.ok_or_else(invalid)?;
        let row = selection.row;
        let at = Observed::new(state.last_point().ok_or_else(invalid)?, state)?;
        let account = state.gc2_court_material_account_v3(claim)?.ok_or_else(invalid)?;
        let fixed = account.failure.ok_or_else(invalid)?;
        if fixed != expected_at(fixed, at)? {
            return Err(invalid());
        }
        let native = recovery::read_selected(state.kernel_route.as_ref().ok_or_else(invalid)?, &row, Some(state))?;
        // Award and queue progress never become another deduction.
        for debit in &native {
            payment::observe(state, claim, debit)?;
        }
        Ok(Self { contract: selection.contract, row, fixed, pending: account.pending(), native })
    }

    pub(super) fn check_retained(&self, scope: court::Scope, tip: court::FailureRecord, at: Observed) -> io::Result<()> {
        if self.contract.scope != scope || self.fixed != expected_at(tip, at)? {
            return Err(invalid());
        }
        Ok(())
    }
}

impl State {
    /// The original source and its publication-failure class. This is a
    /// pending obligation, never a receipt authorizing a debit or a release.
    pub fn gc2_court_pending_v3(&self, source: Hash64) -> io::Result<Option<(Selected, Source)>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(reservation) = read::<Hash64>(route, SOURCE, source)? else { return Ok(None) };
        let (_, contract) = registration(route, reservation)?;
        let Some(claim) = read::<Hash64>(route, ISSUED, reservation)? else { return Ok(None) };
        let row = self.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        if row.reservation != reservation {
            return Err(invalid());
        }
        let account = self.gc2_court_material_account_v3(claim)?.ok_or_else(invalid)?;
        let Some(failure) = account.failure else { return Ok(None) };
        let book = self.gc2_court_service_v3(claim)?;
        let booked = book.as_ref().map(|b| &b.spent);
        let mut pending = contract.failure.pending_sources(&contract.sources, failure.terminal, booked)?;
        if booked.is_some_and(|b| b.contains(&source)) {
            return Ok(None);
        }
        let item = pending.find(|s| s.id == source).copied().ok_or_else(invalid)?;
        Ok(Some((row, item)))
    }

    /// Cross-check one externally reconstructed accounting batch against
    /// this selected prefix. Even a match does not authenticate its external
    /// lease or payer history, or grant any spending authority.
    /// For earlier dedicated credits use check_gc2_court_failure_history_v3.
    pub fn check_gc2_court_failure_batch_v3(&self, input: &Input<'_>, receipts: &[Receipt]) -> io::Result<()> {
        self.check_failure_at_cut_v3(input, receipts, None)
    }

    /// Same check with the selected payment history. The physical debit
    /// cannot be inferred from the current queue (it may be empty, merged,
    /// or already reused). Stop at the failure cut, not at a later drain.
    pub fn check_gc2_court_failure_history_v3<'a>(
        &self,
        input: &Input<'_>,
        receipts: &[Receipt],
        parent: &State,
        selected: impl IntoIterator<Item = &'a PalwStateDeltaV2>,
        params: &crate::palw_state_v2::PalwStateParamsV2,
    ) -> io::Result<()> {
        let tip = self.last_point().ok_or_else(invalid)?;
        if tip.block != input.point.block {
            return Err(invalid());
        }
        // An earlier legal clock is not necessarily the clock of the
        // actual parent. Retain the last edge of the same verified walk.
        let mut edge = None;
        let selected = selected.into_iter().inspect(|delta| edge = Some(*delta));
        let prior = self.gc2_court_service_priors_v3(input.publication.claim, parent, selected, params)?;
        let last = edge.ok_or_else(invalid)?;
        let now = Observed::new(tip, self)?;
        clocks::verify_failure_edge(&last.entries, tip, now, input.publication.clock, input.point.ms)?;
        if &last.point != tip {
            return Err(invalid());
        }
        self.check_failure_at_cut_v3(input, receipts, Some(&prior))
    }

    fn check_failure_at_cut_v3(
        &self,
        input: &Input<'_>,
        receipts: &[Receipt],
        cash: Option<&BTreeMap<Hash64, Prior>>,
    ) -> io::Result<()> {
        let FundingCut { contract, row, fixed, pending, native } = FundingCut::reopen(self, input.publication.claim)?;
        if input.scope != contract.scope
            || *input.plan != contract.failure
            || input.sources != contract.sources.as_slice()
            || input.publication.limits != contract.limits
            || input.publication.original != row.original.block
            || input.publication.g14.is_some_and(|w| row.g14.is_none_or(|(p, _)| w.origin.ms < p.ms))
            || input.publication.certified != row.certificate_position()
        {
            return Err(invalid());
        }
        let service = self.gc2_failure_book_v3(row.claim, input.point, cash)?;
        for source in input.sources.iter().filter(|s| s.asset == Asset::Service) {
            let prior = input.prior.get(&source.id).ok_or_else(invalid)?;
            if prior.other_obligations != 0 && service.as_ref().is_none_or(|b| !b.spent.contains(&source.id)) {
                return Err(invalid());
            }
        }
        check_publications(input.publication, contract.scope.suppliers, service.as_ref())?;
        if let Some(book) = &service {
            check_dedicated(book, input, cash)?;
        }
        // A missed publication fixes the class, not an immediate release
        // of pending supplier lots. If the duty survives to L, use the
        // original first lock position and keep the earlier class.
        let (cut, why) = (fixed.fixed, fixed.terminal);
        if why == Failure::Inconclusive && (!input.unresolved || input.publication.economic.is_none() || fixed.lock != Some(cut)) {
            return Err(invalid());
        }
        let bonded = input.sources.iter().any(|s| s.asset == Asset::Bond);
        // Do not predate a known individual recovery, or use a later
        // reply to make a duty look answered at the original cut.
        let held = fixed.inconclusive_at_lock != 0;
        // A later answer is not an inconclusive finding. Without the
        // corresponding lot disposition, neither the old cut nor L can
        // be inferred as a settlement point from that reply alone.
        if bonded && !held && (fixed.pending_at_cut != 0 || fixed.adverse_after_cut) {
            return Err(invalid());
        }
        let at = if bonded && held {
            if !input.unresolved {
                return Err(invalid());
            }
            row.locked.ok_or_else(invalid)?
        } else {
            cut
        };
        // Only the selected cut itself can establish the split between
        // paid and still queued and the duties outstanding at that point.
        if self.last_point().is_none_or(|tip| (tip.block, tip.daa_score) != (at.block, at.daa))
            || bonded && pending
            || input.unresolved != (held || fixed.pending_at_cut != 0)
        {
            return Err(invalid());
        }
        check_terminal_context(service.as_ref(), input.case, input.generation, input.point, at)?;
        check_prior_cut(&fixed, at, input.publication.clock, input.publication.failure, contract.limits)?;
        if at != cut
            && let Some(book) = &service
            && !book.spent.is_empty()
        {
            // Every earlier deposit requires the selected drain history.
            // An unbooked grant or a bond Prior is not a service debit.
            let paid = cash.ok_or_else(invalid)?;
            Input { prior: paid, ..*input }.deferred_bookings(&book.spent, why)?;
        }
        let (after, expected) = input.derive()?.ok_or_else(invalid)?;
        if after.failure != Some(why) || expected.as_slice() != receipts {
            return Err(invalid());
        }
        recovery::check_batch(&native, receipts)
    }
}

#[cfg(test)]
mod cut_tests {
    use super::*;
    #[test]
    fn reopened_failure_preserves_only_the_fees_and_unresolved_duties_actually_present_on_each_cut() {
        let at = |i| Observed { block: Hash64::from_u64_word(i), ms: 11 * i, daa: i };
        let first = court::FailureRecord {
            fixed: at(4),
            terminal: Failure::NotCertified,
            lock: None,
            native_fees_at_cut: 19,
            native_fees_after_cut: 0,
            pending_at_cut: 3,
            inconclusive_at_lock: 0,
            adverse_after_cut: false,
        };
        let tip = court::FailureRecord {
            lock: Some(at(6)),
            native_fees_after_cut: 15,
            inconclusive_at_lock: 2,
            adverse_after_cut: true,
            ..first
        };
        assert_eq!(expected_at(tip, at(4)).unwrap(), first);
        assert_eq!(expected_at(tip, at(6)).unwrap(), tip);
        assert!(expected_at(tip, at(5)).is_err());
        let jumped = court::FailureRecord { lock: Some(at(4)), inconclusive_at_lock: 3, ..first };
        assert_eq!(expected_at(jumped, at(4)).unwrap(), jumped);
    }

    #[test]
    fn failure_cannot_invent_a_supplier_publication_or_replace_the_original_lease() {
        let (book, _) = court::upload::test_filing_prefix();
        let lease = book.scope.suppliers;
        let mut p = book.times.clone();
        check_publications(&p, lease, Some(&book)).unwrap();
        assert!(check_publications(&p, lease, None).is_err());
        p.g14.as_mut().unwrap().origin.block = Hash64::from_u64_word(961);
        assert!(check_publications(&p, lease, Some(&book)).is_err());
        p.economic = None;
        let mut certified = p.clone();
        certified.g14 = None;
        assert!(certified.certified.is_some());
        check_publications(&certified, lease, None).unwrap();
        assert!(check_publications(&certified, lease, Some(&book)).is_err());
        p.certified = None;
        assert!(check_publications(&p, lease, None).is_err());
        p.g14 = None;
        p.clock = p.limits.exec_ms;
        check_publications(&p, lease, None).unwrap();
        assert!(check_publications(&p, Hash64::from_u64_word(962), None).is_err());
    }

    #[test]
    fn selected_failure_binds_the_terminal_sweep_and_original_filing_generation() {
        let (mut book, last) = court::upload::test_filing_prefix();
        let h = Hash64::from_u64_word;
        let at = Observed { block: h(97), daa: 8, ms: last.accepted.ms + 1 };
        let end = court::Position { block: at.block, ms: at.ms, group: u32::MAX, order: u32::MAX };
        let id = last.case.digest;
        check_terminal_context(None, Hash64::default(), 0, end, at).unwrap();
        assert!(check_terminal_context(None, id, 1, end, at).is_err());
        assert!(check_terminal_context(Some(&book), id, 1, end, at).is_err());
        book.sweep(end, &[(last.case, BTreeSet::new())].into()).unwrap();
        check_terminal_context(Some(&book), id, 1, end, at).unwrap();
        assert!(check_terminal_context(Some(&book), id, 2, end, at).is_err());
        assert!(check_terminal_context(Some(&book), h(98), 1, end, at).is_err());
        for wrong in [
            court::Position { group: 0, ..end },
            court::Position { order: 0, ..end },
            court::Position { block: h(98), ..end },
            court::Position { ms: at.ms + 1, ..end },
        ] {
            assert!(check_terminal_context(Some(&book), id, 1, wrong, at).is_err());
        }
    }

    #[test]
    fn publication_miss_during_g14_upload_carries_only_the_remaining_deposit() {
        let h = Hash64::from_u64_word;
        let point = court::Position { block: h(97), ms: 2001, group: u32::MAX, order: u32::MAX };
        let source = Source {
            id: h(23),
            owner: h(22),
            currency: h(9),
            asset: Asset::Service,
            opening: 30,
            recipient: h(31),
            refund: h(27),
            burn: h(33),
            cap: 30,
        };
        let plan = court::settlement::Plan { variants: std::array::from_fn(|_| vec![source]) };
        for same_block in [false, true] {
            let origin = court::Position {
                block: if same_block { point.block } else { h(94) },
                ms: if same_block { point.ms } else { 2000 },
                group: 0,
                order: 1,
            };
            let (mut book, _) = court::upload::test_filing_at(Some(origin));
            let mut publication = book.times.clone();
            publication.failure = None;
            publication.clock = 2000;
            book.sweep(point, &BTreeMap::new()).unwrap();
            let prior = Prior { credited: 5, burned: 10, other_obligations: 15, ..Default::default() };
            let history = BTreeMap::from([(source.id, prior)]);
            let check = |p: Prior, unresolved, with_history: bool| {
                let previous = BTreeMap::from([(source.id, p)]);
                let input = Input {
                    scope: book.scope,
                    plan: &plan,
                    sources: &plan.variants[0],
                    publication: &publication,
                    case: Hash64::default(),
                    generation: 0,
                    point,
                    prior: &previous,
                    unresolved,
                };
                check_dedicated(&book, &input, with_history.then_some(&history))
            };
            assert_eq!(check(prior, true, false).is_ok(), same_block);
            check(prior, true, true).unwrap();
            assert!(check(prior, false, true).is_err());
            assert!(check(Prior { paid: 5, credited: 0, ..prior }, true, false).is_err());
            assert!(check(Prior { credited: 6, other_obligations: 14, ..prior }, true, false).is_err());
            let split = source.close(prior).unwrap();
            assert_eq!(split, court::settlement::Disposition { carried: 15, ..Default::default() });
        }
    }

    #[test]
    fn failure_requires_exact_prior_drains_and_preserves_unproved_storage_at_source() {
        let (mut book, last) = court::upload::test_filing_prefix();
        let h = Hash64::from_u64_word;
        let point = court::Position { block: h(97), ms: last.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        let publication = book.times.clone();
        book.sweep(point, &[(last.case, BTreeSet::new())].into()).unwrap();
        let source = Source {
            id: h(23),
            owner: h(22),
            currency: h(9),
            asset: Asset::Service,
            opening: 30,
            recipient: h(31),
            refund: h(27),
            burn: h(33),
            cap: 30,
        };
        let plan = court::settlement::Plan { variants: std::array::from_fn(|_| vec![source]) };
        let exact = Prior { paid: 5, credited: 10, burned: 10, other_obligations: 5, ..Default::default() };
        let observed = BTreeMap::from([(source.id, exact)]);
        let check_at = |p: Prior, history: bool, point| {
            let prior = BTreeMap::from([(source.id, p)]);
            let input = Input {
                scope: book.scope,
                plan: &plan,
                sources: &plan.variants[0],
                publication: &publication,
                case: last.case.digest,
                generation: 1,
                point,
                prior: &prior,
                unresolved: true,
            };
            check_dedicated(&book, &input, history.then_some(&observed))
        };
        let later = court::Position { block: h(98), ..point };
        check_at(exact, true, later).unwrap();
        assert!(check_at(exact, false, later).is_err());
        assert!(check_at(exact, true, court::Position { ms: point.ms - 1, ..later }).is_err());
        let check = |p, history| check_at(p, history, point);
        check(exact, true).unwrap();
        assert!(check(exact, false).is_err());
        assert!(check(Prior { paid: 0, credited: 15, ..exact }, false).is_err());
        assert!(check(Prior { paid: 0, credited: 15, ..exact }, true).is_err());
        assert!(check(Prior { credited: 15, other_obligations: 0, ..exact }, true).is_err());
        assert!(check(Prior { credited: 5, other_obligations: 10, ..exact }, true).is_err());
    }
}
