use super::*;
use crate::{
    palw_bond_budget_v1::{PalwBondBudgetMirrorV1, PalwBondBudgetPolicyV1, PalwBondBudgetStateV1},
    palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
    tx::TransactionOutpoint,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn at(n: u64, daa_score: u64) -> Point {
    Point { block: h(n), daa_score, blue_score: n, subsidy: 0 }
}

#[test]
fn expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase() {
    check_finder_income(None);
}

#[test]
fn rooted_finder_payment_keeps_its_claim_and_material_hold_through_actual_drain_and_expiry() {
    check_finder_income(Some(18));
}

#[test]
fn pre_fence_award_requires_original_import_and_verdict_binding_before_later_tranches() {
    check_finder_income(Some(19));
}

#[test]
fn material_import_counts_only_the_outstanding_principal_and_excludes_old_queues() {
    use crate::palw_bond_budget_v1::{PalwMaterialIncomeV1, material_pending_id_v1};
    let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
    let params = Params::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_bond_budget(Some(PalwBondBudgetMirrorV1 { from_daa: 10, policy: policy.clone(), allocation: None }))
        .with_reporter_income_from(Some(10))
        .with_material_income_from(Some(20));
    let mut book = PalwBondBudgetStateV1::new(10, &policy);
    let mut writes = vec![];
    book.activate_reporter_income_v2(&mut writes);
    let award = native_reporter_binding_id_v1(h(7));
    let bond = Bond(TransactionOutpoint::new(h(2), 0));
    let queue = reporter_tranche_queue_v1(award, 0);
    let income = native_queued_income_id_v1(queue, &bond);
    book.stage_reporter_income_v1(award, bond, 18, 40, &mut writes).unwrap();
    assert_eq!(book.redeem_reporter_income_v1(&policy, 100, &award, 19, income, 15, &mut writes).unwrap(), 15);
    let debt = book.claims[&award];
    let decision = Observed { block: h(25), daa: 17, ms: 5 };
    let check = |row, entries: &[Entry]| {
        let mut trace = Trace::default();
        trace.register(h(99), h(7), h(20), row, decision).unwrap();
        assert!(trace.tracks_drain(h(90), h(20)));
        assert!(!trace.tracks_drain(h(90), h(21)));
        trace.check_import(entries, &params)
    };
    book.activate_material_income_v3(&mut writes);
    writes.clear();
    book.put_material_income_v1(
        material_pending_id_v1(award),
        Some(PalwMaterialIncomeV1 {
            root: None,
            amount: 25,
            accepted_daa: 18,
            payment: PalwMaterialPaymentV1::Pending { income: award },
        }),
        &mut writes,
    )
    .unwrap();
    // A distinct, already transferred queue remains anonymous.
    book.put_material_income_v1(
        h(77),
        Some(PalwMaterialIncomeV1 {
            root: None,
            amount: 15,
            accepted_daa: 20,
            payment: PalwMaterialPaymentV1::Queued {
                income: None,
                queue: Some(queue),
                queued_daa: 20,
                paid_daa: None,
                release_daa: None,
            },
        }),
        &mut writes,
    )
    .unwrap();
    book.bind_material_income_v1(h(99), award, &mut writes).unwrap();
    let rows: Vec<Entry> = writes.into_iter().map(Entry::from).collect();
    check(debt, &rows).unwrap();
    assert!(check(Debt { consumed: Vector::ZERO, ..debt }, &rows).is_err());
    assert!(check(debt, &rows[..2]).is_err());
    let redeemed = Debt { consumed: debt.reserved, ..debt };
    check(redeemed, &rows[1..2]).unwrap();
    assert!(check(redeemed, &rows).is_err());
}

fn check_selected_grant(book: &PalwBondBudgetStateV1, once: &Marker, entries: &[Entry]) {
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_offence_v1::{PalwConsumedOffenceV1, PalwOffenceKindV1},
    };
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    route.aux.insert((ONCE, once.obligation.id_v1().to_vec()), borsh::to_vec(once).unwrap());
    let mut state = State::genesis();
    state.kernel_route = Some(route);
    state.bond_budget = Some(book.clone());
    state.consumed_offences.insert(
        h(7),
        PalwConsumedOffenceV1 {
            kind: PalwOffenceKindV1::ExecutorRefuted,
            accused: TransactionOutpoint::new(h(12), 0),
            amount: 100,
            collected: 100,
            accepted_daa: 17,
            execution_root: h(15),
            claim_id: h(99),
        },
    );
    let index = entries.len() - 1;
    grant::selected(&state, h(7), &at(30, 18), entries, index).unwrap();
    assert!(grant::selected(&state, h(7), &at(30, 19), entries, index).is_err());
    assert!(grant::selected(&state, h(7), &at(30, 18), &entries[1..], index - 1).is_err());
    state.consumed_offences.get_mut(&h(7)).unwrap().accepted_daa = 16;
    assert!(grant::selected(&state, h(7), &at(30, 18), entries, index).is_err());
}

fn check_finder_income(material_from: Option<u64>) {
    let material = material_from.is_some();
    let rooted = material_from == Some(18);
    let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
    let params = Params::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_bond_budget(Some(PalwBondBudgetMirrorV1 { from_daa: 10, policy: policy.clone(), allocation: None }))
        .with_reporter_income_from(Some(10))
        .with_material_income_from(material_from)
        .with_settlement_once_from(Some(18));
    let mut book = PalwBondBudgetStateV1::new(10, &policy);
    let mut writes = vec![];
    book.activate_reporter_income_v2(&mut writes);
    if rooted {
        book.activate_material_income_v3(&mut writes);
    }
    let award = native_reporter_binding_id_v1(h(7));
    let bond = Bond(TransactionOutpoint::new(h(2), 0));
    let credit = Payout { payload: h(20), amount: 15 };
    let queue = reporter_tranche_queue_v1(award, 0);
    let income = native_queued_income_id_v1(queue, &bond);
    book.bind_reporter_income_v1(
        award,
        crate::palw_bond_budget_v1::PalwReporterIncomeBindingV1 {
            recipient: Some(bond),
            payload: credit.payload,
            maximum: 40,
            accepted_daa: 17,
            awarded_daa: None,
            queue: None,
            paid_daa: None,
            historical_boundary: None,
        },
        &mut writes,
    )
    .unwrap();
    // The winner is bound at the decision. The later reveal updates
    // that exact binding between the debt and the vesting note.
    writes.clear();
    let once = Marker {
        version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation: Obligation::of(Leg::ReporterAward, h(7).as_bytes()),
        consumer: Consumer::ReporterReveal,
        amount: 40,
        debit: Debit::Held { amount: 40 },
        settled_daa: 18,
    };
    let mut start = vec![Entry::KernelRouteRow {
        table: ONCE,
        key: once.obligation.id_v1().to_vec(),
        old: None,
        new: Some(borsh::to_vec(&once).unwrap()),
    }];
    book.stage_reporter_income_v1(award, bond, 18, 40, &mut writes).unwrap();
    book.mark_reporter_awarded_v1(award, 18, &mut writes).unwrap();
    if rooted {
        book.bind_material_income_v1(h(99), award, &mut writes).unwrap();
    }
    start.extend(writes.drain(..).map(Entry::from));
    start.push(Entry::VestingNote(crate::palw_vesting_v1::PalwVestingNoteV1::ReporterAwarded {
        offence_id: h(7),
        reporter: bond,
        payload: credit.payload,
        sompi: 40,
    }));
    check_selected_grant(&book, &once, &start);
    if material && !rooted {
        // The first v3 tick imports only the remaining pre-fence cash.
        use crate::palw_bond_budget_v1::{PalwMaterialIncomeV1, material_pending_id_v1};
        book.activate_material_income_v3(&mut writes);
        book.put_material_income_v1(
            material_pending_id_v1(award),
            Some(PalwMaterialIncomeV1 {
                root: None,
                amount: 40,
                accepted_daa: 18,
                payment: PalwMaterialPaymentV1::Pending { income: award },
            }),
            &mut writes,
        )
        .unwrap();
        book.bind_material_income_v1(h(99), award, &mut writes).unwrap();
    }
    let prefix = writes.len();
    assert_eq!(book.redeem_reporter_income_v1(&policy, 100, &award, 19, income, 15, &mut writes).unwrap(), 15);
    let mut open: Vec<Entry> = writes.drain(..).map(Entry::from).collect();
    let m = Marker {
        version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation: Obligation::with_party(Leg::ReporterAwardTranche, award.as_bytes(), [0; 64], 0),
        consumer: Consumer::BondBudgetTick,
        amount: 15,
        debit: Debit::Held { amount: 15 },
        settled_daa: 19,
    };
    open.push(Entry::KernelRouteRow {
        table: ONCE,
        key: m.obligation.id_v1().to_vec(),
        old: None,
        new: Some(borsh::to_vec(&m).unwrap()),
    });
    open.push(Entry::Payout { key: queue, old: None, new: Some(credit) });
    let mut queued = State::genesis();
    queued.bond_budget = Some(book.clone());
    queued.pending_payouts.insert(queue, credit);
    queued.last_point = Some(at(40, 19));
    let mut route = Route::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    route.aux.insert((ONCE, m.obligation.id_v1().to_vec()), borsh::to_vec(&m).unwrap());
    queued.kernel_route = Some(route);
    check_reporter_tick(&queued, 19, &open, &params).unwrap();
    if material {
        let mut changed = open.clone();
        let Entry::BondBudgetRow { old: Some(raw), .. } = &mut changed[prefix + 4] else { panic!() };
        let mut hold: crate::palw_bond_budget_v1::PalwMaterialIncomeV1 = borsh::from_slice(raw).unwrap();
        hold.root = Some(h(98));
        *raw = borsh::to_vec(&hold).unwrap();
        assert!(check_reporter_tick(&queued, 19, &changed, &params).is_err());
    }
    book.confirm_native_income_payment_v1(&policy, &income, 19, &mut writes).unwrap();
    let mut paid = vec![Entry::Payout { key: queue, old: Some(credit), new: None }];
    paid.extend(writes.drain(..).map(Entry::from));
    let decision = Observed { block: h(25), daa: 17, ms: 5 };
    let setup = || {
        let mut trace = Trace::default();
        trace.register(h(99), h(7), credit.payload, book.claims[&award], decision).unwrap();
        trace.observed =
            Some(CourtReporterV3 { basis: h(71), funded: 40, redeemed: 15, paid: 0, queued: 0, tranches: 0, history: h(71) });
        trace
    };
    let finish = |mut trace: Trace, tip: &State, creation: &[Entry], settings: &Params| -> io::Result<CourtReporterV3> {
        trace.rewind(tip, &at(40, 19), creation, None, settings)?;
        let from = usize::from(!settings.settlement_once_active_at(18));
        trace.rewind(tip, &at(30, 18), &start[from..], None, settings)?;
        assert!(trace.finish().is_err());
        trace.rewind(tip, &at(25, 17), &[], None, settings)?;
        trace.finish()?.ok_or_else(invalid)
    };
    // A fence on the award block itself is too late for this conviction.
    let delayed = params.clone().with_reporter_income_from(Some(18));
    assert!(finish(setup(), &queued, &open, &delayed).is_err());
    // The next block can arrive after the original queue deadline.
    // Reopen the real sparse-clock writes, including both release keys.
    let mut sparse = queued.bond_budget.clone().unwrap();
    let paid_at = 20 + policy.window_daa;
    sparse.release_due(paid_at, &mut writes);
    assert!(writes.is_empty());
    sparse.confirm_native_income_payment_v1(&policy, &income, paid_at, &mut writes).unwrap();
    let mut later = vec![paid[0].clone()];
    later.extend(writes.drain(..).map(Entry::from));
    let due = paid_at + policy.window_daa;
    sparse.release_material_income_v1(due, &mut writes);
    sparse.release_due(due, &mut writes);
    let released: Vec<Entry> = writes.drain(..).map(Entry::from).collect();
    let mut cold = State::genesis();
    cold.bond_budget = Some(sparse);
    cold.last_point = Some(at(84, due));
    let reopen = |payment: &[Entry], expiry: &[Entry]| -> io::Result<CourtReporterV3> {
        let mut trace = setup();
        trace.rewind(&cold, &at(84, due), expiry, None, &params)?;
        trace.rewind(&cold, &at(43, paid_at), payment, Some((h(72), Some(2))), &params)?;
        finish(trace, &cold, &open, &params)
    };
    assert_eq!(reopen(&later, &released).unwrap().paid, 15);
    let mut premature = later.clone();
    premature.rotate_left(1);
    assert!(reopen(&premature, &released).is_err());
    for i in 0..later.len() {
        let mut missing = later.clone();
        missing.remove(i);
        assert!(reopen(&missing, &released).is_err(), "absent payment row {i}");
    }
    for i in 0..released.len() {
        let mut missing = released.clone();
        missing.remove(i);
        assert!(reopen(&later, &missing).is_err(), "absent release row {i}");
    }
    for i in 2..=3 {
        let mut unreserved = open.clone();
        unreserved.remove(prefix + i);
        assert!(finish(setup(), &queued, &unreserved, &params).is_err());
    }
    if material {
        // Keep both the native debt and the payout intact. Neither can
        // replace the original Claim or the unpaid part of its hold.
        for i in [4, 5] {
            let mut omitted = open.clone();
            omitted.remove(prefix + i);
            assert!(finish(setup(), &queued, &omitted, &params).is_err());
        }
        let mut missing = queued.clone();
        let pending_key = crate::palw_bond_budget_v1::material_pending_id_v1(award);
        missing.bond_budget.as_mut().unwrap().material_income.remove(&pending_key);
        assert!(finish(setup(), &missing, &open, &params).is_err());
        let mut wrong = setup();
        wrong.awards.get_mut(&award).unwrap().0.claim = h(98);
        assert!(finish(wrong, &queued, &open, &params).is_err());
        if !rooted {
            for i in 0..prefix {
                let mut skipped = open.clone();
                skipped.remove(i);
                assert!(finish(setup(), &queued, &skipped, &params).is_err(), "missing migration row {i}");
            }
            let mut reversed = open.clone();
            reversed.swap(1, 2);
            assert!(finish(setup(), &queued, &reversed, &params).is_err());
            let mut duplicate = open.clone();
            duplicate.insert(2, open[1].clone());
            assert!(finish(setup(), &queued, &duplicate, &params).is_err());
            let mut anonymous = queued.clone();
            let book = anonymous.bond_budget.as_mut().unwrap();
            book.material_income.get_mut(&pending_key).unwrap().root = None;
            assert!(finish(setup(), &anonymous, &open, &params).is_err());
        }
        let mut no_grant = setup();
        no_grant.rewind(&queued, &at(40, 19), &open, None, &params).unwrap();
        assert!(no_grant.rewind(&queued, &at(30, 18), &start[..start.len() - 1], None, &params).is_err());
    }
    for i in 0..start.len() {
        let mut incomplete = start.clone();
        incomplete.remove(i);
        let mut trace = setup();
        trace.rewind(&queued, &at(40, 19), &open, None, &params).unwrap();
        assert!(
            trace
                .rewind(&queued, &at(30, 18), &incomplete, None, &params)
                .and_then(|()| trace.rewind(&queued, &at(25, 17), &[], None, &params))
                .is_err(),
            "missing award write {i}"
        );
    }
    let mut swapped = start.clone();
    let Entry::BondBudgetRow { old: Some(old), .. } = &mut swapped[2] else { unreachable!() };
    let mut previous = borsh::from_slice::<crate::palw_bond_budget_v1::PalwReporterIncomeBindingV1>(old).unwrap();
    previous.payload = h(88);
    *old = borsh::to_vec(&previous).unwrap();
    let mut changed = setup();
    changed.rewind(&queued, &at(40, 19), &open, None, &params).unwrap();
    assert!(changed.rewind(&queued, &at(30, 18), &swapped, None, &params).is_err());
    if rooted {
        let mut duplicate = start.clone();
        duplicate.push(start[3].clone());
        let mut changed = setup();
        changed.rewind(&queued, &at(40, 19), &open, None, &params).unwrap();
        assert!(changed.rewind(&queued, &at(30, 18), &duplicate, None, &params).is_err());
    }
    let pending = finish(setup(), &queued, &open, &params).unwrap();
    assert_eq!((pending.tranches, pending.paid, pending.queued), (1, 0, 15));
    let mut settled = State::genesis();
    settled.bond_budget = Some(book.clone());
    settled.last_point = Some(at(41, 19));
    let payout = Some((h(70), Some(4)));
    let before_expiry = |tip: &State| -> io::Result<CourtReporterV3> {
        let mut trace = setup();
        trace.rewind(tip, &at(41, 19), &paid, payout, &params)?;
        finish(trace, tip, &open, &params)
    };
    let settled_result = before_expiry(&settled).unwrap();
    assert_eq!((settled_result.paid, settled_result.queued), (15, 0));
    if material {
        let receipt = material_queue_receipt_id_v1(award, income, 19);
        let hold = settled.bond_budget.as_mut().unwrap().material_income.get_mut(&receipt).unwrap();
        hold.root = Some(h(98));
        assert!(before_expiry(&settled).is_err());
    }
    let mut tip = State::genesis();
    let mut expired = book.clone();
    expired.release_material_income_v1(20 + policy.window_daa, &mut writes);
    expired.release_due(20 + policy.window_daa, &mut writes);
    assert!(!expired.claims.contains_key(&income));
    let expiry: Vec<Entry> = writes.drain(..).map(Entry::from).collect();
    tip.bond_budget = Some(expired);
    tip.last_point = Some(at(80, 20 + policy.window_daa));
    let rewind = |entries: &[Entry]| -> io::Result<Trace> {
        let mut trace = setup();
        trace.rewind(&tip, &at(80, 20 + policy.window_daa), &expiry, None, &params)?;
        trace.rewind(&tip, &at(41, 19), entries, payout, &params)?;
        Ok(trace)
    };
    let result = finish(rewind(&paid).unwrap(), &tip, &open, &params).unwrap();
    let mut premature = paid.clone();
    premature.rotate_left(1);
    assert!(finish(rewind(&premature).unwrap(), &tip, &open, &params).is_err());
    assert_eq!((result.tranches, result.paid, result.queued), (1, 15, 0));
    assert_ne!(result.history, pending.history);
    assert_eq!(result.history, settled_result.history);
    assert!(finish(setup(), &tip, &open, &params).is_err());
    assert!(finish(rewind(&paid[..1]).unwrap(), &tip, &open, &params).is_err());
    assert!(finish(rewind(&paid[1..]).unwrap(), &tip, &open, &params).is_err());
    assert!(finish(rewind(&paid).unwrap(), &queued, &open, &params).is_err());
    let mut no_expiry = setup();
    no_expiry.rewind(&tip, &at(41, 19), &paid, payout, &params).unwrap();
    assert!(finish(no_expiry, &tip, &open, &params).is_err());
    let mut repeated = rewind(&paid).unwrap();
    assert!(repeated.rewind(&tip, &at(39, 19), &paid, payout, &params).is_err());
    let mut wrong = paid.clone();
    wrong[0] = Entry::Payout { key: reporter_tranche_queue_v1(award, 15), old: Some(credit), new: None };
    assert!(finish(rewind(&wrong).unwrap(), &tip, &open, &params).is_err());
    let mut legacy = open.clone();
    legacy.remove(legacy.len() - 2);
    assert!(finish(rewind(&paid).unwrap(), &tip, &legacy, &params).is_err());
    let old = params.clone().with_settlement_once_from(Some(20));
    assert_eq!(finish(rewind(&paid).unwrap(), &tip, &legacy, &old).unwrap(), result);
    assert!(finish(rewind(&paid).unwrap(), &tip, &open, &old).is_err());
}

#[test]
fn equal_amounts_cannot_move_a_finder_drain_to_a_sibling_or_another_payee() {
    let t = Tranche {
        award: h(1),
        offset: 5,
        credit: Payout { payload: h(2), amount: 5 },
        bond: Bond(TransactionOutpoint::new(h(5), 1)),
        queue: h(3),
        income: h(4),
    };
    let drain = CourtDrainV3 { block: h(11), transaction: h(12), index: None, value: 5 };
    let row = t.receipt(9, 20, false);
    let check = |payee, block, row| t.payment(&at(10, 9), None, Some((payee, drain)), Some((block, row)));
    assert_eq!(check(h(2), h(11), row).unwrap(), Some(drain));
    assert!(check(h(2), h(13), row).is_err());
    assert!(check(h(3), h(11), row).is_err());
    assert!(check(h(2), h(11), Debt { accepted_daa: 8, ..row }).is_err());
    assert!(t.payment(&at(11, 9), None, Some((h(2), drain)), Some((h(11), row))).is_err());
}

#[test]
fn a_ruling_without_reporter_debt_still_requires_its_first_selected_edge() {
    let claim = h(10);
    let decision = Observed { block: h(14), daa: 8, ms: 100 };
    let receipt = Qf1RefutationReceipt {
        case: h(11),
        decision: decision.block,
        verdict_marker: [3; 64],
        filing: crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource { transaction: h(12), funding: None },
    };
    let prior = Selected {
        claim,
        reservation: h(1),
        work: h(2),
        original: Observed { block: h(4), daa: 7, ms: 10 },
        g14: None,
        certificate: None,
        adverse: None,
        missed: None,
        locked: None,
    };
    let child = Selected { adverse: Some((decision, receipt)), ..prior };
    let image = |row: Selected| borsh::to_vec(&row).unwrap();
    let before = image(prior);
    let after = image(child);
    let start = || {
        let mut trace = Trace::default();
        add(&mut trace.rulings, claim, child.adverse).unwrap();
        trace
    };
    let mut trace = start();
    assert!(trace.finish().is_err());
    let later = image(Selected { locked: Some(Observed { block: h(15), daa: 8, ms: 120 }), ..child });
    trace.cross_ruling(claim, &at(15, 8), Some(&after), Some(&later)).unwrap();
    assert!(trace.finish().is_err());
    trace.cross_ruling(claim, &at(14, 8), Some(&before), Some(&after)).unwrap();
    assert!(trace.finish().unwrap().is_none());
    assert!(trace.cross_ruling(claim, &at(14, 8), Some(&before), Some(&after)).is_err());
    for wrong in [at(15, 8), at(14, 9)] {
        assert!(start().cross_ruling(claim, &wrong, Some(&before), Some(&after)).is_err());
    }
    let other = image(Selected { adverse: Some((decision, Qf1RefutationReceipt { case: h(20), ..receipt })), ..prior });
    assert!(start().cross_ruling(claim, &at(14, 8), Some(&before), Some(&other)).is_err());
    assert!(start().cross_ruling(claim, &at(14, 8), Some(&other), Some(&after)).is_err());
}
