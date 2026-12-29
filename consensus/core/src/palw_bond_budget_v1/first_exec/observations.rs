//! RFC-0012 §3.5. The ordinary allocation can win the first admission.
//! Its surviving rows do not establish priority once the window has slid.
use super::*;

type Debit<'a> = (Hash64, &'a PalwBudgetClaimRowV1);

#[derive(Clone, Copy, Default)]
pub(crate) struct SelectedDebits<'a> {
    // None means no dedicated EXEC, Some(None) means invalid evidence.
    pub(crate) dedicated: Option<Option<Debit<'a>>>,
    // An unresolvable first event still hides later, clearer events.
    ordinary: Option<(u64, Option<Debit<'a>>)>,
}

impl<'a> SelectedDebits<'a> {
    fn observe(&mut self, daa: u64, candidate: Option<Debit<'a>>) {
        match self.ordinary {
            Some((first, _)) if first < daa => (),
            // Hash order cannot establish the order of same-DAA reservations.
            Some((first, _)) if first == daa => self.ordinary = Some((first, None)),
            _ => self.ordinary = Some((daa, candidate)),
        }
    }

    pub(crate) fn ordinary(
        &self,
        book: &Book,
        mirror: &PalwBondBudgetMirrorV1,
        opening: u64,
        tip: u64,
    ) -> Result<Option<Debit<'a>>, &'static str> {
        let Some((daa, candidate)) = self.ordinary else { return Ok(None) };
        if self.dedicated.is_some() {
            return Err("dedicatedEvidencePresent");
        }
        let width = mirror.policy.window_daa;
        if book.header.created_daa > opening
            || !mirror.active_at(opening)
            || mirror.allocation_at(opening).is_none()
            || !current_pool(book, mirror, tip)
            || opening > tip
            || opening.checked_add(width).is_none_or(|end| tip >= end)
        {
            return Err("ordinaryHistoryIncomplete");
        }
        let (key, claim) = candidate.ok_or("ordinaryFirstUseUnresolved")?;
        let (_, epoch) = claim.model.ok_or("ordinaryReservationUnavailable")?;
        if book.claims.get(&key) != Some(claim)
            || daa < opening
            || daa > tip
            || !claim.in_window
            || claim.accepted_daa != daa
            || mirror.allocation_epoch_at(daa) != Some(epoch)
            || daa.checked_add(width) != Some(claim.reuse_not_before)
            || !book.releases.contains(&(claim.reuse_not_before, key))
            || claim.origin.moe2_exec_expiry().is_none_or(|end| end <= daa)
            || claim.reserved.claims != 1
        {
            return Err("ordinaryReservationUnavailable");
        }
        Ok(Some((key, claim)))
    }

    pub(crate) fn has_ordinary(&self) -> bool {
        self.ordinary.is_some()
    }
}

/// A single pass over selected claims. Do not drop closed, withdrawn or
/// rekeyed offers, and never order reservations by their storage keys.
pub(crate) fn selected_debits<'a>(
    b: &'a Book,
    selected: Option<&Hash64>,
    include_ordinary: bool,
) -> BTreeMap<Hash64, SelectedDebits<'a>> {
    let mut debits = BTreeMap::<Hash64, SelectedDebits<'a>>::new();
    for (&key, claim) in &b.claims {
        let Some((model, epoch)) = claim.model else { continue };
        if selected.is_some_and(|id| *id != model) {
            continue;
        }
        let exec = claim.origin.moe2_exec_expiry().is_some();
        if epoch == first_lead::DEDICATED_DEBIT {
            if !exec {
                continue;
            }
            let slot = &mut debits.entry(model).or_default().dedicated;
            let valid = slot.is_none()
                && entry(b, model).is_some_and(|r| r.capital == USED)
                && claim.reserved.claims == 1
                && claim.reserved.block_units == 0
                && claim.reserved.final_weight == 0;
            *slot = Some(valid.then_some((key, claim)));
        } else if include_ordinary
            && (exec || matches!(claim.origin, PalwBudgetOriginV1::Attempt | PalwBudgetOriginV1::Rider))
            && entry(b, model).is_some_and(|r| r.capital == USED)
        {
            debits.entry(model).or_default().observe(claim.accepted_daa, exec.then_some((key, claim)));
        }
    }
    debits
}
