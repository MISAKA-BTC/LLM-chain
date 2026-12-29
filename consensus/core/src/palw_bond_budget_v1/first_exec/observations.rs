//! RFC-0012 §3.5. The ordinary allocation can win the first admission.
//! Its surviving rows do not establish priority once the window has slid.
use super::*;

/// Bind a read-only allocation to its actual selected roll. A skipped
/// boundary is normal and a prospective DAA can already be in the next
/// epoch. Never reconstruct weights from the latest policy or capital.
pub(crate) fn observed_roll_matches(book: &Book, mirror: &PalwBondBudgetMirrorV1, selected: u64) -> bool {
    let Some(roll) = book.header.allocation else { return true };
    book.header.policy_digest == mirror.policy.digest()
        && book.header.created_daa <= roll.start_daa
        && roll.start_daa <= selected
        && mirror.active_at(roll.start_daa)
        && mirror.allocation_at(roll.start_daa).is_some_and(|policy| policy.epoch_daa != 0)
        && mirror.allocation_epoch_at(roll.start_daa) == Some(roll.index)
}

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
            || !observed_roll_matches(book, mirror, tip)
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
            || book.header.allocation.is_some_and(|roll| roll.index == epoch && daa < roll.start_daa)
            || daa.checked_add(width) != Some(claim.reuse_not_before)
            || !book.releases.contains(&(claim.reuse_not_before, key))
            || claim.origin.moe2_exec_expiry().is_none_or(|end| end <= daa)
            || claim.reserved.claims != 1
        {
            return Err("ordinaryReservationUnavailable");
        }
        Ok(Some((key, claim)))
    }

    /// Only a single-model query should resolve a tie. Do not open every
    /// transaction body in a market listing. An Attempt or Rider at the
    /// earliest DAA still prevents identifying the first ordinary Job.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ordinary_ties(
        &self,
        book: &'a Book,
        mirror: &PalwBondBudgetMirrorV1,
        model: Hash64,
        opening: u64,
        tip: u64,
        limit: usize,
        mut point: impl FnMut(Debit<'a>) -> Option<(Hash64, u64)>,
    ) -> Result<(Debit<'a>, Hash64, u64), &'static str> {
        const UNKNOWN: &str = "ordinaryFirstUseUnresolved";
        let Some((daa, None)) = self.ordinary else { return Err(UNKNOWN) };
        let mut ordered = BTreeMap::new();
        let mut seen = BTreeMap::new();
        let mut slots = std::collections::BTreeSet::new();
        let mut count = 0usize;
        for (&key, claim) in &book.claims {
            let Some((id, epoch)) = claim.model else { continue };
            if id != model || epoch == first_lead::DEDICATED_DEBIT || claim.accepted_daa > daa {
                continue;
            }
            if matches!(claim.origin, PalwBudgetOriginV1::Attempt | PalwBudgetOriginV1::Rider) {
                return Err(UNKNOWN);
            }
            if claim.origin.moe2_exec_expiry().is_none() {
                continue;
            }
            if claim.accepted_daa != daa || count >= limit {
                return Err(UNKNOWN);
            }
            count += 1;
            let single = Self { ordinary: Some((daa, Some((key, claim)))), ..*self };
            let item = single.ordinary(book, mirror, opening, tip)?.ok_or(UNKNOWN)?;
            let (block, blue) = point(item).ok_or(UNKNOWN)?;
            if seen.insert(block, blue).is_some_and(|prior| prior != blue) {
                return Err(UNKNOWN);
            }
            // read_reserved_slot authenticates the strict slot order of
            // this single EXEC carrier. An offer's later EXEC slot is not
            // its order of admission, so mixed or FastJob ties stay unknown.
            let rank = match claim.origin {
                PalwBudgetOriginV1::Moe2ExecBound { close, slot, .. } if close == block => Some(slot),
                PalwBudgetOriginV1::Moe2ExecBound { .. } => return Err(UNKNOWN),
                _ => None,
            };
            if !slots.insert((block, rank)) {
                return Err(UNKNOWN);
            }
            let first = ordered.entry(blue).or_insert((item, block, rank));
            if first.1 != block || first.2.is_some() != rank.is_some() {
                return Err(UNKNOWN);
            }
            if rank < first.2 {
                *first = (item, block, rank);
            }
        }
        if count < 2 {
            return Err(UNKNOWN);
        }
        let (blue, (item, block, _)) = ordered.pop_first().ok_or(UNKNOWN)?;
        Ok((item, block, blue))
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
