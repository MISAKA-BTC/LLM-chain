fn fund(b: &mut Book, amount: u64, ready: bool) {
    let epoch = b.header.allocation.unwrap().index;
    b.accrue(amount, &mut vec![]);
    advance(b, epoch, 5, amount, ready, |_| true, &mut vec![]).unwrap();
}

#[test]
fn first_exec_plans_transfer_separately_without_another_carve() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    let ids = [h(60), h(61), h(62)];
    fund(&mut b, 5, false);
    for (i, id) in ids.into_iter().enumerate() {
        plan_opening(&mut b, id, h(80 + i as u64), 2000, &mut vec![]).unwrap();
    }
    fund(&mut b, 10, false);
    let snapshot = pool_view(&b, None, false, 7).unwrap();
    assert_eq!(snapshot["standbySompi"], 0);
    assert_eq!(snapshot["count"], 0);
    let filtered = pool_view(&b, Some(&ids[0]), false, 7).unwrap();
    assert_eq!(filtered["planned"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["planned"][0]["model"], ids[0].to_string());
    assert_eq!(filtered["count"], 0);
    assert!(pool_view(&b, Some(&h(96)), false, 7).is_none());
    assert_eq!(snapshot["planned"].as_array().unwrap().len(), 3);
    assert!(plans_match(&b, e, 1999));
    assert!(!plans_match(&b, e, 2000));
    assert_eq!(deduction(&b, e), 15);
    for id in ids.into_iter().rev() {
        assert!(!matches(&b, id, 5));
        assert!(view(&b, id, false).is_none());
        on_opening(&mut b, id, 1, &mut vec![]).unwrap();
        assert!(!matches(&b, id, 5));
    }
    fund(&mut b, 0, true);
    for id in ids {
        assert!(matches(&b, id, 5));
    }
    assert!(pool_view(&b, None, false, 7).unwrap()["planned"].as_array().unwrap().is_empty());
    assert_eq!(deduction(&b, e), 15);
    mark_used(&mut b, ids[0], e, &mut vec![]);
    plan_opening(&mut b, ids[0], h(99), 2010, &mut vec![]).unwrap();
    assert!(!matches(&b, ids[0], 5));
    assert!(pool_view(&b, None, false, 7).unwrap()["planned"].as_array().unwrap().is_empty());
}

#[test]
fn first_exec_rejection_returns_only_new_worker_income_and_keeps_gross_limit() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    for i in 0..7 {
        let (id, anchor) = (h(110 + i), h(150 + i));
        plan_opening(&mut b, id, anchor, 2000, &mut vec![]).unwrap();
        fund(&mut b, 5, false);
        let before = b.clone();
        reject_plan(&mut b, id, h(500), &mut vec![]).unwrap();
        assert_eq!(b, before);
        reject_plan(&mut b, id, anchor, &mut vec![]).unwrap();
        reject_plan(&mut b, id, anchor, &mut vec![]).unwrap();
        assert_eq!(deduction(&b, e), 0);
        assert_eq!(plans::refunded(&b, e), (i + 1) * 5);
    }
    plan_opening(&mut b, h(51), h(52), 2010, &mut vec![]).unwrap();
    fund(&mut b, 5, true);
    let snap = pool_view(&b, None, false, 7).unwrap();
    assert_eq!(snap["planned"][0]["fundedSompi"], 0);
    assert_eq!(snap["ordinaryAccruedSompi"], 40);
    assert_eq!(snap["refundedSompi"], 35);
}

#[test]
fn first_exec_plan_original_deadline_and_invalidated_proposal_release_once() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    fund(&mut b, 2, false);
    let (a, z) = (h(70).min(h(71)), h(70).max(h(71)));
    plan_opening(&mut b, z, h(88), 2001, &mut vec![]).unwrap();
    plan_opening(&mut b, a, h(87), 2000, &mut vec![]).unwrap();
    fund(&mut b, 4, false);
    let before = b.clone();
    let snap = pool_view(&b, None, false, 7).unwrap();
    assert_eq!(snap["planned"][0]["fundedSompi"], 5);
    assert_eq!(snap["planned"][1]["fundedSompi"], 1);
    let mut j = Vec::new();
    plans::prune(&mut b, 2000, |_, _| true, &mut j).unwrap();
    assert_eq!(deduction(&b, e), 3);
    assert_eq!(b.models[&pool()].capital >> 64, 2);
    plans::prune(&mut b, 2000, |_, _| false, &mut j).unwrap();
    assert_eq!(deduction(&b, e), 2);
    assert_eq!(plans::refunded(&b, e), 4);
    let after = b.clone();
    for w in j.iter().rev() {
        let PalwBudgetWriteV1::Row { table, key, old, new } = w else { panic!() };
        b.apply_row(*table, key, old, new, true).unwrap();
    }
    assert_eq!(b, before);
    for w in &j {
        let PalwBudgetWriteV1::Row { table, key, old, new } = w else { panic!() };
        b.apply_row(*table, key, old, new, false).unwrap();
    }
    assert_eq!(b, after);
}

#[test]
fn first_exec_plan_partial_commitment_cannot_fund_a_second_model() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    let a = h(91);
    plan_opening(&mut b, a, h(110), 2000, &mut vec![]).unwrap();
    fund(&mut b, 3, true);
    on_opening(&mut b, a, 2, &mut vec![]).unwrap();
    fund(&mut b, 0, true);
    assert!(!matches(&b, a, 5));
    assert_eq!(view(&b, a, false).unwrap()["fundedSompi"], 3);
    fund(&mut b, 2, true);
    assert!(matches(&b, a, 5));
    reject_plan(&mut b, a, h(110), &mut vec![]).unwrap();
    assert_eq!(deduction(&b, e), 5);
    assert_eq!(plans::refunded(&b, e), 0);
}

#[test]
fn first_exec_plan_rejects_wrong_opening_and_does_not_refund_prior_epoch_income() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    let id = h(77);
    let anchor = h(78);
    plan_opening(&mut b, id, anchor, 2400, &mut vec![]).unwrap();
    fund(&mut b, 3, true);
    let before = b.clone();
    assert!(on_admitted_opening(&mut b, id, 1, h(79), 2100, &mut vec![]).is_err());
    assert!(on_admitted_opening(&mut b, id, 1, anchor, 2400, &mut vec![]).is_err());
    assert_eq!(b, before);
    // Isolate the accounting boundary. Full carriage and epoch maintenance
    // are exercised in first_exec_plans_survive_carriage_replay_and_roll_without_ordinary_rights.
    let epoch = b.header.allocation.as_mut().unwrap();
    epoch.index += 1;
    epoch.accrued_sompi = 0;
    fund(&mut b, 2, true);
    assert_eq!(deduction(&b, e + 1), 2);
    reject_plan(&mut b, id, anchor, &mut vec![]).unwrap();
    let view = pool_view(&b, None, false, 7).unwrap();
    assert_eq!(view["refundedSompi"], 2);
    assert_eq!(view["ordinaryAccruedSompi"], 2);
    assert_eq!(view["standbySompi"], 3);
    assert_eq!(view["deductedSompi"], 0);
}

#[test]
fn first_exec_planned_mixed_outcomes_conserve_worker_income() {
    let (_, prototype) = book();
    let mut cases = 0;
    for n in 1u64..=7 {
        for standby in 0u64..=5 {
            for mask in 0u64..(1u64 << n) {
                let mut b = prototype.clone();
                let e = b.header.allocation.unwrap().index;
                fund(&mut b, standby, false);
                for i in 0..n {
                    plan_opening(&mut b, h(100 + i), h(200 + i), 2100, &mut vec![]).unwrap();
                }
                fund(&mut b, 5 * n - standby, false);
                assert_eq!(deduction(&b, e), 5 * n);
                assert!(plans_match(&b, e, 2099));
                for i in (0..n).rev() {
                    let id = h(100 + i);
                    assert!(!matches(&b, id, 5));
                    if mask & (1 << i) == 0 {
                        reject_plan(&mut b, id, h(200 + i), &mut vec![]).unwrap();
                    } else {
                        on_admitted_opening(&mut b, id, i, h(200 + i), 2099, &mut vec![]).unwrap();
                    }
                }
                fund(&mut b, 0, true);
                assert!(plans_match(&b, e, 2100));
                let slots = (0..n).filter(|i| matches(&b, h(100 + *i), 5)).count();
                assert_eq!(slots, mask.count_ones() as usize);
                let unassigned = (b.models[&pool()].capital >> 64) as u64;
                assert_eq!(unassigned + slots as u64 * 5, deduction(&b, e));
                assert_eq!(deduction(&b, e) + plans::refunded(&b, e), 5 * n);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 1524);
}
