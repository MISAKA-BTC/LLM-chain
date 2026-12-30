//! RFC-0009 §15.5. The original EXEC slot is an issuance reservation,
//! not a fee deposit. Never match external plan ids by value or infer an
//! issued reward from a successful C1. Existing DAA expiry owns the close.
use super::*;
use crate::{
    palw_bond_budget_v1::{PalwBudgetOriginV1, PalwBudgetVectorV1},
    palw_state_v2::palw_bond_budget_fold_v1::PalwBudgetGrowthV1,
};

// The signed slot already went through the selected registration check.
// Its award deadline can be earlier than its own reservation deadline.
// Never write a second expiry or manufacture a zero receipt for a missing
// live row. No conversion between RateClock and DAA is involved.
fn active(state: &State, claim: Hash64, reservation: Hash64, slot: Moe2ExecSlot, daa: u64, expected: u64) -> io::Result<bool> {
    if slot.reservation_key() != reservation
        || daa < slot.close_daa
        || state.moe3_consumed_slot(reservation).map_err(|_| invalid())?.is_some()
        || state.confirmation_award(claim)?.is_some()
        || state.private_moe2_exec_settlement(&claim).is_some()
    {
        return Err(invalid());
    }
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let window = state.qf1_deferred_award_window(claim);
    if window.is_some() != super::super::deferred_award_contract(route, claim).is_some() {
        return Err(invalid());
    }
    if let Some((owner, end)) = window {
        if owner != reservation || end <= slot.close_daa || end > slot.quote.deadline.checked_add(1).ok_or_else(invalid)? {
            return Err(invalid());
        }
        if daa >= end {
            if state.qf1_expired_award(claim).is_none_or(|(id, at, _)| (id, at) != (reservation, end)) {
                return Err(invalid());
            }
            return Ok(false);
        }
    }
    if state.qf1_expired_award(claim).is_some() {
        return Err(invalid());
    }
    if daa > slot.quote.deadline {
        return Ok(false);
    }
    let held = state.bond_budget().and_then(|book| book.claim_row(&reservation)).ok_or_else(invalid)?;
    if !slot.matches_budget_origin(held.origin).map_err(|_| invalid())?
        || !slot.matches_budget_acceptance(held).map_err(|_| invalid())?
        || held.bond != slot.quote.funding_bond
    {
        return Err(invalid());
    }
    // The old unbound EXEC format only fixes the expiry. It supplies
    // no authority to cancel room for this close and slot.
    if matches!(held.origin, PalwBudgetOriginV1::Moe2Exec { .. }) {
        return Ok(false);
    }
    if held.model.map(|(model, _)| model) != Some(slot.quote.model)
        || !held.live
        || !held.open
        || held.reserved.claims != 1
        || held.consumed != PalwBudgetVectorV1::ZERO
        || held.reserved.reward_sompi != expected
    {
        return Err(invalid());
    }
    Ok(true)
}

// Called on the first recorded failure only. A later L can close new
// supply duties, but cannot repeat an earlier publication disposition.
pub(super) fn release(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    reservation: Hash64,
    slot: Moe2ExecSlot,
    failure: Option<court::FailureRecord>,
    now: Observed,
) -> Result<(), Error> {
    if failure.is_none_or(|f| f.fixed != now) {
        return Ok(());
    }
    let amount = slot.quote.limits.max_reward;
    if !active(&b.state, claim, reservation, slot, now.daa, amount).map_err(mismatch)? || amount == 0 {
        return Ok(());
    }
    let returned = b
        .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| budget.return_unissued_exec_reward(&reservation, writes))?
        .ok_or_else(|| mismatch(invalid()))?
        .map_err(|_| mismatch(invalid()))?;
    if returned != amount {
        return Err(mismatch(invalid()));
    }
    Ok(())
}

// Redo and restore use the same signed slot as the writer. A later
// normal DAA expiry may already have removed the budget row.
pub(super) fn check(state: &State, claim: Hash64, reservation: Hash64, slot: Moe2ExecSlot, daa: u64) -> io::Result<()> {
    active(state, claim, reservation, slot, daa, 0).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::super::super::{
        self as terminal,
        g14_final_tests::{first_slot, fixture},
    };
    use super::*;

    fn failure(terminal: Failure, fixed: Observed) -> court::FailureRecord {
        let locked = terminal == Failure::Inconclusive;
        court::FailureRecord {
            fixed,
            terminal,
            lock: locked.then_some(fixed),
            native_fees_at_cut: 0,
            native_fees_after_cut: 0,
            pending_at_cut: u64::from(!locked),
            inconclusive_at_lock: u64::from(locked),
            adverse_after_cut: false,
        }
    }

    #[test]
    fn failed_court_returns_only_unissued_room_and_replays_before_original_expiry() {
        let (params, extras, ready, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let prior = ready.bond_budget().unwrap();
        let mut kept = *prior.claim_row(&id).unwrap();
        let slot = first_slot(subject.class, kept.bond, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        assert_eq!(slot.reservation_key(), id);
        assert_eq!(kept.reserved.reward_sompi, slot.quote.limits.max_reward);
        let mut bond = *prior.bond_row(&kept.bond).unwrap();
        assert_ne!(bond.open_liability_sompi, 0);
        bond.window.reward_sompi -= kept.reserved.reward_sompi;
        kept.reserved.reward_sompi = 0;
        let cut = Observed { block: Hash64::from_u64_word(412), daa: 12, ms: 12 };
        let later = Observed { block: Hash64::from_u64_word(413), ..cut };
        for kind in [Failure::NotCertified, Failure::CertifiedUnsettled, Failure::Inconclusive] {
            let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
            b.write_kernel_row_encoded_v1(
                TABLE,
                &terminal::public_key(terminal::DEFERRED_AWARD_CONTRACT, claim),
                Some(&(Hash64::from_u64_word(1), 20u64, 1u64)),
            )
            .unwrap();
            terminal::update_deferred_award_window(&mut b, claim, id, 20).unwrap();
            let start = b.entries.len();
            release(&mut b, claim, id, slot, None, cut).unwrap();
            assert_eq!(b.entries.len(), start);
            assert!(check(&b.state, claim, id, slot, cut.daa).is_err());
            let outcome = failure(kind, cut);
            release(&mut b, claim, id, slot, Some(outcome), cut).unwrap();
            check(&b.state, claim, id, slot, cut.daa).unwrap();
            assert_eq!(b.state.qf1_deferred_award_window(claim), Some((id, 21)));
            assert_eq!(b.state.qf1_expired_award(claim), None);
            let budget = b.state.bond_budget().unwrap();
            assert_eq!(budget.claim_row(&id), Some(&kept));
            assert_eq!(budget.bond_row(&kept.bond), Some(&bond));
            assert!(budget.model_row(&subject.class).is_none());
            let mut replay = budget.clone();
            for entry in b.entries[start..].iter().rev() {
                let Entry::BondBudgetRow { table, key, old, new } = entry else { panic!("unexpected disposition") };
                replay.apply_row(*table, key, old, new, true).unwrap();
            }
            assert_eq!(&replay, prior);
            for entry in &b.entries[start..] {
                let Entry::BondBudgetRow { table, key, old, new } = entry else { unreachable!() };
                replay.apply_row(*table, key, old, new, false).unwrap();
            }
            assert_eq!(&replay, budget);

            let end = b.entries.len();
            release(&mut b, claim, id, slot, Some(outcome), later).unwrap();
            terminal::expire_deferred_awards(&mut b, 20).unwrap();
            assert_eq!(b.entries.len(), end);
            terminal::expire_deferred_awards(&mut b, 21).unwrap();
            assert_eq!(b.state.qf1_expired_award(claim), Some((id, 21, 0)));
            check(&b.state, claim, id, slot, 21).unwrap();
            assert!(!b.state.bond_budget().unwrap().claim_row(&id).unwrap().live);
        }
    }

    #[test]
    fn court_cut_honors_adopted_job_clock_and_skips_unbound_exec() {
        let (params, extras, mut ready, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let owner = ready.bond_budget().unwrap().claim_row(&id).unwrap().bond;
        let slot = first_slot(subject.class, owner, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        let cut = Observed { block: Hash64::from_u64_word(412), daa: 12, ms: 12 };
        let outcome = Some(failure(Failure::NotCertified, cut));
        let expires_at = slot.quote.deadline + 1;
        ready.bond_budget.as_mut().unwrap().claims.get_mut(&id).unwrap().origin = PalwBudgetOriginV1::Moe2Exec { expires_at };
        let mut old = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        release(&mut old, claim, id, slot, outcome, cut).unwrap();
        assert_eq!(old.state.bond_budget(), ready.bond_budget());
        drop(old);

        let held = ready.bond_budget.as_mut().unwrap().claims.get_mut(&id).unwrap();
        held.origin = PalwBudgetOriginV1::FastExecBound {
            close: slot.close,
            slot: slot.slot,
            offer: Hash64::from_u64_word(123),
            offer_accepted_daa: 2,
            expires_at,
            source_anchor: slot.quote.quote_anchor,
        };
        assert!(active(&ready, claim, id, slot, cut.daa, slot.quote.limits.max_reward).is_err());
        ready.bond_budget.as_mut().unwrap().claims.get_mut(&id).unwrap().accepted_daa = 2;
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        release(&mut b, claim, id, slot, outcome, cut).unwrap();
        let kept = b.state.bond_budget().unwrap().claim_row(&id).unwrap();
        assert_eq!((kept.accepted_daa, kept.reserved.reward_sompi), (2, 0));
        check(&b.state, claim, id, slot, cut.daa).unwrap();
    }

    #[test]
    fn court_cut_never_converts_another_slot_or_consumed_reward_to_a_refund() {
        let (params, extras, mut ready, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let owner = ready.bond_budget().unwrap().claim_row(&id).unwrap().bond;
        let slot = first_slot(subject.class, owner, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        let cut = Observed { block: Hash64::from_u64_word(412), daa: 12, ms: 12 };
        let outcome = Some(failure(Failure::CertifiedUnsettled, cut));
        let mut wrong = slot;
        wrong.slot += 1;
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        assert!(release(&mut b, claim, id, wrong, outcome, cut).is_err());
        assert_eq!(b.state.bond_budget(), ready.bond_budget());
        drop(b);
        ready.bond_budget.as_mut().unwrap().consume_exec_slot_reward(&id, 800, &mut Vec::new()).unwrap();
        let mut paid = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        assert!(release(&mut paid, claim, id, slot, outcome, cut).is_err());
        assert_eq!(paid.state.bond_budget(), ready.bond_budget());
    }
}
