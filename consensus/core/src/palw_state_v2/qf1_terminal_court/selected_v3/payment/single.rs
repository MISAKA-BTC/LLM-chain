//! Existing one-shot reporter rights can vest after the budget fence.
//! Their key remains the offence payout key, never a tranche cursor.
use super::*;
use crate::{palw_state_v2::palw_bond_budget_fold_v1::native_income_id_v1, palw_vesting_v1::palw_reporter_payout_key_v1};

pub(super) fn observe(state: &State, item: &Collection) -> io::Result<AwardPayments> {
    let queue = palw_reporter_payout_key_v1(&item.offence);
    let vested = state.reporter_reward(&item.offence);
    let queued = state.pending_payout(&queue);
    let cash = vested.or(queued);
    let amount = item.awarded;
    let payload = item.beneficiary.ok_or_else(invalid)?;
    if vested.is_some() && queued.is_some() || cash.is_some_and(|p| p.amount != amount || p.payload != payload) {
        return Err(invalid());
    }
    let mut out = AwardPayments::default();
    if let Some((binding, _)) = state.qf1_reporter_income(item.offence) {
        let now = state.last_point().ok_or_else(invalid)?.daa_score;
        let clock = binding.accepted_daa..=now;
        if binding.payload != payload || binding.maximum != amount || clock.is_empty() || binding.historical_boundary.is_some() {
            return Err(invalid());
        }
        if let Some(bond) = binding.recipient {
            // A pre-fence pending winner retained its bond. Its later
            // award moves through pay_native_recipient_v1 in one piece.
            if binding.awarded_daa.is_none_or(|at| !clock.contains(&at)) || binding.queue.is_some() || binding.paid_daa.is_some() {
                return Err(invalid());
            }
            let book = state.bond_budget().ok_or_else(invalid)?;
            let held = book.claims.get(&native_income_id_v1(item.offence, &bond, 3));
            if held.is_some() != vested.is_some()
                || held.is_some_and(|row| {
                    row.origin != Origin::NativeIncome
                        || row.bond != bond
                        || row.accepted_daa != binding.accepted_daa
                        || row.reserved.reward_sompi != amount
                        || row.consumed.reward_sompi != 0
                        || !row.live
                        || row.open
                        || !row.in_window
                })
            {
                return Err(invalid());
            }
            if let Some(row) = book.claims.get(&native_queued_income_id_v1(queue, &bond)) {
                if vested.is_some()
                    || row.origin != Origin::NativeIncomeQueued
                    || row.bond != bond
                    || row.accepted_daa != binding.accepted_daa
                    || row.reserved.reward_sompi != amount
                    || row.consumed != row.reserved
                    || row.open
                    || !row.in_window
                {
                    return Err(invalid());
                }
                record(&mut out, amount, Some(row.live), queued.is_some(), None)?;
                return Ok(out);
            }
            if queued.is_some() {
                return Err(invalid());
            }
        } else {
            // At migration the original bond may be unknown. Only this
            // exact queue can attest to the actual payment timestamp.
            if binding.queue != Some(queue)
                || binding.awarded_daa.is_some()
                || binding.paid_daa.is_some_and(|at| !clock.contains(&at))
                || binding.paid_daa.is_none() != cash.is_some()
            {
                return Err(invalid());
            }
            if binding.paid_daa.is_some() {
                out.paid = amount;
                return Ok(out);
            }
        }
    }
    if vested.is_some() {
        out.unqueued = amount;
    } else if queued.is_some() {
        out.queued = amount;
    } else {
        out.unconfirmed = amount;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwReporterIncomeBindingV1},
        palw_state_v2::{PalwBondKeyV2, PalwPayoutV2, palw_bond_budget_fold_v1::legacy_queue_liability_id_v1},
        tx::TransactionOutpoint,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn setup() -> (State, Collection, Hash64, PalwPayoutV2) {
        let mut state = State::genesis();
        state.last_point = Some(Point { block: h(20), daa_score: 20, blue_score: 7, subsidy: 0 });
        let item = Collection {
            offence: h(8),
            owner: h(3),
            funding: PalwBondKeyV2(TransactionOutpoint::new(h(1), 0)),
            lot: 1,
            sequence: 0,
            cap: 120,
            debit: 100,
            initial_burn: 60,
            reserved: 0,
            awarded: 40,
            beneficiary: Some(h(21)),
            terminal_burn: 0,
        };
        let cash = PalwPayoutV2 { payload: h(21), amount: 40 };
        (state, item, palw_reporter_payout_key_v1(&item.offence), cash)
    }

    #[test]
    fn old_award_requires_fresh_cash_and_only_its_quarantined_queue_can_confirm_a_drain() {
        let (mut state, item, q, cash) = setup();
        let claim = h(99);
        assert!(check_issue(&state, claim, &item).is_err());
        state.reporter_rewards.insert(item.offence, cash);
        check_issue(&state, claim, &item).unwrap();
        assert_eq!(observe(&state, &item).unwrap().unqueued, 40);
        state.pending_payouts.insert(q, cash);
        assert!(observe(&state, &item).is_err());
        state.reporter_rewards.remove(&item.offence);
        check_issue(&state, claim, &item).unwrap();
        assert_eq!(observe(&state, &item).unwrap().queued, 40);
        state.pending_payouts.get_mut(&q).unwrap().payload = h(22);
        assert!(observe(&state, &item).is_err());
        state.pending_payouts.insert(q, cash);
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut book = PalwBondBudgetStateV1::new(10, &policy);
        let mut log = vec![];
        book.activate_reporter_income_v2(&mut log);
        let key = legacy_queue_liability_id_v1(q);
        let old = PalwReporterIncomeBindingV1 {
            recipient: None,
            queue: Some(q),
            accepted_daa: 10,
            maximum: 40,
            payload: cash.payload,
            historical_boundary: None,
            awarded_daa: None,
            paid_daa: None,
        };
        book.bind_reporter_income_v1(key, old, &mut log).unwrap();
        state.bond_budget = Some(book);
        let before = state.clone();
        state.pending_payouts.remove(&q);
        assert!(observe(&state, &item).is_err());
        state.bond_budget.as_mut().unwrap().confirm_unattributed_payment_v1(key, 20, &mut log).unwrap();
        assert_eq!(observe(&state, &item).unwrap().paid, 40);
        assert!(check_issue(&state, claim, &item).is_err());
        assert_eq!(observe(&before, &item).unwrap().queued, 40);
        state.last_point.as_mut().unwrap().daa_score = 19;
        assert!(observe(&state, &item).is_err());
        state.last_point.as_mut().unwrap().daa_score = 20 + policy.window_daa;
        state.bond_budget.as_mut().unwrap().release_reporter_income_v1(&policy, 20 + policy.window_daa, &mut log);
        assert_eq!(observe(&state, &item).unwrap(), AwardPayments { unconfirmed: 40, ..Default::default() });
    }

    #[test]
    fn old_pending_winner_uses_the_original_bond_hold_and_single_native_queue() {
        let (mut state, item, q, cash) = setup();
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut book = PalwBondBudgetStateV1::new(10, &policy);
        let mut log = vec![];
        book.activate_reporter_income_v2(&mut log);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(2), 0));
        let binding = PalwReporterIncomeBindingV1 {
            recipient: Some(bond),
            payload: cash.payload,
            maximum: cash.amount,
            accepted_daa: 9,
            awarded_daa: Some(18),
            queue: None,
            paid_daa: None,
            historical_boundary: None,
        };
        book.bind_reporter_income_v1(native_reporter_binding_id_v1(item.offence), binding, &mut log).unwrap();
        let id = native_income_id_v1(item.offence, &bond, 3);
        let receipt = native_queued_income_id_v1(q, &bond);
        book.hold_native_income_v1(&policy, 0, id, bond, 9, 18, 40, &[], false, &mut log).unwrap();
        state.bond_budget = Some(book);
        state.reporter_rewards.insert(item.offence, cash);
        assert_eq!(observe(&state, &item).unwrap().unqueued, 40);
        state.reporter_rewards.remove(&item.offence);
        assert!(observe(&state, &item).is_err());
        state.bond_budget.as_mut().unwrap().pay_native_income_v1(&policy, &id, 19, 40, receipt, true, &mut log).unwrap();
        state.pending_payouts.insert(q, cash);
        assert_eq!(observe(&state, &item).unwrap().queued, 40);
        state.pending_payouts.remove(&q);
        assert!(observe(&state, &item).is_err());
        state.bond_budget.as_mut().unwrap().confirm_native_income_payment_v1(&policy, &receipt, 20, &mut log).unwrap();
        assert_eq!(observe(&state, &item).unwrap(), AwardPayments { paid: 40, ..Default::default() });
    }
}
