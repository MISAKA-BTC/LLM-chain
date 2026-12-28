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

#[test]
fn first_exec_partial_transfers_keep_opening_order_ahead_of_undecided_proposals() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    let (early, late) = (h(30).max(h(31)), h(30).min(h(31)));
    let waiting = h(32);
    let pending = h(33);
    plan_opening(&mut b, waiting, h(40), 2000, &mut vec![]).unwrap();
    fund(&mut b, 5, false);
    on_admitted_opening(&mut b, waiting, 0, h(40), 1500, &mut vec![]).unwrap();
    // The smaller model arrives after the first partial increment. Both
    // amounts transfer before anyone has observed a joint Ready.
    plan_opening(&mut b, early, h(41), 2000, &mut vec![]).unwrap();
    fund(&mut b, 2, false);
    plan_opening(&mut b, late, h(42), 2000, &mut vec![]).unwrap();
    fund(&mut b, 1, false);
    on_admitted_opening(&mut b, early, 1, h(41), 1501, &mut vec![]).unwrap();
    on_admitted_opening(&mut b, late, 2, h(42), 1502, &mut vec![]).unwrap();
    plan_opening(&mut b, pending, h(43), 2000, &mut vec![]).unwrap();
    let mut b: Book = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
    fund(&mut b, 4, false);
    assert_eq!(view(&b, early, false).unwrap()["status"], "waitingForJointReady");
    let later = view(&b, late, false).unwrap();
    assert_eq!(later["fundedSompi"], 2);
    assert!(later["expiresExclusiveEpoch"].is_null());
    assert_eq!(pool_view(&b, None, false, 7).unwrap()["planned"][0]["fundedSompi"], 0);
    assert_eq!(deduction(&b, e), 12);
    fund(&mut b, 4, true);
    for id in [waiting, early, late] {
        assert!(matches(&b, id, 5));
        assert_eq!(entry(&b, id).unwrap().epoch, e);
    }
    assert_eq!(pool_view(&b, None, false, 7).unwrap()["planned"][0]["fundedSompi"], 1);
    assert_eq!(deduction(&b, e), 16);
}

#[test]
fn first_exec_queued_listing_cannot_create_an_eighth_preparation_slot() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    for i in 0..7 {
        plan_opening(&mut b, h(100 + i), h(200 + i), 2100, &mut vec![]).unwrap();
    }
    let queued = h(90);
    on_opening(&mut b, queued, 0, &mut vec![]).unwrap();
    // An immediate, fully ready start occupies no preparation slot.
    let mut ready = b.clone();
    fund(&mut ready, 5, true);
    assert!(matches(&ready, queued, 5));
    assert!(plans_match(&ready, e, 1500));
    fund(&mut b, 3, false);
    assert_eq!(entry(&b, queued).unwrap().capital, QUEUED);
    assert!(plans_match(&b, e, 1500));
    let (id, anchor) = (0..7).map(|i| (h(100 + i), h(200 + i))).min().unwrap();
    on_admitted_opening(&mut b, id, 1, anchor, 1500, &mut vec![]).unwrap();
    assert_eq!(view(&b, id, false).unwrap()["fundedSompi"], 3);
    plan_opening(&mut b, h(91), h(92), 2100, &mut vec![]).unwrap();
    assert_eq!(pool_view(&b, None, false, 7).unwrap()["planned"].as_array().unwrap().len(), 6);
    fund(&mut b, 2, false);
    assert_eq!(view(&b, id, false).unwrap()["status"], "waitingForJointReady");
    assert_eq!(deduction(&b, e), 5);
    fund(&mut b, 1, true);
    assert!(matches(&b, id, 5));
    assert_eq!(view(&b, queued, false).unwrap()["fundedSompi"], 1);
    assert_eq!(deduction(&b, e), 6);
}

#[test]
fn first_exec_mixed_partials_keep_market_order_across_roll_and_ready_wait() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    let (earlier, later) = (h(70).max(h(71)), h(70).min(h(71)));
    let waiting = h(72);
    plan_opening(&mut b, waiting, h(80), 2300, &mut vec![]).unwrap();
    fund(&mut b, 5, false);
    plan_opening(&mut b, later, h(81), 2300, &mut vec![]).unwrap();
    fund(&mut b, 2, false);
    // Distinct selected blocks can have the same DAA. The older opening
    // receives the last three units before the second proposal transfers.
    on_opening(&mut b, earlier, 0, &mut vec![]).unwrap();
    fund(&mut b, 3, false);
    on_admitted_opening(&mut b, later, 1, h(81), 2159, &mut vec![]).unwrap();
    assert_eq!(entry(&b, earlier).unwrap().capital as u64, 3);
    assert_eq!(entry(&b, later).unwrap().capital as u64, 2);
    assert_eq!(deduction(&b, e), 10);
    for blocked in [false, true] {
        let mut next: Book = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
        if blocked {
            on_admitted_opening(&mut next, waiting, 2, h(80), 2159, &mut vec![]).unwrap();
        }
        roll(&mut next, e + 1);
        fund(&mut next, 2, !blocked);
        assert_eq!(deduction(&next, e + 1), 2);
        assert_eq!(entry(&next, earlier).unwrap().capital as u64, if blocked { 3 } else { 5 });
        assert_eq!(entry(&next, later).unwrap().capital as u64, if blocked { 4 } else { 2 });
        assert_eq!(matches(&next, earlier, 5), !blocked);
        if blocked {
            // The freeze never moves the first opening behind the transfer.
            fund(&mut next, 2, true);
            assert!(matches(&next, earlier, 5));
            assert!(!matches(&next, later, 5));
            assert!(matches(&next, waiting, 5));
        }
    }
}

#[test]
fn first_exec_same_block_orders_empty_and_partly_transferred_listings_by_full_model_id() {
    let mut low = [0x37; 64];
    let a = Hash64::from_bytes(low);
    low[63] += 1;
    let z = Hash64::from_bytes(low);
    for (queued, transfer) in [(a, z), (z, a)] {
        let (_, mut b) = book();
        plan_opening(&mut b, transfer, h(120), 2000, &mut vec![]).unwrap();
        fund(&mut b, 2, false);
        on_admitted_opening(&mut b, transfer, 0, h(120), 1500, &mut vec![]).unwrap();
        on_opening(&mut b, queued, 0, &mut vec![]).unwrap();
        fund(&mut b, 5, true);
        assert!(matches(&b, a, 5));
        assert_eq!(entry(&b, z).unwrap().capital as u64, 2);
        assert!(!matches(&b, z, 5));
    }
}

#[test]
fn first_exec_full_preparation_rechecks_the_earliest_queue_when_a_slot_starts() {
    let (_, mut b) = book();
    let queued = h(94);
    plan_opening(&mut b, h(95), h(105), 2000, &mut vec![]).unwrap();
    fund(&mut b, 4, false);
    on_opening(&mut b, queued, 0, &mut vec![]).unwrap();
    on_admitted_opening(&mut b, h(95), 1, h(105), 1500, &mut vec![]).unwrap();
    for i in 0..6 {
        plan_opening(&mut b, h(110 + i), h(120 + i), 2000, &mut vec![]).unwrap();
    }
    assert!(!plans::has_room(&b));
    fund(&mut b, 3, true);
    assert!(matches(&b, h(95), 5));
    assert_eq!(entry(&b, queued).unwrap().capital as u64, 2);
    assert!(!plans::has_room(&b));
    assert!(plans_match(&b, b.header.allocation.unwrap().index, 1501));
}

#[test]
fn first_exec_batch_expiry_and_consumption_across_epoch_roll_do_not_double_debit() {
    let (p, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    for i in 0..3 {
        plan_opening(&mut b, h(140 + i), h(150 + i), 2160, &mut vec![]).unwrap();
    }
    fund(&mut b, 15, true);
    let id = h(140);
    on_admitted_opening(&mut b, id, 0, h(150), 2159, &mut vec![]).unwrap();
    fund(&mut b, 0, true);
    assert!(matches(&b, id, 5));
    assert_eq!(deduction(&b, e), 15);

    roll(&mut b, e + 1);
    let before = b.clone();
    let mut j = vec![];
    plans::prune(&mut b, 2160, |_, _| true, &mut j).unwrap();
    advance(&mut b, e + 1, 5, 0, true, |_| true, &mut j).unwrap();
    // Two expired proposals from last epoch yield one standby and no credit.
    assert_eq!(b.models[&pool()].capital >> 64, 5);
    assert_eq!(plans::refunded(&b, e + 1), 0);
    assert_eq!(deduction(&b, e + 1), 0);
    assert!(plans_match(&b, e + 1, 2160));
    assert!(matches(&b, id, 5));
    let origin = PalwBudgetOriginV1::Moe2ExecBound { expires_at: 2200, close: h(159), slot: 1 };
    let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
    let reserve = |b: &mut Book, j: &mut Writes| {
        b.reserve_first_exec_v1(&p, crate::constants::MAX_SOMPI, h(160), bond(), id, 2160, ask, origin, j)
    };
    assert_eq!(reserve(&mut b, &mut j), Ok(Some(u64::MAX)));
    assert_eq!(reserve(&mut b, &mut j), Ok(None));
    assert_eq!(entry(&b, id).unwrap().capital, USED);
    assert_eq!(b.claim_row(&h(160)).unwrap().model, Some((id, u64::MAX)));
    on_opening(&mut b, h(170), 1, &mut j).unwrap();
    advance(&mut b, e + 1, 5, 0, true, |_| true, &mut j).unwrap();
    assert!(matches(&b, h(170), 5));
    assert_eq!(b.models[&pool()].capital, 0);

    let after = b.clone();
    for undo in [true, false] {
        for i in 0..j.len() {
            let PalwBudgetWriteV1::Row { table, key, old, new } = &j[if undo { j.len() - i - 1 } else { i }] else { panic!() };
            b.apply_row(*table, key, old, new, undo).unwrap();
        }
        assert_eq!(&b, if undo { &before } else { &after });
    }
}

#[test]
fn first_exec_bulk_openings_use_one_carried_price_and_seven_new_prices_in_order() {
    let (_, mut b) = book();
    let e = b.header.allocation.unwrap().index;
    fund(&mut b, 5, true);
    roll(&mut b, e + 1);
    for i in (0..12).rev() {
        on_opening(&mut b, h(300 + i), i, &mut vec![]).unwrap();
    }
    fund(&mut b, 35, true);
    assert_eq!(deduction(&b, e + 1), 35);
    assert_eq!(b.models[&pool()].capital >> 64, 0);
    for i in 0..12 {
        assert_eq!(matches(&b, h(300 + i), 5), i < 8);
    }
    assert!(plans_match(&b, e + 1, 2160));
}

#[test]
fn first_exec_checkpoint_binds_simultaneous_listings_and_their_gross_transfer() {
    let (_, mut b) = book();
    let epoch = b.header.allocation.unwrap().index;
    let (a, z) = (h(71).min(h(72)), h(71).max(h(72)));
    // Same selected opening, inverse arrival order. Only one full price.
    for id in [z, a] {
        on_opening(&mut b, id, 1, &mut vec![]).unwrap();
    }
    fund(&mut b, 7, true);
    assert!(matches(&b, a, 5));
    assert_eq!(entry(&b, z).unwrap().capital as u64, 2);
    assert!(plans_match(&b, epoch, 1500));

    let valid = b.clone();
    for (id, capital, rank) in [
        (z, (5u128 << 64) | 6, 8),
        (z, (4u128 << 64) | 2, 8),
        (z, (5u128 << 64) | 2, WAIT_READY),
        (a, (5u128 << 64) | 5, epoch + 1),
        (a, (5u128 << 64) | 5, epoch - 2),
    ] {
        let mut wrong = valid.clone();
        let mut r = entry(&wrong, id).unwrap();
        r.capital = capital;
        r.epoch = rank;
        put_row(&mut wrong, key(id), r, &mut vec![]);
        assert!(!plans_match(&wrong, epoch, 1500));
    }

    mark_used(&mut b, a, epoch, &mut vec![]);
    let used = entry(&b, a).unwrap();
    assert!(plans_match(&b, epoch, 1500));
    put_row(&mut b, key(h(73)), used, &mut vec![]);
    assert!(!plans_match(&b, epoch, 1500));

    let (_, mut b) = book();
    plan_opening(&mut b, a, h(81), 2000, &mut vec![]).unwrap();
    fund(&mut b, 5, true);
    reject_plan(&mut b, a, h(81), &mut vec![]).unwrap();
    assert!(plans_match(&b, epoch, 1500));
    assert_eq!(deduction(&b, epoch), 0);
    b.header.allocation.as_mut().unwrap().accrued_sompi = 4;
    assert!(!plans_match(&b, epoch, 1500));
}

#[test]
fn first_exec_returned_direct_income_cannot_fund_another_transfer_without_new_accrual() {
    let (_, mut book) = book();
    let epoch = book.header.allocation.unwrap().index;
    let (a, b, c) = (h(101), h(102), h(103));
    let (pa, pb, pc) = (h(201), h(202), h(203));
    let mut journal = vec![];
    plan_with_limit(&mut book, a, pa, 3000, 2, &mut journal).unwrap();
    book.accrue(4, &mut journal);
    advance_with_limit(&mut book, epoch, 5, 2, 4, false, |_| true, &mut journal).unwrap();
    reject_plan(&mut book, a, pa, &mut journal).unwrap();
    plan_with_limit(&mut book, b, pb, 3000, 2, &mut journal).unwrap();
    assert_eq!((deduction(&book, epoch), plans::refunded(&book, epoch)), (0, 4));
    let before = book.clone();
    journal.clear();
    // The previous four units are ordinary again. Replaying the same
    // increment without accruing it must not consume them a second time.
    assert!(advance_with_limit(&mut book, epoch, 5, 2, 4, true, |_| true, &mut journal).is_err());
    assert!(journal.is_empty());
    assert_eq!(book, before);
    book.accrue(4, &mut journal);
    advance_with_limit(&mut book, epoch, 5, 2, 4, true, |_| true, &mut journal).unwrap();
    reject_plan(&mut book, b, pb, &mut journal).unwrap();
    plan_with_limit(&mut book, c, pc, 3000, 2, &mut journal).unwrap();
    book.accrue(4, &mut journal);
    advance_with_limit(&mut book, epoch, 5, 2, 4, true, |_| true, &mut journal).unwrap();
    // Gross is capped by the configured two prices even after both returns.
    assert_eq!((deduction(&book, epoch), plans::refunded(&book, epoch)), (2, 8));
    assert_eq!(first_lead::ordinary(&book, epoch, 12, false), 10);
    roll(&mut book, epoch + 1);
    book.accrue(3, &mut journal);
    advance_with_limit(&mut book, epoch + 1, 5, 2, 3, true, |_| true, &mut journal).unwrap();
    reject_plan(&mut book, c, pc, &mut journal).unwrap();
    assert_eq!((deduction(&book, epoch + 1), plans::refunded(&book, epoch + 1)), (0, 3));
    assert_eq!(book.models[&pool()].capital >> 64, 2);
    assert!(plans_match(&book, epoch + 1, 2160));
}

#[test]
fn first_exec_opening_and_release_validate_the_whole_direct_balance_before_writing() {
    let (_, mut b) = book();
    let epoch = b.header.allocation.unwrap().index;
    let (a, z) = (h(12).min(h(13)), h(12).max(h(13)));
    let (pa, pz) = (h(22), h(23));
    fund(&mut b, 2, false);
    plan_opening(&mut b, a, pa, 2000, &mut vec![]).unwrap();
    plan_opening(&mut b, z, pz, 2100, &mut vec![]).unwrap();
    fund(&mut b, 5, false);
    assert_eq!(deduction(&b, epoch), 7);
    assert!(plans::match_selected(&b, |id, anchor, due| {
        (id, anchor, due) == (a, pa, 2000) || (id, anchor, due) == (z, pz, 2100)
    }));
    let mut journal = vec![];
    let before = b.clone();
    plan_opening(&mut b, a, h(99), 3000, &mut journal).unwrap();
    assert!(on_admitted_opening(&mut b, h(88), 0, pa, 1500, &mut journal).is_err());
    assert!(on_admitted_opening(&mut b, a, 0, pa, 2000, &mut journal).is_err());
    assert!(journal.is_empty());
    assert_eq!(b, before);

    // Each proposal separately fits four units, but together the two direct
    // contributions require five. Never partially refund the first one.
    b.models.get_mut(&pool()).unwrap().capital = 4;
    let damaged = b.clone();
    assert!(on_admitted_opening(&mut b, a, 0, pa, 1500, &mut journal).is_err());
    assert!(reject_plan(&mut b, a, pa, &mut journal).is_err());
    assert!(plans::prune(&mut b, 2100, |_, _| false, &mut journal).is_err());
    assert!(!plans_match(&b, epoch, 1500));
    assert!(journal.is_empty());
    assert_eq!(b, damaged);
}

#[test]
fn first_exec_configured_slots_preserve_transferred_priority_and_roll_without_redebit() {
    let (_, mut b) = book();
    let epoch = b.header.allocation.unwrap().index;
    let mut j = vec![];
    for (index, amount) in [(0, 5), (1, 2)] {
        let (model, anchor) = (h(40 + index), h(50 + index));
        plan_with_limit(&mut b, model, anchor, 2000, 2, &mut j).unwrap();
        b.accrue(amount, &mut j);
        advance_with_limit(&mut b, epoch, 5, 2, amount, false, |_| true, &mut j).unwrap();
        on_admitted_opening(&mut b, model, index, anchor, 1500, &mut j).unwrap();
    }
    assert!(!plans::has_room_for(&b, 2));
    let mut extra = vec![];
    plan_with_limit(&mut b, h(42), h(52), 2000, 2, &mut extra).unwrap();
    assert!(extra.is_empty());
    on_admitted_opening(&mut b, h(42), 2, h(52), 1500, &mut j).unwrap();
    b.accrue(3, &mut j);
    advance_with_limit(&mut b, epoch, 5, 2, 3, false, |_| true, &mut j).unwrap();
    for id in [h(40), h(41)] {
        assert_eq!(view(&b, id, false).unwrap()["status"], "waitingForJointReady");
    }
    assert_eq!(entry(&b, h(42)).unwrap().capital, QUEUED);
    assert_eq!(deduction(&b, epoch), 10);
    let mut restored: Book = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
    roll(&mut restored, epoch + 1);
    restored.accrue(5, &mut j);
    advance_with_limit(&mut restored, epoch + 1, 5, 2, 5, true, |_| true, &mut j).unwrap();
    assert_eq!(deduction(&restored, epoch + 1), 5);
    assert!(plans::has_room_for(&restored, 2));
    for id in [h(40), h(41), h(42)] {
        assert!(matches(&restored, id, 5));
    }
}
