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
        let bonded = input.sources.iter().any(|s| s.asset == court::settlement::Asset::Bond);
        let held = account.duties.values().any(|d| d.inconclusive.is_some());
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
