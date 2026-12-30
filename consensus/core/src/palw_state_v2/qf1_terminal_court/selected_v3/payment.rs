//! The award, its redemption into one or more queues and the physical
//! coinbase drain are three different stages of the native state machine.
use super::*;
use crate::{
    palw_bond_budget_v1::{
        PALW_BOND_BUDGET_STATE_VERSION_V3, PalwBudgetOriginV1 as Origin, PalwMaterialPaymentV1, material_pending_id_v1,
        material_queue_receipt_id_v1,
    },
    palw_settlement_once_v1::{
        PALW_SETTLEMENT_ONCE_TABLE_V1 as ONCE, PalwSettlementConsumerV1 as Consumer, PalwSettlementDebitV1 as Debit,
        PalwSettlementLegV1 as Leg, PalwSettlementObligationV1 as Obligation, PalwSettlementOnceRowV1 as Marker,
    },
    palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, native_reporter_binding_id_v1, reporter_tranche_queue_v1},
};
use court::settlement::{AwardPayments, Collection};
mod basis;
mod single;

fn marker(route: &Route, obligation: Obligation, consumer: Consumer, from: u64, now: u64) -> io::Result<Option<Marker>> {
    let key = obligation.id_v1();
    let Some(raw) = route.aux.get(&(ONCE, key.to_vec())) else { return Ok(None) };
    let m: Marker = borsh::from_slice(raw)?;
    m.validate_v1(&key).map_err(|_| invalid())?;
    if m.obligation != obligation
        || m.consumer != consumer
        || m.amount == 0
        || m.debit != (Debit::Held { amount: m.amount })
        || !(from..=now).contains(&m.settled_daa)
    {
        return Err(invalid());
    }
    Ok(Some(m))
}

fn record(out: &mut AwardPayments, amount: u64, live: Option<bool>, pending: bool, paid: Option<bool>) -> io::Result<()> {
    if amount == 0 || pending != (live == Some(true)) || paid.is_some_and(|confirmed| live != Some(!confirmed)) {
        return Err(invalid());
    }
    let dst = match live {
        Some(true) => &mut out.queued,
        Some(false) => &mut out.paid,
        None => &mut out.unconfirmed,
    };
    *dst = dst.checked_add(amount).ok_or_else(invalid)?;
    Ok(())
}

pub(super) fn observe(state: &State, claim: Hash64, item: &Collection) -> io::Result<AwardPayments> {
    let mut result = AwardPayments::default();
    if item.awarded == 0 {
        return Ok(result);
    }
    let id = item.offence;
    let award = native_reporter_binding_id_v1(id);
    let Some((budget, debt)) = state.bond_budget().and_then(|b| b.claims.get(&award).map(|d| (b, d))) else {
        return single::observe(state, item);
    };
    basis::check_debt(debt, item.awarded)?;
    let binding = budget.reporter_income.get(&award).ok_or_else(invalid)?;
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let now = state.last_point().ok_or_else(invalid)?.daa_score;
    let granted =
        marker(route, Obligation::of(Leg::ReporterAward, id.as_bytes()), Consumer::ReporterReveal, binding.accepted_daa, now)?;
    if debt.origin != Origin::DeferredReporterIncome
        || debt.reserved.reward_sompi != item.awarded
        || binding.recipient != Some(debt.bond)
        || binding.awarded_daa != Some(debt.accepted_daa)
        || binding.maximum != item.awarded
        || item.beneficiary != Some(binding.payload)
        || granted.is_some_and(|m| m.amount != item.awarded || m.settled_daa != debt.accepted_daa)
    {
        return Err(invalid());
    }
    let queued = debt.consumed.reward_sompi;
    result.unqueued = item.awarded.checked_sub(queued).ok_or_else(invalid)?;
    // Native awards bind the actual conviction claim. The migration can
    // also retain a pre-fence balance with no known subject. Never replace
    // an unknown subject or move a known hold to an equal-valued award.
    let remainder = budget.material_income.get(&material_pending_id_v1(award));
    // The material fence imports every still-funded reporter remainder,
    // even when the original subject is unknown. A missing row is not
    // that legacy quarantine. Check before a missing tranche marker can
    // leave the whole redeemed prefix unconfirmed.
    if budget.header.version >= PALW_BOND_BUDGET_STATE_VERSION_V3 && result.unqueued != 0 && remainder.is_none() {
        return Err(invalid());
    }
    if remainder.is_some_and(|row| {
        row.root.is_some_and(|id| id != claim)
            || row.accepted_daa != debt.accepted_daa
            || row.amount != result.unqueued
            || result.unqueued == 0
            || row.payment != (PalwMaterialPaymentV1::Pending { income: award })
    }) {
        return Err(invalid());
    }
    // Queues predating migration can have only a legacy payout-key
    // receipt. From the first explicit transfer onward the same income
    // must keep its original (possibly unknown) subject on each tranche.
    let mut transferred = None;
    let mut cursor = 0u64;
    let mut previous = debt.accepted_daa;
    while cursor < queued {
        let obligation = Obligation::with_party(Leg::ReporterAwardTranche, award.as_bytes(), [0; 64], cursor);
        let Some(m) = marker(route, obligation, Consumer::BondBudgetTick, previous, now)? else {
            // A pre-fence or missing progress marker gives no evidence
            // of which queue was physically paid. Do not infer a release.
            result.unconfirmed = result.unconfirmed.checked_add(queued - cursor).ok_or_else(invalid)?;
            break;
        };
        let queue = reporter_tranche_queue_v1(award, cursor);
        let income = native_queued_income_id_v1(queue, &debt.bond);
        let receipt = budget.claims.get(&income);
        let pending = state.pending_payout(&queue);
        if pending.is_some_and(|p| p.payload != binding.payload || p.amount != m.amount)
            || receipt.is_some_and(|r| {
                r.origin != Origin::NativeIncomeQueued
                    || r.bond != debt.bond
                    || r.accepted_daa != m.settled_daa
                    || !r.in_window
                    || r.open
                    || r.reserved.reward_sompi != m.amount
                    || r.consumed != r.reserved
            })
        {
            return Err(invalid());
        }
        let key = material_queue_receipt_id_v1(award, income, m.settled_daa);
        let paid = if let Some(row) = budget.material_income.get(&key) {
            let PalwMaterialPaymentV1::Queued { income: Some(queued), queue: None, queued_daa, paid_daa, release_daa } = row.payment
            else {
                return Err(invalid());
            };
            if row.root.is_some_and(|id| id != claim)
                || result.unqueued != 0 && remainder.is_none_or(|pending| pending.root != row.root)
                || transferred.is_some_and(|root| root != row.root)
                || row.amount != m.amount
                || row.accepted_daa != debt.accepted_daa
                || queued != income
                || queued_daa != m.settled_daa
                || paid_daa.is_some() != release_daa.is_some()
                || paid_daa.is_some_and(|at| at < queued_daa || at > now || release_daa.is_none_or(|end| end <= at))
                || release_daa.is_some_and(|end| receipt.is_none_or(|r| r.reuse_not_before != end))
            {
                return Err(invalid());
            }
            transferred = Some(row.root);
            Some(paid_daa.is_some())
        } else {
            // Expiry removes both receipts. A live or quarantined cash
            // receipt cannot outlast its corresponding material hold.
            if transferred.is_some() && receipt.is_some() {
                return Err(invalid());
            }
            None
        };
        record(&mut result, m.amount, receipt.map(|r| r.live), pending.is_some(), paid)?;
        previous = m.settled_daa;
        cursor = cursor.checked_add(m.amount).filter(|v| *v <= queued).ok_or_else(invalid)?;
    }
    if [result.unqueued, result.queued, result.paid, result.unconfirmed].into_iter().try_fold(0u64, u64::checked_add)
        != Some(item.awarded)
    {
        return Err(invalid());
    }
    Ok(result)
}

// The block drains parent cash before issuing awards. A new single
// payment must still be visible. Deferred rights have their own debt.
pub(super) fn check_issue(state: &State, claim: Hash64, item: &Collection) -> io::Result<()> {
    let p = observe(state, claim, item)?;
    let award = native_reporter_binding_id_v1(item.offence);
    if let Some(book) = state.bond_budget().filter(|b| b.claims.contains_key(&award)) {
        // This is the actual award edge, not restoration of a migrated
        // legacy debt. Its unqueued share is bound to this verdict now.
        if book.header.version >= PALW_BOND_BUDGET_STATE_VERSION_V3
            && p.unqueued != 0
            && book.material_income.get(&material_pending_id_v1(award)).and_then(|row| row.root) != Some(claim)
        {
            return Err(invalid());
        }
    } else if p.unqueued.checked_add(p.queued) != Some(item.awarded) {
        return Err(invalid());
    }
    Ok(())
}

// Selected-delta readers can resolve expired income only after
// validating the state-only observation above.
pub(super) mod history;

impl State {
    /// Observe every offence and physical receipt against one selection.
    /// Expired receipts leave that portion unconfirmed, including old
    /// single payments whose exact queue quarantine has ended.
    pub fn gc2_court_recoveries_v3(&self, claim: Hash64) -> io::Result<Option<Vec<(Collection, AwardPayments)>>> {
        let Some(collections) = self.gc2_court_collections_v3(claim)? else { return Ok(None) };
        let mut result = Vec::with_capacity(collections.len());
        for c in collections {
            let payment = observe(self, claim, &c)?;
            result.push((c, payment));
        }
        Ok(Some(result))
    }

    pub fn gc2_court_award_payments_v3(&self, claim: Hash64) -> io::Result<Option<BTreeMap<Hash64, AwardPayments>>> {
        Ok(self.gc2_court_recoveries_v3(claim)?.map(|rows| rows.into_iter().map(|(c, p)| (c.offence, p)).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_drained_tranche_receipt_confirms_payment_and_rollback_restores_the_queue() {
        let mut p = AwardPayments { unqueued: 3, ..Default::default() };
        record(&mut p, 5, Some(false), false, Some(true)).unwrap();
        record(&mut p, 2, None, false, None).unwrap();
        let before = p;
        record(&mut p, 7, Some(true), true, Some(false)).unwrap();
        assert_eq!((p.unqueued, p.queued, p.paid, p.unconfirmed), (3, 7, 5, 2));
        let mut sibling = before;
        record(&mut sibling, 7, Some(false), false, Some(true)).unwrap();
        assert_eq!((sibling.queued, sibling.paid), (0, 12));
        assert!(record(&mut p, 7, Some(true), false, None).is_err());
        assert!(record(&mut p, 7, Some(true), true, Some(true)).is_err());
        assert!(record(&mut p, 7, Some(false), true, Some(true)).is_err());
        assert_eq!(p.paid, 5);
    }

    #[test]
    fn native_award_progress_is_not_a_receipt_for_coinbase_drain() {
        check_award_progress(false);
    }

    #[test]
    fn reporter_material_retains_the_original_claim_remaining_debt_and_physical_release() {
        check_award_progress(true);
    }

    use crate::{
        palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwReporterIncomeBindingV1},
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        palw_state_v2::{PalwBondKeyV2, PalwPayoutV2},
        tx::TransactionOutpoint,
    };

    fn award_state(material: bool) -> (State, Hash64, Collection) {
        let h = Hash64::from_u64_word;
        let claim = h(99);
        let bond = |id| PalwBondKeyV2(TransactionOutpoint::new(h(id), 0));
        let item = Collection {
            offence: h(8),
            owner: h(3),
            funding: bond(1),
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
        let mut state = State::genesis();
        state.kernel_route = Some(Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        state.last_point = Some(Point { block: h(10), daa_score: 20, blue_score: 7, subsidy: 0 });
        let award = native_reporter_binding_id_v1(item.offence);
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut budget = PalwBondBudgetStateV1::new(10, &policy);
        let mut log = vec![];
        budget.activate_reporter_income_v2(&mut log);
        if material {
            budget.activate_material_income_v3(&mut log);
        }
        budget
            .bind_reporter_income_v1(
                award,
                PalwReporterIncomeBindingV1 {
                    recipient: Some(bond(2)),
                    payload: h(21),
                    maximum: 40,
                    accepted_daa: 10,
                    awarded_daa: Some(18),
                    queue: None,
                    paid_daa: None,
                    historical_boundary: None,
                },
                &mut log,
            )
            .unwrap();
        budget.stage_reporter_income_v1(award, bond(2), 18, 40, &mut log).unwrap();
        if material {
            budget.bind_material_income_v1(claim, award, &mut log).unwrap();
        }
        put(&mut state, Obligation::of(Leg::ReporterAward, item.offence.as_bytes()), 40, Consumer::ReporterReveal, 18);
        state.bond_budget = Some(budget);
        (state, claim, item)
    }

    fn put(state: &mut State, obligation: Obligation, amount: u64, consumer: Consumer, settled_daa: u64) {
        let m = Marker {
            version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
            obligation,
            amount,
            consumer,
            settled_daa,
            debit: Debit::Held { amount },
        };
        state.kernel_route.as_mut().unwrap().aux.insert((ONCE, obligation.id_v1().to_vec()), borsh::to_vec(&m).unwrap());
    }

    #[test]
    fn deferred_award_requires_its_pending_material_before_redemption_and_preserves_legacy_quarantine() {
        let (mut state, claim, item) = award_state(true);
        let key = material_pending_id_v1(native_reporter_binding_id_v1(item.offence));
        check_issue(&state, claim, &item).unwrap();
        let original = state.clone();
        state.bond_budget.as_mut().unwrap().material_income.get_mut(&key).unwrap().root = None;
        assert_eq!(observe(&state, claim, &item).unwrap().unqueued, item.awarded);
        assert!(check_issue(&state, claim, &item).is_err());
        state.bond_budget.as_mut().unwrap().material_income.remove(&key);
        assert!(observe(&state, claim, &item).is_err());
        assert!(check_issue(&state, claim, &item).is_err());
        check_issue(&original, claim, &item).unwrap();
        let (old, claim, item) = award_state(false);
        check_issue(&old, claim, &item).unwrap();
    }

    #[test]
    fn later_tranches_keep_the_first_material_subject_after_the_remainder_is_exhausted() {
        let (mut state, claim, item) = award_state(true);
        let award = native_reporter_binding_id_v1(item.offence);
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut keys = vec![];
        for (cursor, amount, now) in [(0, 15, 19), (15, 25, 20)] {
            let queue = reporter_tranche_queue_v1(award, cursor);
            let book = state.bond_budget.as_mut().unwrap();
            let income = native_queued_income_id_v1(queue, &book.claims[&award].bond);
            assert_eq!(book.redeem_reporter_income_v1(&policy, 100, &award, now, income, amount, &mut vec![]).unwrap(), amount);
            state.pending_payouts.insert(queue, PalwPayoutV2 { payload: item.beneficiary.unwrap(), amount });
            put(
                &mut state,
                Obligation::with_party(Leg::ReporterAwardTranche, award.as_bytes(), [0; 64], cursor),
                amount,
                Consumer::BondBudgetTick,
                now,
            );
            keys.push(material_queue_receipt_id_v1(award, income, now));
        }
        assert!(!state.bond_budget().unwrap().material_income.contains_key(&material_pending_id_v1(award)));
        assert_eq!(observe(&state, claim, &item).unwrap().queued, 40);
        let mut wrong = state.clone();
        wrong.bond_budget.as_mut().unwrap().material_income.get_mut(&keys[1]).unwrap().root = None;
        assert!(observe(&wrong, claim, &item).is_err());
        wrong.bond_budget.as_mut().unwrap().material_income.remove(&keys[1]);
        assert!(observe(&wrong, claim, &item).is_err());
        // A prefix can precede the material fence. Without an earlier
        // explicit transfer, its absent per-income row proves no fault.
        state.bond_budget.as_mut().unwrap().material_income.remove(&keys[0]);
        assert_eq!(observe(&state, claim, &item).unwrap().queued, 40);
    }

    fn check_award_progress(material: bool) {
        let (mut state, claim, item) = award_state(material);
        let h = Hash64::from_u64_word;
        let bond = |id| PalwBondKeyV2(TransactionOutpoint::new(h(id), 0));
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut log = vec![];
        let award = native_reporter_binding_id_v1(item.offence);
        let mut budget = state.bond_budget.take().unwrap();
        let q = reporter_tranche_queue_v1(award, 0);
        let receipt = native_queued_income_id_v1(q, &bond(2));
        assert_eq!(budget.redeem_reporter_income_v1(&policy, 100, &award, 19, receipt, 15, &mut log).unwrap(), 15);
        state.bond_budget = Some(budget);
        state.pending_payouts.insert(q, PalwPayoutV2 { payload: h(21), amount: 15 });
        assert_eq!(observe(&state, claim, &item).unwrap(), AwardPayments { unqueued: 25, unconfirmed: 15, ..Default::default() });
        put(
            &mut state,
            Obligation::with_party(Leg::ReporterAwardTranche, award.as_bytes(), [0; 64], 0),
            15,
            Consumer::BondBudgetTick,
            19,
        );
        let before = state.clone();
        let mut wrong = state.clone();
        wrong.pending_payouts.get_mut(&q).unwrap().payload = h(22);
        assert!(observe(&wrong, claim, &item).is_err());
        let mut wrong = state.clone();
        wrong.bond_budget.as_mut().unwrap().claims.get_mut(&receipt).unwrap().accepted_daa = 18;
        assert!(observe(&wrong, claim, &item).is_err());
        state.pending_payouts.remove(&q);
        assert!(observe(&state, claim, &item).is_err());
        state.bond_budget.as_mut().unwrap().confirm_native_income_payment_v1(&policy, &receipt, 20, &mut log).unwrap();
        let expected = AwardPayments { unqueued: 25, paid: 15, ..Default::default() };
        assert_eq!(observe(&state, claim, &item).unwrap(), expected);
        if material {
            let pending = material_pending_id_v1(award);
            let paid = material_queue_receipt_id_v1(award, receipt, 19);
            for key in [pending, paid] {
                let mut wrong = state.clone();
                wrong.bond_budget.as_mut().unwrap().material_income.get_mut(&key).unwrap().root = Some(h(98));
                assert!(observe(&wrong, claim, &item).is_err());
            }
            // One income cannot alternate between an identified claim
            // and the unknown legacy quarantine across a partial drain.
            for key in [pending, paid] {
                let mut split = state.clone();
                split.bond_budget.as_mut().unwrap().material_income.get_mut(&key).unwrap().root = None;
                assert!(observe(&split, claim, &item).is_err());
            }
            let mut legacy = state.clone();
            let holds = &mut legacy.bond_budget.as_mut().unwrap().material_income;
            holds.get_mut(&pending).unwrap().root = None;
            holds.get_mut(&paid).unwrap().root = None;
            assert_eq!(observe(&legacy, claim, &item).unwrap(), expected);
            let mut wrong = state.clone();
            wrong.bond_budget.as_mut().unwrap().material_income.get_mut(&pending).unwrap().amount -= 1;
            assert!(observe(&wrong, claim, &item).is_err());
            wrong.bond_budget.as_mut().unwrap().material_income.remove(&pending);
            assert!(observe(&wrong, claim, &item).is_err());
            let mut wrong = state.clone();
            wrong.bond_budget.as_mut().unwrap().claims.get_mut(&receipt).unwrap().reuse_not_before += 1;
            assert!(observe(&wrong, claim, &item).is_err());
            state.bond_budget.as_mut().unwrap().material_income.remove(&paid);
        }
        state.bond_budget.as_mut().unwrap().claims.remove(&receipt);
        assert_eq!(observe(&state, claim, &item).unwrap(), AwardPayments { unqueued: 25, unconfirmed: 15, ..Default::default() });
        assert_eq!(observe(&before, claim, &item).unwrap(), AwardPayments { unqueued: 25, queued: 15, ..Default::default() });
    }
}
