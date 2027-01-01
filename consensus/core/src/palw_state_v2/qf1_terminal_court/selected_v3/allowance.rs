//! RFC-0009 §15.5. The original EXEC slot is an issuance reservation,
//! not a fee deposit. Never match external plan ids by value or infer an
//! issued reward from a successful C1. Existing DAA expiry owns the close.
use super::*;
use crate::{
    palw_bond_budget_v1::{
        PALW_BUDGET_TABLE_BONDS_V1, PALW_BUDGET_TABLE_CLAIMS_V1, PALW_BUDGET_TABLE_MODELS_V1, PalwBudgetBondRowV1,
        PalwBudgetClaimRowV1, PalwBudgetOriginV1, PalwBudgetVectorV1, PalwModelBudgetRowV1,
    },
    palw_state_v2::palw_bond_budget_fold_v1::PalwBudgetGrowthV1,
};

// The signed slot already went through the selected registration check.
// Its award deadline can be earlier than its own reservation deadline.
// Never write a second expiry or manufacture a zero receipt for a missing
// live row. No conversion between RateClock and DAA is involved.
fn active(
    state: &State,
    claim: Hash64,
    reservation: Hash64,
    slot: Moe2ExecSlot,
    fixed: u64,
    daa: u64,
    expected: u64,
) -> io::Result<bool> {
    if slot.reservation_key() != reservation
        || fixed < slot.close_daa
        || daa < fixed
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
    let expired = if let Some((owner, end)) = window {
        if owner != reservation || end <= slot.close_daa || end > slot.quote.deadline.checked_add(1).ok_or_else(invalid)? {
            return Err(invalid());
        }
        let due = super::super::pending_deferred_award_due(route, end, claim)?;
        if daa >= end {
            // The ordinary expiry sweep precedes Court observation, including
            // on a jump over both cuts. Only an earlier failure paid back
            // the room already. The retained receipt survives budget GC.
            let amount = if fixed < end { 0 } else { slot.quote.limits.max_reward };
            if due.is_some() || state.qf1_expired_award(claim) != Some((reservation, end, amount)) {
                return Err(invalid());
            }
        } else if due.is_none_or(|(_, id)| id != reservation) {
            return Err(invalid());
        }
        daa >= end
    } else {
        daa > slot.quote.deadline
    };
    if (!expired || window.is_none()) && state.qf1_expired_award(claim).is_some() {
        return Err(invalid());
    }
    let Some(held) = state.bond_budget().and_then(|book| book.claim_row(&reservation)) else {
        return if expired { Ok(false) } else { Err(invalid()) };
    };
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
    if let PalwBudgetOriginV1::FastExecBound { offer, offer_accepted_daa, source_anchor, close, slot: index, .. } = held.origin {
        // Reopen the Job that funded this EXEC, not a second reservation
        // reconstructed from the later quote or its reward amount.
        let job = state.fast_cycle_offer(offer)?.ok_or_else(invalid)?;
        if job.accepted.daa_score != offer_accepted_daa
            || job.offer.source_anchor != source_anchor
            || job.offer.job.quote != slot.quote
            || job.phase != (crate::palw_state_v2::fast_jobs::JobPhaseV1::ExecBound { close, slot: index, reservation })
            || state.bond_budget().and_then(|book| book.claim_row(&job.reward_reservation)).is_some()
        {
            return Err(invalid());
        }
    }
    if held.model.map(|(model, _)| model) != Some(slot.quote.model)
        || held.reserved.claims != 1
        || held.consumed != PalwBudgetVectorV1::ZERO
    {
        return Err(invalid());
    }
    if expected == 0 || expired {
        // The original DAA expiry can leave the closed main claim in
        // its long window. A surviving short view still owes the same
        // accounting until its own release, even after the Court cut.
        state.bond_budget().ok_or_else(invalid)?.unissued_exec_views(reservation, held).map_err(|_| invalid())?;
    }
    if expired {
        // A plain EXEC deadline closes the claim without shrinking the
        // remaining window. A prior Court return or deferred expiry did shrink it.
        if held.live || held.open || (window.is_some() || fixed <= slot.quote.deadline) && held.reserved.reward_sompi != 0 {
            return Err(invalid());
        }
        return Ok(false);
    }
    if !held.live || !held.open || held.reserved.reward_sompi != expected {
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
    if !active(&b.state, claim, reservation, slot, now.daa, now.daa, amount).map_err(mismatch)? || amount == 0 {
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
pub(super) fn check(state: &State, claim: Hash64, reservation: Hash64, slot: Moe2ExecSlot, fixed: u64, daa: u64) -> io::Result<bool> {
    active(state, claim, reservation, slot, fixed, daa, 0)
}

// The first failure writes CLAIM and then the single budget operation.
// Other claims and later expiry cannot stand in for this reversible edge.
pub(super) fn check_return(state: &State, reservation: Hash64, amount: u64, tail: &[Entry]) -> io::Result<()> {
    let book = state.bond_budget().ok_or_else(invalid)?;
    let after = book.claim_row(&reservation).ok_or_else(invalid)?;
    if amount == 0 || after.reserved.reward_sompi != 0 {
        return Err(invalid());
    }
    let views = book.unissued_exec_views(reservation, after).map_err(|_| invalid())?;
    // Use adjacent operation rows, not the block's aggregate balance:
    // another failure can use the same bond or model later in the block.
    let mut tail = tail.iter();
    if let Some((model, _)) = book.unissued_exec_model(after) {
        let Some(Entry::BondBudgetRow { table: PALW_BUDGET_TABLE_MODELS_V1, key, old: Some(old), new: Some(new) }) = tail.next()
        else {
            return Err(invalid());
        };
        let mut expected: PalwModelBudgetRowV1 = borsh::from_slice(old)?;
        expected.reserved_sompi = expected.reserved_sompi.checked_sub(amount).ok_or_else(invalid)?;
        if key.as_slice() != model.as_byte_slice().as_slice()
            || after.model != Some((model, expected.epoch))
            || borsh::from_slice::<PalwModelBudgetRowV1>(new)? != expected
        {
            return Err(invalid());
        }
    }
    // The writer always emits the main pair, then each surviving
    // short window in order. Their aggregate rows may be shared with
    // other Jobs, but this return can change only one reward dimension.
    for (id, row) in std::iter::once((reservation, *after)).chain(views.into_iter().flatten()) {
        if row.in_window {
            let Some(Entry::BondBudgetRow { table: PALW_BUDGET_TABLE_BONDS_V1, key, old: Some(old), new: Some(new) }) = tail.next()
            else {
                return Err(invalid());
            };
            let mut expected: PalwBudgetBondRowV1 = borsh::from_slice(old)?;
            expected.window.reward_sompi = expected.window.reward_sompi.checked_sub(amount).ok_or_else(invalid)?;
            if borsh::from_slice::<crate::palw_state_v2::PalwBondKeyV2>(key)? != row.bond
                || borsh::from_slice::<PalwBudgetBondRowV1>(new)? != expected
                || expected.window.checked_sub(row.reserved).is_none()
            {
                return Err(invalid());
            }
        }
        let Some(Entry::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old: Some(old), new: Some(new) }) = tail.next()
        else {
            return Err(invalid());
        };
        let mut before = row;
        before.reserved.reward_sompi = amount;
        if key.as_slice() != id.as_byte_slice().as_slice()
            || borsh::from_slice::<PalwBudgetClaimRowV1>(old)? != before
            || borsh::from_slice::<PalwBudgetClaimRowV1>(new)? != row
        {
            return Err(invalid());
        }
    }
    for entry in tail {
        let Entry::BondBudgetRow { table, key, .. } = entry else { break };
        if *table == PALW_BUDGET_TABLE_CLAIMS_V1
            && (key.as_slice() == reservation.as_byte_slice().as_slice()
                || views.iter().flatten().any(|(id, _)| key.as_slice() == id.as_byte_slice().as_slice()))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::palw_state_v2::qf1_terminal_court::{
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
            assert!(check(&b.state, claim, id, slot, cut.daa, cut.daa).is_err());
            let outcome = failure(kind, cut);
            release(&mut b, claim, id, slot, Some(outcome), cut).unwrap();
            check(&b.state, claim, id, slot, cut.daa, cut.daa).unwrap();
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
            check(&b.state, claim, id, slot, cut.daa, 21).unwrap();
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
        assert!(active(&ready, claim, id, slot, cut.daa, cut.daa, slot.quote.limits.max_reward).is_err());
        ready.bond_budget.as_mut().unwrap().claims.get_mut(&id).unwrap().accepted_daa = 2;
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        // Matching the original clock alone cannot recover an absent Job.
        assert!(release(&mut b, claim, id, slot, outcome, cut).is_err());
        assert_eq!(b.state.bond_budget(), ready.bond_budget());
    }

    #[test]
    fn adopted_exec_reopens_the_original_job_and_cannot_keep_two_holds() {
        // Use the two real FastJobOffer -> FastExecBound moves from the
        // expiry fixture. No Court eligibility is inferred for that profile.
        let (mut state, claim, offer, _) = terminal::wallet_award_source(Hash64::from_u64_word(200));
        let job = state.fast_cycle_offer(offer).unwrap().unwrap();
        let source = state.gc2_original_source(claim).unwrap().unwrap();
        let id = source.reservation;
        let slot = Moe2ExecSlot {
            registration: source.work.registration_id.as_bytes(),
            close: source.work.execution_anchor,
            slot: source.work.exec_slot,
            close_daa: source.open_daa + 1,
            quote: job.offer.job.quote,
        };
        assert_eq!(slot.reservation_key(), id);
        assert!(job.accepted.daa_score < slot.close_daa);
        let cut = state.last_point().unwrap().daa_score;
        let old = job.reward_reservation;
        let amount = job.reserved_reward_sompi;
        assert!(active(&state, claim, id, slot, cut, cut, amount).unwrap());
        let original = *state.bond_budget().unwrap().claim_row(&id).unwrap();
        state.bond_budget.as_mut().unwrap().claims.insert(old, original);
        assert!(active(&state, claim, id, slot, cut, cut, amount).is_err());
        let budget = state.bond_budget.as_mut().unwrap();
        budget.claims.remove(&old);
        let mut expected = *budget.bond_row(&original.bond).unwrap();
        expected.window.reward_sompi -= amount;
        assert!(expected.window.reward_sompi > 0);
        let mut model = *budget.model_row(&slot.quote.model).unwrap();
        model.reserved_sompi -= amount;
        let mut writes = Vec::new();
        assert_eq!(budget.return_unissued_exec_reward(&id, &mut writes), Ok(amount));
        assert_eq!(budget.bond_row(&original.bond), Some(&expected));
        assert_eq!(budget.model_row(&slot.quote.model), Some(&model));
        assert_eq!(budget.claim_row(&id).unwrap().accepted_daa, job.accepted.daa_score);
        assert!(check(&state, claim, id, slot, cut, cut).unwrap());
        let rows: Vec<_> = writes.into_iter().map(Entry::from).collect();
        check_return(&state, id, amount, &rows).unwrap();
        assert!(check_return(&state, id, amount, &rows[1..]).is_err());
    }

    #[test]
    fn court_return_requires_both_live_short_windows_and_keeps_their_original_expiries() {
        use crate::palw_bond_budget_v1::{PalwHoldViewV1, palw_bond_hold_shadow_claim_v1};
        let (_, _, mut ready, subject) = fixture(u64::MAX);
        let id = subject.source.reservation;
        let book = ready.bond_budget.as_mut().unwrap();
        let original = book.clone();
        let amount = original.claims[&id].reserved.reward_sompi;
        let mut journal = Vec::new();
        assert_eq!(book.return_unissued_exec_reward(&id, &mut journal), Ok(amount));
        let rows: Vec<_> = journal.iter().cloned().map(Entry::from).collect();
        check_return(&ready, id, amount, &rows).unwrap();

        for view in [PalwHoldViewV1::Day, PalwHoldViewV1::Burst] {
            let k = palw_bond_hold_shadow_claim_v1(view, &id);
            let mut expected = original.claims[&k];
            assert_eq!(expected.reserved.reward_sompi, amount);
            expected.reserved.reward_sompi = 0;
            assert_eq!(ready.bond_budget().unwrap().claims[&k], expected);
            let index = rows
                .iter()
                .position(|e| {
                    matches!(e,
                        Entry::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, .. }
                            if key.as_slice() == k.as_byte_slice().as_slice()
                    )
                })
                .unwrap();
            let mut missing = rows.clone();
            missing.drain(index - 1..=index);
            assert!(check_return(&ready, id, amount, &missing).is_err());
            let mut swapped = rows.clone();
            swapped.swap(index - 1, index);
            assert!(check_return(&ready, id, amount, &swapped).is_err());
            let mut altered = rows.clone();
            let Entry::BondBudgetRow { old: Some(bytes), .. } = &mut altered[index] else { panic!() };
            let mut old = original.claims[&k];
            old.reuse_not_before += 1;
            *bytes = borsh::to_vec(&old).unwrap();
            assert!(check_return(&ready, id, amount, &altered).is_err());

            // A partial short-window debit must not be clamped down after
            // the main debit or an earlier shadow has already been written.
            for damage in 0..3 {
                let mut corrupt = original.clone();
                match damage {
                    0 => corrupt.bonds.get_mut(&expected.bond).unwrap().window.reward_sompi = amount - 1,
                    1 => corrupt.claims.get_mut(&k).unwrap().reserved.reward_sompi = amount - 1,
                    _ => assert!(corrupt.releases.remove(&(expected.reuse_not_before, k))),
                }
                let before = corrupt.clone();
                let mut writes = Vec::new();
                assert!(corrupt.return_unissued_exec_reward(&id, &mut writes).is_err());
                assert_eq!(before, corrupt);
                assert!(corrupt.expire_unawarded_exec_reward(&id, &mut writes).is_err());
                assert_eq!(before, corrupt);
                assert!(writes.is_empty());
            }
        }
        let book = ready.bond_budget.as_mut().unwrap();
        for e in journal.iter().rev() {
            let crate::palw_bond_budget_v1::PalwBudgetWriteV1::Row { table, key, old, new } = e else { panic!() };
            book.apply_row(*table, key, old, new, true).unwrap();
        }
        assert_eq!(*book, original);
        let mut replay = Vec::new();
        assert_eq!(book.return_unissued_exec_reward(&id, &mut replay), Ok(amount));
        assert_eq!(replay, journal);
    }

    #[test]
    fn later_exec_expiry_cannot_restore_a_failed_reward_in_a_surviving_short_window() {
        use crate::palw_bond_budget_v1::{PalwHoldViewV1, palw_bond_hold_shadow_claim_v1};
        let (_, _, mut state, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let book = state.bond_budget.as_mut().unwrap();
        let slot =
            first_slot(subject.class, book.claims[&id].bond, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        let end = slot.quote.deadline + 1;
        let day = palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Day, &id);
        let due = book.claims[&day].reuse_not_before;
        assert!(due > end);
        assert_eq!(book.return_unissued_exec_reward(&id, &mut vec![]), Ok(slot.quote.limits.max_reward));
        book.release_due(end, &mut vec![]);
        assert!(!check(&state, claim, id, slot, 12, end).unwrap());
        let book = state.bond_budget.as_mut().unwrap();
        let bond = book.claims[&day].bond;
        book.claims.get_mut(&day).unwrap().reserved.reward_sompi = 1;
        book.bonds.get_mut(&bond).unwrap().window.reward_sompi += 1;
        assert!(check(&state, claim, id, slot, 12, end).is_err());
        let book = state.bond_budget.as_mut().unwrap();
        book.claims.get_mut(&day).unwrap().reserved.reward_sompi = 0;
        book.bonds.get_mut(&bond).unwrap().window.reward_sompi -= 1;
        book.release_due(due, &mut vec![]);
        assert!(!book.claims.contains_key(&day));
        assert!(!check(&state, claim, id, slot, 12, due).unwrap());
    }

    #[test]
    fn court_replay_needs_the_exact_unissued_debit_and_original_liability() {
        let (params, extras, ready, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let owner = ready.bond_budget().unwrap().claim_row(&id).unwrap().bond;
        let slot = first_slot(subject.class, owner, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        let amount = slot.quote.limits.max_reward;
        let cut = Observed { block: Hash64::from_u64_word(412), daa: 12, ms: 12 };
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        let start = b.entries.len();
        release(&mut b, claim, id, slot, Some(failure(Failure::NotCertified, cut)), cut).unwrap();
        let tail = &b.entries[start..];
        check_return(&b.state, id, amount, tail).unwrap();
        assert!(check_return(&b.state, id, amount, &[]).is_err());
        assert!(check_return(&b.state, id, amount, &tail[1..]).is_err());
        assert!(check_return(&b.state, id, amount - 1, tail).is_err());
        assert!(check_return(&b.state, id, amount, &[tail, tail].concat()).is_err());
        let mut damaged = tail.to_vec();
        let old = damaged
            .iter_mut()
            .find_map(|entry| match entry {
                Entry::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old: Some(old), .. }
                    if key.as_slice() == id.as_byte_slice().as_slice() =>
                {
                    Some(old)
                }
                _ => None,
            })
            .unwrap();
        let mut row = borsh::from_slice::<PalwBudgetClaimRowV1>(old).unwrap();
        row.liability_sompi += 1;
        *old = borsh::to_vec(&row).unwrap();
        assert!(check_return(&b.state, id, amount, &damaged).is_err());
    }

    #[test]
    fn deferred_expiry_and_failure_share_one_return_even_on_a_jump_or_after_gc() {
        let (params, extras, ready, subject) = fixture(u64::MAX);
        let (claim, id) = (subject.source.claim, subject.source.reservation);
        let owner = ready.bond_budget().unwrap().claim_row(&id).unwrap().bond;
        let slot = first_slot(subject.class, owner, &crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1());
        let mut b = TransitionBuilder::new(&ready, &params, false, false, false, false, &extras);
        b.write_kernel_row_encoded_v1(
            TABLE,
            &terminal::public_key(terminal::DEFERRED_AWARD_CONTRACT, claim),
            Some(&(Hash64::from_u64_word(1), 20u64, 1u64)),
        )
        .unwrap();
        terminal::update_deferred_award_window(&mut b, claim, id, 20).unwrap();
        terminal::expire_deferred_awards(&mut b, 23).unwrap();
        let checkpoint = b.entries.len();
        for fixed in [21, 23] {
            let at = Observed { block: Hash64::from_u64_word(411 + fixed), daa: fixed, ms: 90 };
            release(&mut b, claim, id, slot, Some(failure(Failure::Inconclusive, at)), at).unwrap();
            assert!(!check(&b.state, claim, id, slot, fixed, 23).unwrap());
        }
        assert_eq!(b.entries.len(), checkpoint);
        assert_eq!(b.state.qf1_expired_award(claim), Some((id, 21, slot.quote.limits.max_reward)));
        // The exact same nonzero expiry receipt is impossible following
        // an earlier failed cut, including after the budget window ages out.
        assert!(check(&b.state, claim, id, slot, 20, 23).is_err());
        let budget = b.state.bond_budget.as_mut().unwrap();
        let end = budget.claim_row(&id).unwrap().reuse_not_before.max(23);
        budget.release_due(end, &mut vec![]);
        assert!(budget.claim_row(&id).is_none());
        assert!(!check(&b.state, claim, id, slot, 21, end).unwrap());
        assert!(check(&b.state, claim, id, slot, 20, end).is_err());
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
