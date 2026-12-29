//! A failed publication fixes the signed per-source dispositions. No local
//! balance, fee estimate or zero Prior is substituted for original accounting.
use super::*;
use court::settlement::{Receipt, Source, history::Input};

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
    now: Observed,
    account: &court::MaterialAccount,
) -> io::Result<Option<court::FailureRecord>> {
    if docket::published(route, row.claim)? {
        row.checked_publication(now, limits, true)?;
        return Ok(None);
    }
    reconstruct(row, limits, Some(now), account)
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
            result.pending_at_cut += 1;
        }
        if d.inconclusive.is_some() {
            result.inconclusive_at_lock += 1;
        }
    }
    if result.native_fees_at_cut.checked_add(result.native_fees_after_cut) != Some(account.paid()?) {
        return Err(invalid());
    }
    Ok(Some(result))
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
        previous_failure.is_none() && publication_clock <= limits.publication_ms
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
        let Some(sources) = fixed(&row, &contract.failure, &contract.sources)? else { return Ok(None) };
        let item = sources.iter().find(|s| s.id == source).copied().ok_or_else(invalid)?;
        Ok(Some((row, item)))
    }

    /// Cross-check one externally reconstructed accounting batch against
    /// this selected prefix. Even a match does not authenticate its external
    /// lease, payer history, group/order, or grant any spending authority.
    pub fn check_gc2_court_failure_batch_v3(&self, input: &Input<'_>, receipts: &[Receipt]) -> io::Result<()> {
        let row = self.gc2_selected_court_v3(input.publication.claim)?.ok_or_else(invalid)?;
        let contract = self.gc2_court_registration_v3(row.reservation)?.ok_or_else(invalid)?;
        if input.scope != contract.scope
            || *input.plan != contract.failure
            || input.sources != contract.sources.as_slice()
            || input.publication.limits != contract.limits
            || input.publication.original != row.original.block
            || input.publication.economic.is_some()
            || input.publication.g14.is_some_and(|w| row.g14.is_none_or(|(p, _)| w.origin.ms < p.ms))
            || input.publication.certified.map(|(id, p)| (id, p.block, p.ms)) != row.certificate.map(|(p, id)| (id, p.block, p.ms))
        {
            return Err(invalid());
        }
        let (cut, why) = row.missed.ok_or_else(invalid)?;
        // A missed publication fixes the class, not an immediate release
        // of pending supplier lots. If the duty survives to L, use the
        // original first lock position and keep the earlier class.
        let account = self.gc2_court_material_account_v3(row.claim)?.ok_or_else(invalid)?;
        let fixed = account.failure.ok_or_else(invalid)?;
        let bonded = input.sources.iter().any(|s| s.asset == court::settlement::Asset::Bond);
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
        if bonded && account.pending() || (input.point.block, input.point.ms) != (at.block, at.ms) {
            return Err(invalid());
        }
        check_prior_cut(&fixed, at, input.publication.clock, input.publication.failure, contract.limits)?;
        let (after, expected) = input.derive()?.ok_or_else(invalid)?;
        if after.failure != Some(why) || expected.as_slice() != receipts {
            return Err(invalid());
        }
        let native = recovery::read_selected(self.kernel_route.as_ref().ok_or_else(invalid)?, &row, Some(self))?;
        recovery::check_batch(&native, receipts)?;
        // Award and queue progress never become another deduction.
        for debit in &native {
            payment::observe(self, debit)?;
        }
        Ok(())
    }
}
