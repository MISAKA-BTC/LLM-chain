use super::*;
use crate::palw_bond_budget_v1::{
    PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetClaimRowV1, PalwBudgetVectorV1, PalwReporterIncomeBindingV1,
};
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_state_v2::PalwDeltaEntryV2 as Entry;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn bond(n: u64) -> PalwBondKeyV2 {
    PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(n), 1))
}

fn initial() -> PalwChainStateV2 {
    let mut state = PalwChainStateV2::genesis();
    state.bonds.insert(
        bond(1),
        PalwBondStateV2 {
            pubkey: vec![],
            operator_id: id(2),
            collateral: 100,
            slashed: 0,
            status: PalwBondStatusV2::Active,
            registered_daa: 0,
            payout_payload: id(2),
            capable_classes: Default::default(),
        },
    );
    state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(3), id(4)), None, Default::default()));
    state
}

#[test]
fn physical_reservations_follow_journal_and_refuse_missing_or_mispriced_lots() {
    let initial = initial();
    let key = bond(1);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, ..Default::default() };
    let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    duty_exposure(&mut b, Duty::PanelSeat, id(10), id(8), key, 30, true).unwrap();
    formula::claim_change(&mut b, key, id(11), id(8), None, Some(20)).unwrap();
    common_tb1::reserve_service_seat(&mut b, id(12), key, 15).unwrap();
    b.state.check_bmr1_recoveries_v1().unwrap();
    let both = b.state.clone();
    for k in [
        source_key(key),
        lot_key(key, 1),
        lot_key(key, 2),
        formula::owner(key, 2),
        Duty::PanelSeat.key(id(10), key),
        holder_lease_balance_key(key),
    ] {
        let mut broken = both.clone();
        assert!(broken.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, k)).is_some());
        assert!(broken.check_bmr1_recoveries_v1().is_err());
    }
    let mut damaged = both.clone();
    let src = both.bmr1_source(key).unwrap();
    let rows = &mut damaged.kernel_route.as_mut().unwrap().aux;
    rows.insert((TABLE, source_key(key)), borsh::to_vec(&Source { reserved: 64, ..src }).unwrap());
    assert!(damaged.check_bmr1_recoveries_v1().is_err());
    let mut reduced = both.clone();
    let backing = reduced.bonds.get_mut(&key).unwrap();
    backing.collateral = 5;
    backing.slashed = 95;
    reduced.check_bmr1_recoveries_v1().unwrap();

    for entry in b.entries.iter().rev() {
        apply_delta_entry(&mut b.state, entry, true).unwrap();
    }
    b.state.check_bmr1_recoveries_v1().unwrap();
    assert_eq!(b.state.state_root(), initial.state_root());
    for entry in &b.entries {
        apply_delta_entry(&mut b.state, entry, false).unwrap();
    }
    b.state.check_bmr1_recoveries_v1().unwrap();
    assert_eq!(b.state.state_root(), both.state_root());

    // Released lots stay readable after the bond has left the selected set.
    common_tb1::release_service_seat(&mut b, id(12), id(2), key, 15).unwrap();
    duty_exposure(&mut b, Duty::PanelSeat, id(10), id(8), key, 30, false).unwrap();
    formula::claim_change(&mut b, key, id(11), id(8), Some(20), None).unwrap();
    b.state.bonds.remove(&key);
    b.state.check_bmr1_recoveries_v1().unwrap();
    assert_eq!(b.state.bmr1_source(key).unwrap().reserved, 0);
}

#[test]
fn restore_refuses_dangling_reverse_reservations_and_review_rows() {
    for (key, raw) in [
        (balance_key(bond(1)), borsh::to_vec(&1u64).unwrap()),
        (holder_lease_balance_key(bond(1)), borsh::to_vec(&1u64).unwrap()),
        (panel_v2::balance_key(bond(1)), borsh::to_vec(&1u64).unwrap()),
        (review_hold::scheduled(20, id(8)), borsh::to_vec(&1u32).unwrap()),
        (vec![b'H'; 141], borsh::to_vec(&(1u64, 0u64)).unwrap()),
    ] {
        let mut state = initial();
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), raw);
        assert!(state.check_bmr1_recoveries_v1().is_err());
    }
}

fn conviction() -> PalwChainStateV2 {
    let mut state = initial();
    state.consumed_offences.insert(
        id(8),
        PalwConsumedOffenceV1 {
            kind: PalwOffenceKindV1::CourtConviction,
            accused: bond(1).0,
            amount: 200,
            collected: 100,
            accepted_daa: 10,
            execution_root: Hash64::default(),
            claim_id: id(9),
        },
    );
    state.last_point = Some(PalwBlockContextV2 { block: id(10), daa_score: 20, blue_score: 10, subsidy: 0 });
    state
}

#[test]
fn restore_preserves_legacy_multi_bond_verdict_and_exact_reveal_deadline() {
    let mut state = conviction();
    let offence = id(8);
    let payload = id(17);
    let winner = PalwRewardWinnerV1 { committed_daa: 0, commitment: Hash64::default(), reporter: bond(2), payload };
    state
        .reward_pending
        .insert(offence, PalwPendingRewardV1 { amount: 49, reveal_until: 20, evidence_id: Hash64::default(), best: Some(winner) });
    state.check_bmr1_recoveries_v1().unwrap();
    let prior = state.clone();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    state.reward_pending.get_mut(&offence).unwrap().reveal_until = 10 + params.window_receipt();
    state.last_point.as_mut().unwrap().daa_score = 10;
    state.check_restored_reporter_payments_v1(&params).unwrap();
    // A historical named Court award has neither a CCU filing nor an
    // individual BMR1 debit. Do not impose the new journal shape on it.
    let named = Entry::RewardPending { key: offence, old: None, new: state.reward_pending(&offence).copied() };
    check_recovery_entries(&state, *state.last_point().unwrap(), &[named], &params).unwrap();
    for adjustment in [-1i64, 1] {
        let mut changed = state.clone();
        changed.reward_pending.get_mut(&offence).unwrap().reveal_until =
            (10 + params.window_receipt()).checked_add_signed(adjustment).unwrap();
        assert!(changed.check_restored_reporter_payments_v1(&params).is_err());
    }
    state = prior.clone();
    state.last_point.as_mut().unwrap().daa_score = 21;
    assert!(state.check_bmr1_recoveries_v1().is_err());
    state.reward_pending.remove(&offence);
    state.reporter_counters.awarded_sompi = 49;
    let cash = PalwPayoutV2 { payload, amount: 49 };
    state.reporter_rewards.insert(offence, cash);
    state.check_bmr1_recoveries_v1().unwrap();
    state.pending_payouts.insert(palw_reporter_payout_key_v1(&offence), cash);
    assert!(state.check_bmr1_recoveries_v1().is_err());
    state.reporter_rewards.remove(&offence);
    state.check_bmr1_recoveries_v1().unwrap();
    state.consumed_offences.get_mut(&offence).unwrap().collected = 48;
    assert!(state.check_bmr1_recoveries_v1().is_err());
    prior.check_bmr1_recoveries_v1().unwrap();
}

fn deferred_award() -> PalwChainStateV2 {
    let mut state = conviction();
    let offence = id(8);
    state.reporter_counters.awarded_sompi = 40;
    let award = native_reporter_binding_id_v1(offence);
    let mut journal = vec![];
    let mut book = PalwBondBudgetStateV1::new(10, &PalwBondBudgetPolicyV1::unapproved_probe_v1());
    book.activate_reporter_income_v2(&mut journal);
    book.bind_reporter_income_v1(
        award,
        PalwReporterIncomeBindingV1 {
            recipient: Some(bond(2)),
            payload: id(21),
            maximum: 40,
            accepted_daa: 10,
            awarded_daa: Some(18),
            queue: None,
            paid_daa: None,
            historical_boundary: None,
        },
        &mut journal,
    )
    .unwrap();
    book.stage_reporter_income_v1(award, bond(2), 18, 40, &mut journal).unwrap();
    state.bond_budget = Some(book);
    state
}

#[test]
fn restored_deferred_award_uses_frozen_payee_and_original_full_amount() {
    let mut state = deferred_award();
    let offence = id(8);
    let award = native_reporter_binding_id_v1(offence);
    state.bond_budget.as_mut().unwrap().claims.get_mut(&award).unwrap().consumed.reward_sompi = 15;
    state.check_bmr1_recoveries_v1().unwrap();
    state.reporter_rewards.insert(offence, PalwPayoutV2 { payload: id(21), amount: 40 });
    assert!(state.check_bmr1_recoveries_v1().is_err());
    state.reporter_rewards.remove(&offence);
    state.bond_budget.as_mut().unwrap().claims.get_mut(&award).unwrap().bond = bond(3);
    assert!(state.check_bmr1_recoveries_v1().is_err());
    state.bond_budget.as_mut().unwrap().reporter_income.remove(&award);
    assert!(state.check_bmr1_recoveries_v1().is_err());
}

#[test]
fn restored_open_reservations_cannot_wrap_liability_or_final_weight() {
    let mut book = PalwBondBudgetStateV1::new(10, &PalwBondBudgetPolicyV1::unapproved_probe_v1());
    let row = PalwBudgetClaimRowV1 {
        bond: bond(1),
        model: None,
        accepted_daa: 10,
        reuse_not_before: 11,
        reserved: PalwBudgetVectorV1::ZERO,
        consumed: PalwBudgetVectorV1::ZERO,
        open: true,
        in_window: false,
        live: true,
        origin: PalwBudgetOriginV1::Attempt,
        liability_sompi: u128::MAX,
    };
    book.claims.insert(id(1), row);
    book.claims.insert(id(2), row);
    assert_eq!(book.check_consistency(), Err("open liability overflow"));
    for entry in book.claims.values_mut() {
        entry.liability_sompi = 0;
        entry.reserved.final_weight = u128::MAX;
    }
    assert_eq!(book.check_consistency(), Err("open Final weight overflow"));
}

fn queued_tranches() -> (PalwChainStateV2, PalwStateParamsV2, PalwBondBudgetPolicyV1) {
    queued_tranches_with_journal(&mut vec![])
}

fn queued_tranches_with_journal(last: &mut Vec<Entry>) -> (PalwChainStateV2, PalwStateParamsV2, PalwBondBudgetPolicyV1) {
    use crate::palw_bond_budget_v1::PalwBondBudgetMirrorV1;
    use crate::palw_settlement_once_v1::*;
    use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};
    let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_bond_budget(Some(PalwBondBudgetMirrorV1 { from_daa: 10, policy: policy.clone(), allocation: None }))
        .with_reporter_income_from(Some(10))
        .with_settlement_once_from(Some(18));
    let mut state = deferred_award();
    let award = native_reporter_binding_id_v1(id(8));
    let put = |state: &mut PalwChainStateV2, obligation: PalwSettlementObligationV1, consumer, amount, settled_daa| {
        let marker = PalwSettlementOnceRowV1 {
            version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
            obligation,
            consumer,
            amount,
            settled_daa,
            debit: PalwSettlementDebitV1::Held { amount },
        };
        state
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec()), borsh::to_vec(&marker).unwrap());
    };
    assert!(state.check_restored_reporter_payments_v1(&params).is_err());
    put(
        &mut state,
        PalwSettlementObligationV1::of(PalwSettlementLegV1::ReporterAward, id(8).as_bytes()),
        PalwSettlementConsumerV1::ReporterReveal,
        40,
        18,
    );
    let mut journal = vec![];
    for (start, amount, daa) in [(0, 15, 19), (15, 25, 20)] {
        journal.clear();
        let queue = reporter_tranche_queue_v1(award, start);
        let receipt = native_queued_income_id_v1(queue, &bond(2));
        let paid = state
            .bond_budget
            .as_mut()
            .unwrap()
            .redeem_reporter_income_v1(&policy, 100, &award, daa, receipt, amount, &mut journal)
            .unwrap();
        assert_eq!(paid, amount);
        state.pending_payouts.insert(queue, PalwPayoutV2 { payload: id(21), amount });
        assert!(state.check_restored_reporter_payments_v1(&params).is_err());
        let tranche =
            PalwSettlementObligationV1::with_party(PalwSettlementLegV1::ReporterAwardTranche, award.as_bytes(), [0; 64], start);
        put(&mut state, tranche, PalwSettlementConsumerV1::BondBudgetTick, amount, daa);
        if daa == 20 {
            last.extend(journal.drain(..).map(Entry::from));
            let table = PALW_SETTLEMENT_ONCE_TABLE_V1;
            let key = tranche.id_v1().to_vec();
            let new = state.kernel_route.as_ref().unwrap().aux.get(&(table, key.clone())).cloned();
            last.push(Entry::KernelRouteRow { table, key, old: None, new });
            last.push(Entry::Payout { key: queue, old: None, new: state.pending_payout(&queue).copied() });
        }
        state.check_restored_reporter_payments_v1(&params).unwrap();
    }
    state.check_bmr1_recoveries_v1().unwrap();
    (state, params, policy)
}

#[test]
fn migrated_queue_reopens_payment_only_at_its_own_drain_even_on_the_first_tick() {
    use crate::palw_state_v2::palw_bond_budget_fold_v1::legacy_queue_liability_id_v1;
    let (state, params, _) = queued_tranches();
    let queue = palw_reporter_payout_key_v1(&id(6));
    let key = legacy_queue_liability_id_v1(queue);
    let point = *state.last_point().unwrap();
    let cash = PalwPayoutV2 { payload: id(81), amount: 25 };
    for same_block in [true, false] {
        let mut book = state.bond_budget().unwrap().clone();
        let mut writes = vec![];
        let current = PalwReporterIncomeBindingV1 {
            recipient: None,
            payload: cash.payload,
            maximum: cash.amount,
            accepted_daa: if same_block { point.daa_score } else { point.daa_score - 1 },
            awarded_daa: None,
            queue: Some(queue),
            paid_daa: same_block.then_some(point.daa_score),
            historical_boundary: None,
        };
        book.bind_reporter_income_v1(key, current, &mut writes).unwrap();
        if !same_block {
            writes.clear();
            book.confirm_unattributed_payment_v1(key, point.daa_score, &mut writes).unwrap();
        }
        let mut child = state.clone();
        child.bond_budget = Some(book);
        let mut entries = vec![Entry::Payout { key: queue, old: Some(cash), new: None }];
        entries.extend(writes.into_iter().map(Entry::from));
        let check = |rows: &[Entry]| check_recovery_entries(&child, point, rows, &params);
        check(&entries).unwrap();
        assert!(check(&entries[1..]).is_err());
        entries[0] = Entry::Payout { key: id(91), old: Some(cash), new: None };
        assert!(check(&entries).is_err());
    }
}

#[test]
fn selected_reporter_tick_requires_the_original_window_and_credit_across_the_marker_fence() {
    let mut entries = vec![];
    let (state, params, _) = queued_tranches_with_journal(&mut entries);
    let point = *state.last_point().unwrap();
    let check = |rows: &[Entry], p: &PalwStateParamsV2| check_recovery_entries(&state, point, rows, p);
    check(&entries, &params).unwrap();
    for i in 0..entries.len() {
        let mut missing = entries.clone();
        missing.remove(i);
        assert!(check(&missing, &params).is_err());
    }
    let mut wrong = entries.clone();
    let Entry::Payout { new: Some(cash), .. } = wrong.last_mut().unwrap() else { panic!() };
    cash.payload = id(22);
    assert!(check(&wrong, &params).is_err());
    let mut earlier = entries.clone();
    let Entry::KernelRouteRow { table, key, .. } = earlier.remove(entries.len() - 2) else { panic!() };
    let mut original = state.clone();
    original.kernel_route.as_mut().unwrap().aux.remove(&(table, key));
    assert!(check_recovery_entries(&original, point, &entries, &params).is_err());
    let legacy = params.clone().with_settlement_once_from(Some(point.daa_score + 1));
    check_recovery_entries(&original, point, &earlier, &legacy).unwrap();
    assert!(check(&entries, &legacy).is_err());
    let mut undo = state.clone();
    for entry in entries.iter().rev() {
        apply_delta_entry(&mut undo, entry, true).unwrap();
    }
    assert!(check_recovery_entries(&undo, point, &entries, &params).is_err());
    for entry in &entries {
        apply_delta_entry(&mut undo, entry, false).unwrap();
    }
    assert_eq!(undo.state_root(), state.state_root());
    check_recovery_entries(&undo, point, &entries, &params).unwrap();
}

#[test]
fn restored_reporter_credit_requires_the_funded_increment_then_seal_then_queue() {
    let mut entries = vec![];
    let (state, params, _) = queued_tranches_with_journal(&mut entries);
    let check = |journal: &[Entry]| state.check_restored_reporter_drain_v1(&params, journal);
    check(&entries).unwrap();
    let end = entries.len();
    assert!(check(&entries[1..]).is_err());
    assert!(check(&entries[..end - 1]).is_err());
    let mut replaced = entries.clone();
    let Entry::KernelRouteRow { old, new, .. } = &mut replaced[end - 2] else { panic!("missing tranche marker") };
    *old = new.take();
    assert!(check(&replaced[end - 2..end - 1]).is_err());
    let mut changed = entries.clone();
    changed.swap(end - 1, end - 2);
    assert!(check(&changed).is_err());
    changed.remove(end - 1);
    assert!(check(&changed).is_err());
    entries.push(entries[end - 1].clone());
    assert!(check(&entries).is_err());
}

#[test]
fn restored_reporter_drain_pairs_the_exact_queue_and_hold_on_each_selected_branch() {
    use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};
    let (before, params, policy) = queued_tranches();
    let award = native_reporter_binding_id_v1(id(8));
    // Different children at the same DAA. Only the older tranche
    // needs a new deadline. Both require the live-to-paid transition.
    for start in [0, 15] {
        let mut state = before.clone();
        let key = reporter_tranche_queue_v1(award, start);
        let receipt = native_queued_income_id_v1(key, &bond(2));
        let row = state.pending_payouts.remove(&key).unwrap();
        let mut writes = vec![];
        state.bond_budget.as_mut().unwrap().confirm_native_income_payment_v1(&policy, &receipt, 20, &mut writes).unwrap();
        let mut entries = vec![Entry::Payout { key, old: Some(row), new: None }];
        entries.extend(writes.into_iter().map(Entry::from));
        let selected = |rows: &[Entry]| check_recovery_entries(&state, *state.last_point().unwrap(), rows, &params);
        selected(&entries).unwrap();
        assert!(selected(&entries[1..]).is_err());
        let check = |journal: &[Entry]| state.check_restored_reporter_drain_v1(&params, journal);
        check(&entries).unwrap();
        assert!(check(&entries[1..]).is_err());
        assert!(check(&entries[..1]).is_err());
        let mut changed = entries.clone();
        for (k, p) in [
            (reporter_tranche_queue_v1(award, 15 - start), row),
            (key, PalwPayoutV2 { payload: id(22), ..row }),
            (key, PalwPayoutV2 { amount: row.amount + 1, ..row }),
        ] {
            changed[0] = Entry::Payout { key: k, old: Some(p), new: None };
            if k != key {
                assert!(selected(&changed).is_err());
            }
            assert!(check(&changed).is_err());
        }
        let mut reversed = entries.clone();
        reversed.rotate_left(1);
        assert!(selected(&reversed).is_err());
        assert!(check(&reversed).is_err());
        for e in entries.iter().rev() {
            apply_delta_entry(&mut state, e, true).unwrap();
        }
        assert_eq!(state.state_root(), before.state_root());
        assert!(state.check_restored_reporter_drain_v1(&params, &entries).is_err());
        for e in &entries {
            apply_delta_entry(&mut state, e, false).unwrap();
        }
        state.check_restored_reporter_drain_v1(&params, &entries).unwrap();

        let expiry = 20 + policy.window_daa;
        let mut retired = vec![];
        state.last_point.as_mut().unwrap().daa_score = expiry;
        state.bond_budget.as_mut().unwrap().release_due(expiry, &mut retired);
        let retired = retired.into_iter().map(Entry::from).collect::<Vec<_>>();
        state.check_restored_reporter_drain_v1(&params, &retired).unwrap();
        state.last_point.as_mut().unwrap().daa_score -= 1;
        assert!(state.check_restored_reporter_drain_v1(&params, &retired).is_err());
    }
}

#[test]
fn restored_tranches_must_cover_only_post_fence_progress_and_exact_queue() {
    use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementOnceRowV1};
    use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};
    let (mut state, params, policy) = queued_tranches();
    let mut journal = vec![];
    let award = native_reporter_binding_id_v1(id(8));
    let queue = reporter_tranche_queue_v1(award, 0);
    let receipt = native_queued_income_id_v1(queue, &bond(2));
    let before = state.clone();
    state.pending_payouts.remove(&queue);
    assert!(state.check_restored_reporter_payments_v1(&params).is_err());
    state.bond_budget.as_mut().unwrap().confirm_native_income_payment_v1(&policy, &receipt, 20, &mut journal).unwrap();
    state.check_restored_reporter_payments_v1(&params).unwrap();
    state.bond_budget.as_mut().unwrap().claims.remove(&receipt);
    assert!(state.check_restored_reporter_payments_v1(&params).is_err());
    before.check_restored_reporter_payments_v1(&params).unwrap();
    let mut old = before;
    old.kernel_route.as_mut().unwrap().aux.retain(|(table, _), raw| {
        *table != PALW_SETTLEMENT_ONCE_TABLE_V1 || borsh::from_slice::<PalwSettlementOnceRowV1>(raw).unwrap().settled_daa >= 20
    });
    old.check_restored_reporter_payments_v1(&params.with_settlement_once_from(Some(20))).unwrap();
}

#[test]
fn restored_reporter_tranche_cannot_reserve_model_quota_or_another_liability() {
    use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};
    let (state, params, _) = queued_tranches();
    let award = native_reporter_binding_id_v1(id(8));
    let receipt = native_queued_income_id_v1(reporter_tranche_queue_v1(award, 0), &bond(2));
    let reject = |key: Hash64, edit: fn(&mut PalwBudgetClaimRowV1)| {
        let mut changed = state.clone();
        edit(changed.bond_budget.as_mut().unwrap().claims.get_mut(&key).unwrap());
        assert!(changed.check_restored_reporter_payments_v1(&params).is_err());
    };
    reject(award, |r| r.liability_sompi = 1);
    reject(receipt, |r| r.liability_sompi = 1);
    reject(receipt, |r| r.model = Some((id(9), 0)));
    reject(receipt, |r| {
        r.reserved.final_weight = 1;
        r.consumed = r.reserved;
    });
    state.check_restored_reporter_payments_v1(&params).unwrap();
}

#[test]
fn restored_reporter_window_advances_only_after_drain_and_never_beyond_the_tip() {
    use crate::palw_state_v2::palw_bond_budget_fold_v1::{native_queued_income_id_v1, reporter_tranche_queue_v1};
    let (mut state, params, policy) = queued_tranches();
    let queue = reporter_tranche_queue_v1(native_reporter_binding_id_v1(id(8)), 0);
    let receipt = native_queued_income_id_v1(queue, &bond(2));
    let reject_clock = |original: &PalwChainStateV2, start: u64| {
        let mut changed = original.clone();
        changed.bond_budget.as_mut().unwrap().claims.get_mut(&receipt).unwrap().reuse_not_before = start + policy.window_daa;
        assert!(changed.check_restored_reporter_payments_v1(&params).is_err());
    };
    // Accepted at 19, tip at 20. Until drain, even a one-step advance is invalid.
    reject_clock(&state, 18);
    reject_clock(&state, 20);
    for paid in [19, 20] {
        let mut journal = vec![];
        let mut at = state.clone();
        at.pending_payouts.remove(&queue);
        at.bond_budget.as_mut().unwrap().confirm_native_income_payment_v1(&policy, &receipt, paid, &mut journal).unwrap();
        at.check_restored_reporter_payments_v1(&params).unwrap();
        reject_clock(&at, 18);
        reject_clock(&at, 21);
    }
    // A live queue can outlast W. On a sparse chain its actual drain
    // re-arms the full window, and only then may the receipt expire.
    let mut journal = vec![];
    let late = 20 + policy.window_daa;
    state.last_point.as_mut().unwrap().daa_score = late;
    state.bond_budget.as_mut().unwrap().release_due(late, &mut journal);
    state.check_restored_reporter_payments_v1(&params).unwrap();
    state.pending_payouts.remove(&queue);
    let book = state.bond_budget.as_mut().unwrap();
    book.confirm_native_income_payment_v1(&policy, &receipt, late, &mut journal).unwrap();
    assert_eq!(book.claims[&receipt].reuse_not_before, late + policy.window_daa);
    state.check_restored_reporter_payments_v1(&params).unwrap();
    let expiry = late + policy.window_daa;
    state.last_point.as_mut().unwrap().daa_score = expiry;
    state.bond_budget.as_mut().unwrap().release_due(expiry, &mut journal);
    assert!(!state.bond_budget.as_ref().unwrap().claims.contains_key(&receipt));
    state.check_restored_reporter_payments_v1(&params).unwrap();
}

#[test]
fn migration_keeps_only_the_winner_of_a_real_pending_reward() {
    let mut state = conviction();
    let id_offence = id(8);
    let winner = PalwRewardWinnerV1 { reporter: bond(2), payload: id(21), committed_daa: 0, commitment: Hash64::default() };
    let mut book = PalwBondBudgetStateV1::new(20, &PalwBondBudgetPolicyV1::unapproved_probe_v1());
    let mut journal = vec![];
    book.activate_reporter_income_v2(&mut journal);
    book.bind_reporter_income_v1(
        native_reporter_binding_id_v1(id_offence),
        PalwReporterIncomeBindingV1 {
            recipient: Some(winner.reporter),
            payload: winner.payload,
            maximum: 49,
            accepted_daa: 10,
            awarded_daa: None,
            queue: None,
            paid_daa: None,
            historical_boundary: None,
        },
        &mut journal,
    )
    .unwrap();
    state.bond_budget = Some(book);
    state
        .reward_pending
        .insert(id_offence, PalwPendingRewardV1 { amount: 49, reveal_until: 20, evidence_id: Hash64::default(), best: Some(winner) });
    state.check_bmr1_recoveries_v1().unwrap();
    state.reward_pending.remove(&id_offence);
    state.consumed_offences.remove(&id_offence);
    assert!(state.check_bmr1_recoveries_v1().is_err());
}

#[test]
fn individual_court_reserve_forfeits_only_after_reveal_and_counts_only_the_reserve() {
    individual_court_sweep(None);
}

#[test]
fn individual_court_award_reopens_only_the_swept_winner_and_exact_cash() {
    individual_court_sweep(Some(PalwRewardWinnerV1 { committed_daa: 8, commitment: id(19), reporter: bond(2), payload: id(17) }));
}

fn individual_court_sweep(best: Option<PalwRewardWinnerV1>) {
    let mut initial = conviction();
    let id = Hash64::from_u64_word;
    let offence = id(8);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap().with_rcore_plus_mirrors(
        Some(0),
        100,
        Vec::new(),
    );
    let end = 10 + params.window_receipt();
    initial.last_point.as_mut().unwrap().daa_score = end;
    initial.bonds.get_mut(&bond(1)).unwrap().slashed = 100;
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    let reserve = CourtSplit::Legacy49.reserve(100) as u64;
    let receipt = RecoveryReceipt {
        claim: id(9),
        decision: id(10),
        case: id(11),
        evidence_case: id(10),
        evidence: id(12),
        funding: bond(1),
        lot: 1,
        opening_sequence: 0,
        cap: 200,
        principal_debit: 100,
        finder_reserve: reserve,
        initial_burn: 100 - reserve,
        filing_daa: 10,
        finder_output: None,
        awarded: 0,
        terminal_burn: 0,
    };
    receipt.write_open(&mut b, offence).unwrap();
    update_totals(&mut b, |t| {
        t.recovered = 100;
        t.finder_reserved = reserve.into();
        t.court_burn = receipt.initial_burn.into();
        Some(())
    })
    .unwrap();
    b.write_reward_pending(
        offence,
        Some(PalwPendingRewardV1 { amount: reserve, reveal_until: end, evidence_id: receipt.evidence, best }),
    )
    .unwrap();
    let point = *b.state.last_point().unwrap();
    sweep_reward_reveals(&mut b, &point).unwrap();
    assert!(b.state.reward_pending(&offence).is_some());
    b.state.check_restored_reporter_payments_v1(&params).unwrap();
    let held = b.state.clone();
    let at = b.entries.len();
    let closed = PalwBlockContextV2 { block: id(13), daa_score: end + 1, blue_score: point.blue_score + 1, ..point };
    sweep_reward_reveals(&mut b, &closed).unwrap();
    // The same terminal rows cannot have existed at the inclusive deadline.
    assert!(b.state.check_restored_reporter_payments_v1(&params).is_err());
    b.state.last_point = Some(closed);
    b.state.check_restored_reporter_payments_v1(&params).unwrap();
    disbursements(&b.state).unwrap();
    let journal = &b.entries[at..];
    let check = |rows: &[Entry]| check_recovery_entries(&b.state, closed, rows, &params);
    check(journal).unwrap();
    assert!(check_recovery_entries(&b.state, point, journal, &params).is_err());
    assert!(check(&journal[1..]).is_err());
    assert!(check(&journal[..1]).is_err());
    let mut bad = journal.to_vec();
    let Entry::RewardPending { old: Some(p), .. } = &mut bad[0] else { panic!() };
    p.reveal_until -= 1;
    assert!(check(&bad).is_err());
    let mut bad = journal.to_vec();
    let Entry::KernelRouteRow { old: Some(raw), .. } =
        bad.iter_mut().find(|e| matches!(e, Entry::KernelRouteRow { key, .. } if *key == recovery_key(offence))).unwrap()
    else {
        panic!()
    };
    *raw = borsh::to_vec(&RecoveryReceipt { lot: 2, ..receipt }).unwrap();
    assert!(check(&bad).is_err());
    let mut bad = journal.to_vec();
    let Entry::KernelRouteRow { new: Some(raw), .. } =
        bad.iter_mut().find(|e| matches!(e, Entry::KernelRouteRow { key, .. } if *key == row(TOTALS, &[]))).unwrap()
    else {
        panic!()
    };
    let mut totals: SupplyTotals = borsh::from_slice(raw).unwrap();
    totals.cancelled_unissued += 1;
    *raw = borsh::to_vec(&totals).unwrap();
    assert!(check(&bad).is_err());
    let mut missing = b.state.clone();
    if let Some(winner) = best {
        let mut bad = journal.to_vec();
        let Entry::ReporterReward { new: Some(cash), .. } =
            bad.iter_mut().find(|e| matches!(e, Entry::ReporterReward { .. })).unwrap()
        else {
            panic!()
        };
        cash.payload = id(18);
        assert!(check(&bad).is_err());
        let mut bad = journal.to_vec();
        let Entry::RewardPending { old: Some(p), .. } = &mut bad[0] else { panic!() };
        p.best = Some(PalwRewardWinnerV1 { reporter: bond(3), ..winner });
        assert!(check(&bad).is_err());
        assert_eq!(b.state.qf1_bmr1_recovery(offence).unwrap().awarded, reserve);
        assert_eq!(b.state.bmr1_supply_totals().unwrap().court_burn, u128::from(receipt.initial_burn));
        use crate::palw_vesting_v1::{
            PalwVestingLegKindV1, PalwVestingLegV1, PalwVestingMoveV1, PalwVestingNoteV1, PalwVestingSourceV1,
        };
        let mut moving = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let next = PalwVestingMoveV1 {
            source: PalwVestingSourceV1::Reporter { offence_id: offence },
            legs: vec![PalwVestingLegV1 {
                kind: PalwVestingLegKindV1::Reporter,
                payee_bond: None,
                payload: winner.payload,
                amount: reserve,
                queue_key: Some(palw_reporter_payout_key_v1(&offence)),
            }],
        };
        moving.apply_vesting_move(&next, closed.daa_score).unwrap();
        let check_move = |rows: &[Entry]| check_recovery_entries(&moving.state, closed, rows, &params);
        let moved = &moving.entries;
        check_move(moved).unwrap();
        let mut same_block = journal.to_vec();
        same_block.extend_from_slice(moved);
        check_move(&same_block).unwrap();
        assert!(check_move(&moved[1..]).is_err());
        assert!(check_move(&moved[..2]).is_err());
        let mut wrong = moved.to_vec();
        let Entry::VestingNote(PalwVestingNoteV1::Moved { legs, .. }) = &mut wrong[2] else { panic!() };
        legs[0].amount -= 1;
        assert!(check_move(&wrong).is_err());
        for entry in moved.iter().rev() {
            apply_delta_entry(&mut moving.state, entry, true).unwrap();
        }
        assert_eq!(moving.state.state_root(), b.state.state_root());
        missing.reporter_counters.awarded_sompi -= 1;
    } else {
        assert_eq!(b.state.qf1_bmr1_recovery(offence).unwrap().terminal_burn, reserve);
        assert_eq!(b.state.bmr1_supply_totals().unwrap().court_burn, 100);
        assert_eq!(b.state.reporter_counters.forgone_sompi, u128::from(reserve));
        missing.reporter_counters.forgone_sompi -= 1;
    }
    assert!(disbursements(&missing).is_err());
    for entry in b.entries[at..].iter().rev() {
        apply_delta_entry(&mut b.state, entry, true).unwrap();
    }
    b.state.last_point = Some(point);
    assert_eq!(b.state.state_root(), held.state_root());
}
