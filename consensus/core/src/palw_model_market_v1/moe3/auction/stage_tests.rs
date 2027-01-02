use super::*;
use clob::{Clob, Execution, Match, Resting};
use listing::*;
use std::time::Instant;
const RULES: Rules = Rules { lot_atoms: 1, max_tick: 512, max_orders: 64, max_lots: 4096 };
const POOL: MarketAmounts = MarketAmounts {
    real_cash: 2_000_000,
    virtual_cash: 22_000_000,
    seed_floor: 20_000,
    inventory: 1000,
    holders: 5000,
    issued: 6000,
    retired: 0,
};
const POLICY: Policy = Policy { low: 100, high: 385, reference: 255, max_matches: 64 };
fn h(i: u64) -> Hash64 {
    Hash64::from_u64_word(i)
}
fn limit(i: u64, side: Side, tick: u32, lots: u64) -> Limit {
    Limit { owner: h(i), side, tick, lots, max_fee: u64::MAX, expires_ms: 1_000_000 }
}
#[test]
fn every_boundary_jump_restart_and_missing_draw() {
    let a = Clock::new(h(1), h(2), 50).unwrap();
    let b = Clock::new(h(3), h(4), 50 + ROUND_MS).unwrap();
    assert!(a.advance(49, |_| None).is_err());
    let mut c = a;
    for round in 0..ROUNDS {
        let at = 50 + u64::from(round) * ROUND_MS;
        for (offset, expected) in [
            (0, Phase::Open(round)),
            (1, Phase::Open(round)),
            (599999, Phase::Open(round)),
            (600000, Phase::Locked(round)),
            (749999, Phase::Locked(round)),
            (750000, Phase::Locked(round)),
            (884999, Phase::Locked(round)),
            (885000, Phase::Closed(round)),
            (899999, Phase::Closed(round)),
        ] {
            c = c
                .advance(at + offset, |req| {
                    assert_eq!((req.round, req.model, req.listing), (round, h(1), h(2)));
                    Some(req.remaining - 1)
                })
                .unwrap();
            assert_eq!(c.phase(), expected);
            c = borsh::from_slice(&borsh::to_vec(&c).unwrap()).unwrap();
            c.validate().unwrap();
        }
    }
    c = c.advance(50 + SWITCH_MS, |_| panic!()).unwrap();
    assert_eq!(c.phase(), Phase::Continuous);
    assert_eq!(a.advance(50 + SWITCH_MS, |req| Some(req.remaining - 1)).unwrap(), c);
    assert_eq!(c.advance(51 + SWITCH_MS, |_| panic!()).unwrap().phase(), Phase::Continuous);
    assert_eq!(b.advance(50 + SWITCH_MS, |_| None).unwrap().phase(), Phase::Open(39));
    let missing = a.advance(750050, |_| None).unwrap();
    assert!(!missing.admits(0, false));
    assert_eq!(missing.advance(850050, |_| panic!()).unwrap().phase(), Phase::Closed(0));
    assert!(a.advance(750050, |_| Some(10)).is_err());
    for i in 0..10 {
        let end = 750050 + u64::from(i) * SLOT_MS;
        let clock = a.advance(end, |x| Some(u8::from(x.slot != i))).unwrap();
        assert_eq!(clock.cutoff, Some(end - 50));
    }
}

#[test]
fn developer_split_uses_one_seller_carry_across_restore() {
    let mut book = Clob::default();
    let submit = |b: &mut Clob, id: u64, side, lots| {
        b.submit(RULES, Creator::Developer, 4, h(id), limit(id, side, 1, lots), 20, 0, 1, |_| true).unwrap()
    };
    assert!(submit(&mut book, 1, Side::Sell, 2).fills.is_empty());
    for (id, share, proceeds) in [(2, 1, 91), (3, 2, 90)] {
        let result = submit(&mut book, id, Side::Buy, 1);
        assert_eq!(result.fills.len(), 1);
        let f = &result.fills[0];
        assert_eq!((f.paid, f.burn, f.creator, f.proceeds), (100, 8, share, proceeds));
        book = Clob::restore(RULES, Creator::Developer, book.last(), book.orders().iter().map(|(&id, &r)| (id, r))).unwrap();
    }
    assert!(book.orders().is_empty());
}

#[test]
fn capped_fifo_prevents_self_trade_and_keeps_partial_priority() {
    let mut b = Clob::default();
    let apply =
        |b: &mut Clob, id: u64, order: Limit, cap: u32| b.submit(RULES, Creator::Registered, cap, h(id), order, 20, 0, 1, |_| true);
    for (id, owner, k, n) in [(10, 1, 100, 3), (2, 2, 100, 1), (3, 3, 99, 2), (4, 4, 101, 5)] {
        apply(&mut b, id, limit(owner, Side::Sell, k, n), 4).unwrap();
    }
    let prev = b.clone();
    assert!(apply(&mut b, 20, limit(5, Side::Buy, 101, 7), 2).is_err());
    assert!(b.cancel(h(10), h(2)).is_err());
    assert_eq!(b, prev);
    let t = apply(&mut b, 20, limit(5, Side::Buy, 101, 3), 4).unwrap();
    assert_eq!(t.fills.iter().map(|f| f.maker).collect::<Vec<_>>(), [h(3), h(10)]);
    assert_eq!(t.released.sompi, 500);
    b = Clob::restore(RULES, Creator::Registered, b.last(), b.orders().iter().map(|(&id, &r)| (id, r))).unwrap();
    let t = apply(&mut b, 21, limit(2, Side::Buy, 101, 4), 4).unwrap();
    assert!(t.self_cancel);
    assert_eq!(t.fills.len(), 1);
    assert_eq!(t.fills[0].maker, h(10));
    assert_eq!(t.released.sompi, 20400);
    assert_eq!(b.orders()[&h(2)].left, 1);
    assert!(b.expire(20, 20).is_empty());
    assert_eq!(b.expire(21, 21).len(), 2);
    assert_eq!(b.best(), (None, None));
}

// Independent linear scan. No price map or cached depth, recompute the
// best crossing on every fill and evaluate both fee floors directly.
#[derive(Default)]
pub(super) struct Linear {
    pub(super) rows: BTreeMap<Hash64, Resting>,
    rank: u64,
}
impl Linear {
    pub(super) fn submit(&mut self, key: Hash64, o: Limit) -> Execution {
        // Both arms admit only valid funded instructions. The sequential
        // oracle still computes prices and fee floors independently.
        o.checked(RULES, Creator::Registered).unwrap();
        assert!(!self.rows.contains_key(&key));
        self.rank += 1;
        let mut order = Resting { order: o, deadline: 20, priority: self.rank, left: o.lots, gross: 0 };
        let mut result = Execution { fills: vec![], released: Assets::default(), self_cancel: false, residual: None };
        let buy = o.side == Side::Buy;
        while order.left > 0 {
            let best = self
                .rows
                .iter()
                .filter(|(_, r)| r.order.side != o.side && if buy { r.order.tick <= o.tick } else { r.order.tick >= o.tick })
                .min_by_key(|(_, r)| (if buy { r.order.tick } else { u32::MAX - r.order.tick }, r.priority));
            let Some((&maker, &mut_copy)) = best else { break };
            let mut other = mut_copy;
            if other.order.owner == o.owner {
                result.self_cancel = true;
                if buy {
                    result.released.sompi += order.left * u64::from(o.tick) * 100;
                } else {
                    result.released.atoms = u128::from(order.left);
                }
                break;
            }
            let lots = order.left.min(other.left);
            let tick = other.order.tick;
            let value = lots * u64::from(tick);
            let paid = 100 * value;
            let gross = 95 * value;
            let (bid, ask) = if buy { (&mut order, &mut other) } else { (&mut other, &mut order) };
            let burn = 5 * value + (ask.gross + gross) / 20 - ask.gross / 20;
            let creator = 0;
            let proceeds = paid - burn - creator;
            result.fills.push(Match {
                maker,
                buyer: bid.order.owner,
                seller: ask.order.owner,
                tick,
                lots,
                paid,
                proceeds,
                burn,
                creator,
            });
            if buy {
                result.released.sompi += u64::from(o.tick - tick) * 100 * lots;
            }
            ask.gross += gross;
            bid.gross += paid;
            other.left -= lots;
            order.left -= lots;
            if other.left == 0 {
                self.rows.remove(&maker);
            } else {
                self.rows.insert(maker, other);
            }
        }
        if !result.self_cancel && order.left > 0 {
            self.rows.insert(key, order);
            result.residual = Some(order);
        }
        result
    }
}

#[test]
fn same_inputs_banded_auctions_and_sequential_clob() {
    let creator = Creator::Registered;
    let mut timings: [Vec<u128>; 4] = Default::default();
    let mut fills = 0;
    let mut orders = 0;
    let mut prevented = 0;
    for round in 0..120 {
        let input = reference::history(round, 1);
        let clock = Clock::new(h(1), h(2), 0).unwrap().advance((round % 40) * ROUND_MS, |_| None).unwrap();
        let mut book = Book::listing(clock, RULES).unwrap();
        let end = clock.elapsed() + ROUND_MS;
        for &(_, id, mut order, cancel) in &input {
            order.expires_ms = end;
            let accepted = book.submit_listing(clock, POLICY, id, order, creator);
            assert_eq!(accepted.is_ok(), (POLICY.low..=POLICY.high).contains(&order.tick));
            if accepted.is_ok() && cancel {
                book.cancel_listing(clock, id, order.owner).unwrap();
            }
        }
        let next = clock.advance(end, |_| None).unwrap();
        let t = Instant::now();
        let grid = book.reference_band(end, POOL, creator, |_, _| true, ROUND_MS, POLICY.low, POLICY.high).unwrap();
        timings[0].push(t.elapsed().as_nanos());
        let t = Instant::now();
        let fast = book.clear_listing(next, POLICY, POOL, creator, |_, _| true).unwrap();
        timings[1].push(t.elapsed().as_nanos());
        assert_eq!(grid, fast);
        assert_eq!(book.indication(POLICY, POOL, creator).unwrap(), (fast.tick, fast.matched + fast.pool_lots));
        let mut b = Clob::default();
        let mut linear = Linear::default();
        let mut list: Vec<_> = input
            .iter()
            .map(|&(_, id, mut o, _)| {
                if round % 9 == 0 {
                    o.owner = h(1);
                }
                (id, o)
            })
            .collect();
        // Same list for the independent scan and price-indexed book.
        if round % 3 == 0 {
            list.reverse();
        }
        let t = Instant::now();
        let expected: Vec<_> = list.iter().map(|&(id, o)| linear.submit(id, o)).collect();
        timings[2].push(t.elapsed().as_nanos());
        let t = Instant::now();
        let actual: Vec<_> = list.iter().map(|&(id, o)| b.submit(RULES, creator, 64, id, o, 20, 0, 0, |_| true).unwrap()).collect();
        timings[3].push(t.elapsed().as_nanos());
        assert_eq!(actual, expected);
        assert_eq!(b.orders(), &linear.rows);
        let mut levels = BTreeMap::new();
        for r in linear.rows.values() {
            *levels.entry((r.order.side == Side::Buy, r.order.tick)).or_insert(0u64) += r.left;
        }
        assert_eq!(b.levels(), &levels);
        orders += actual.len();
        fills += actual.iter().map(|x| x.fills.len()).sum::<usize>();
        prevented += actual.iter().filter(|x| x.self_cancel).count();
    }
    let metrics = timings.map(|mut values| {
        values.sort_unstable();
        (values[113], values[118], values.iter().sum::<u128>())
    });
    println!("LISTING_CLOB orders={orders} trades={fills} self_stop={prevented} p95_p99_total_ns={metrics:?}");
}

#[test]
fn controls_compare_same_arrivals_thin_depth_and_visibility() {
    // Deterministic fixtures exercise each possible closing slot equally.
    // The provider below is a test double, never a production randomness input.
    let mut totals = [[0u64; 10]; 3];
    for round in 0..120u64 {
        let market = h(1);
        let t0 = (round % 40) * ROUND_MS;
        let clock = Clock::new(market, h(2), 0).unwrap().advance(t0, |_| None).unwrap();
        let input = reference::history(round, 1);
        let draw = |b: Boundary| Some(u8::from(u64::from(b.slot) != round % 10));
        let mut books: [Book; 3] = std::array::from_fn(|_| Book::listing(clock, RULES).unwrap());
        let mut c = clock;
        for (i, &(_, id, mut order, cancel)) in input.iter().enumerate() {
            // Include a burst over the last 150s and single-sided histories.
            if round % 11 == 0 && order.side == Side::Buy {
                continue;
            }
            order.expires_ms = t0 + ROUND_MS;
            let now = t0 + if i < 32 { i as u64 * 23000 } else { 750000 + (i as u64 - 32) * 4800 };
            c = c.advance(now, draw).unwrap();
            for (arm, book) in books.iter_mut().enumerate() {
                let accepted = if arm == 0 {
                    book.admit_timed(now, id, order, Creator::Registered, ROUND_MS)
                } else {
                    book.submit_listing(
                        c,
                        if arm == 1 { Policy { low: 1, high: 512, ..POLICY } } else { POLICY },
                        id,
                        order,
                        Creator::Registered,
                    )
                };
                if accepted.is_err() {
                    continue;
                }
                totals[arm][0] += 1;
                if now >= t0 + RANDOM_MS {
                    totals[arm][1] += 1;
                }
                if cancel {
                    let result = if arm == 0 { book.cancel_owner(id, order.owner) } else { book.cancel_listing(c, id, order.owner) };
                    if result.is_ok() {
                        totals[arm][2] += 1;
                    }
                }
            }
        }
        let end = t0 + ROUND_MS;
        let final_clock = c.advance(end, draw).unwrap();
        for (arm, book) in books.iter().enumerate() {
            let policy = if arm == 2 { POLICY } else { Policy { low: 1, high: 512, ..POLICY } };
            let close = book.clear_listing(final_clock, policy, POOL, Creator::Registered, |_, _| true).unwrap();
            assert_eq!(
                close,
                book.reference_band(end, POOL, Creator::Registered, |_, _| true, ROUND_MS, policy.low, policy.high).unwrap()
            );
            totals[arm][3] += close.matched;
            totals[arm][4] += close.pool_lots;
            totals[arm][5] += u64::from(close.matched != 0);
            totals[arm][6] += u64::from(close.tick.is_none());
            totals[arm][7] += book.orders().values().map(|v| v.lots).sum::<u64>();
            totals[arm][8] += close.fills.values().map(|v| v.lots).sum::<u64>();
            totals[arm][9] += if arm == 0 { ROUND_MS } else { c.cutoff.unwrap() - t0 };
            assert_eq!(close.matched * 2 + close.pool_lots, close.fills.values().map(|v| v.lots).sum::<u64>());
        }
    }
    assert!(totals[0][0] > totals[1][0] && totals[1][0] > totals[2][0]);
    assert_eq!(totals[1][9], 120 * 817500);
    // No counterparty during continuous trading. Do not sell to the pool.
    let mut book = Clob::default();
    let sale = limit(4, Side::Sell, 1, 30);
    let out = book.submit(RULES, Creator::Registered, 64, h(17), sale, 12, 0, 9, |_| true).unwrap();
    assert!(out.fills.is_empty());
    assert_eq!(out.residual.unwrap().held(RULES).unwrap().atoms, 30);
    assert_eq!(book.expire(0, 13)[0].1.held(RULES).unwrap().atoms, 30);
    println!("LISTING_CONTROLS accepted late cancelled crossed pool both empty offered filled intake_ms {totals:?}");
}

#[test]
fn full_book_bulk_restore_matches_incremental_fifo_and_releases() {
    let mut live = Clob::default();
    for i in 1..=64 {
        let offset = (i % 4) as u32;
        let (side, tick) = if i % 2 == 0 { (Side::Buy, 200 - offset) } else { (Side::Sell, 300 + offset) };
        live.submit(RULES, Creator::Registered, 64, h(i), limit(i, side, tick, 2), 30, 0, 1, |_| true).unwrap();
    }
    let mut rows: Vec<_> = live.orders().iter().rev().map(|(&id, &r)| (id, r)).collect();
    rows.rotate_left(19);
    let mut restored = Clob::restore(RULES, Creator::Registered, live.last(), rows.iter().copied()).unwrap();
    assert_eq!(live, restored);
    let priority = rows[0].1.priority;
    rows[1].1.priority = priority;
    assert!(Clob::restore(RULES, Creator::Registered, live.last(), rows).is_err());
    for i in [1, 4, 29, 62] {
        assert_eq!(live.cancel(h(i), h(i)).unwrap(), restored.cancel(h(i), h(i)).unwrap());
    }
    for (id, side, tick) in [(65, Side::Buy, 310), (66, Side::Sell, 190)] {
        let cross =
            |b: &mut Clob| b.submit(RULES, Creator::Registered, 64, h(id), limit(id, side, tick, 37), 30, 0, 1, |_| true).unwrap();
        assert_eq!(cross(&mut live), cross(&mut restored));
        assert_eq!(live, restored);
    }
    assert_eq!(live.expire(20, 31), restored.expire(20, 31));
    assert_eq!(live, restored);
}

#[test]
fn depth_after_partial_fills_restore_rejection_and_expiry_matches_both_fee_contracts() {
    for creator in [Creator::Registered, Creator::LegacyRegistered, Creator::Genesis] {
        let mut book = Clob::default();
        let submit = |b: &mut Clob, id: u64, side, lots| {
            b.submit(RULES, creator, 64, h(id), limit(id, side, 1, lots), 20, 0, 1, |_| true).unwrap()
        };
        submit(&mut book, 1, Side::Sell, 5);
        submit(&mut book, 2, Side::Sell, 2);
        let cold = book.clone();
        assert_eq!(book.levels(), &BTreeMap::from([((false, 1), 7)]));
        assert_eq!(book, cold);
        assert!(book.cancel(h(2), h(1)).is_err());
        assert_eq!(book.levels()[&(false, 1)], 7);

        let mut paid = 0;
        let mut proceeds = 0;
        let mut burn = 0;
        let mut registrant = 0;
        for n in 1..=5 {
            let out = submit(&mut book, 10 + n, Side::Buy, 1);
            assert_eq!(out.fills.len(), 1);
            let fill = &out.fills[0];
            assert_eq!(fill.maker, h(1));
            paid += fill.paid;
            proceeds += fill.proceeds;
            burn += fill.burn;
            registrant += fill.creator;
            let buyer = creator.fees(n * 100);
            let seller = creator.fees(buyer.net);
            assert_eq!((paid, proceeds), (buyer.gross, seller.net));
            assert_eq!((burn, registrant), (buyer.burn + seller.burn, buyer.registrant + seller.registrant));
            assert_eq!(book.levels(), &BTreeMap::from([((false, 1), 7 - n)]));
            let restored = Clob::restore(RULES, creator, book.last(), book.orders().iter().map(|(&k, &r)| (k, r))).unwrap();
            assert_eq!(book, restored);
            assert_eq!(book.levels(), restored.levels());
        }
        book.cancel(h(2), h(2)).unwrap();
        assert!(book.levels().is_empty());
        submit(&mut book, 21, Side::Buy, 5);
        assert_eq!(book.levels()[&(true, 1)], 5);
        for n in 1..=3 {
            let out = submit(&mut book, 21 + n, Side::Sell, 1);
            let fill = &out.fills[0];
            let bid = creator.fees(100);
            let ask = creator.fees(bid.net);
            assert_eq!((fill.burn, fill.creator, fill.proceeds), (bid.burn + ask.burn, bid.registrant + ask.registrant, ask.net));
            assert_eq!(book.levels()[&(true, 1)], 5 - n);
        }
        assert_eq!(book.expire(0, 21).len(), 1);
        assert!(book.levels().is_empty());
    }
}

#[test]
fn noncrossing_orders_match_preview_limits_and_restore_on_both_sides() {
    let creator = Creator::Registered;
    let rules = Rules { max_orders: 4, max_lots: 6, ..RULES };
    let mut b = Clob::default();
    let submit = |b: &mut Clob, id: u64, order: Limit| {
        let expected = b.projected_len(rules, creator, 4, order, 20, 0, 1);
        let actual = b.submit(rules, creator, 4, h(id), order, 20, 0, 1, |_| true);
        assert_eq!(expected.as_ref().copied(), actual.as_ref().map(|_| b.orders().len()));
        actual
    };
    let bid = limit(1, Side::Buy, 5, 1);
    assert!(b.submit(rules, creator, 4, h(1), bid, 20, 0, 1, |_| false).is_err());
    assert!(b.submit(rules, creator, 4, h(1), bid, 20, 0, 21, |_| true).is_err());
    assert!(submit(&mut b, 1, Limit { max_fee: 0, ..bid }).is_err());
    assert_eq!(b, Clob::default());
    for (id, side) in [(9, Side::Buy), (8, Side::Sell), (7, Side::Buy), (6, Side::Sell)] {
        let tick = if side == Side::Buy { 5 } else { 6 };
        let lots = if id > 7 { 2 } else { 1 };
        let o = limit(id, side, tick, lots);
        // Populate the depth view before every insertion.
        assert_eq!(b.levels().values().sum::<u64>(), b.orders().values().map(|r| r.left).sum::<u64>());
        if id == 6 {
            let before = b.clone();
            assert!(submit(&mut b, id, Limit { lots: 2, ..o }).is_err()); // one free slot, insufficient volume
            assert_eq!(b, before);
        }
        let out = submit(&mut b, id, o).unwrap();
        assert!(out.fills.is_empty());
        assert_eq!(out.released, Assets::default());
        assert_eq!(out.residual, Some(b.orders()[&h(id)]));
        let before = b.clone();
        assert!(b.submit(rules, creator, 4, h(id), o, 20, 0, 1, |_| panic!("duplicate reached eligibility")).is_err());
        assert_eq!(b, before);
    }
    assert_eq!(b.best(), (Some(5), Some(6)));
    assert_eq!(b.levels(), &BTreeMap::from([((true, 5), 3), ((false, 6), 3)]));
    let mut rows: Vec<_> = b.orders().iter().map(|(&id, &r)| (id, r)).collect();
    assert_eq!(Clob::restore(rules, creator, b.last(), rows.iter().copied()).unwrap(), b);
    rows[0].0 = rows[1].0;
    assert!(Clob::restore(rules, creator, b.last(), rows).is_err());
    // Matching at the exact boundary frees capacity and preserves FIFO
    // even though IDs are in reverse priority order.
    for (id, side, tick, first, second) in [(10, Side::Sell, 5, 9, 7), (11, Side::Buy, 6, 8, 6)] {
        let out = submit(&mut b, id, limit(id, side, tick, 3)).unwrap();
        assert_eq!(out.fills.iter().map(|f| f.maker).collect::<Vec<_>>(), [h(first), h(second)]);
    }
    assert!(b.orders().is_empty());
    assert!(b.levels().is_empty());
}


#[test]
fn abandoned_taker_plans_leave_fifo_volume_and_depth_unchanged() {
    for rate in [Creator::Genesis, Creator::LegacyRegistered] {
        let mut book = Clob::default();
        for id in [9, 3] {
            book.submit(RULES, rate, 4, h(id), limit(id, Side::Sell, 60, 3), 10, 0, 1, |_| true).unwrap();
        }
        let depth = book.levels().clone();
        let initial = book.clone();
        // Non-crossing, partial maker, exact maker, multiple makers and residual.
        for (tick, lots, live) in [(59, 2, 3), (60, 1, 2), (60, 3, 1), (70, 4, 1), (70, 6, 0), (70, 7, 1)] {
            let order = limit(11, Side::Buy, tick, lots);
            let expected = book.projected_len(RULES, rate, 4, order, 10, 0, 1).unwrap();
            let plan = book.stage(RULES, rate, 4, h(20), order, 10, 0, 1, |_| true).unwrap();
            assert_eq!((plan.projected_len(), plan.priority()), (live, 3));
            assert_eq!(expected, live);
            drop(plan);
            assert_eq!(book, initial);
            assert_eq!(book.levels(), &depth);
        }
        let self_order = limit(3, Side::Buy, 70, 4);
        let refused = book.stage(RULES, rate, 4, h(21), self_order, 10, 0, 1, |_| true).unwrap();
        assert!(refused.execution().self_cancel);
        assert_eq!(refused.projected_len(), 1);
        drop(refused);
        assert_eq!(book, initial);
        let committed = book.stage(RULES, rate, 4, h(21), self_order, 10, 0, 1, |_| true).unwrap().commit();
        assert_eq!(committed.fills.len(), 1);
        assert_eq!(committed.fills[0].maker, h(9));
        assert_eq!(book.last(), 3);
        assert_eq!(book.orders()[&h(3)].priority, 2);
        assert_eq!(book.levels(), &BTreeMap::from([((false, 60), 3)]));
    }
}

#[test]
fn global_cap_can_refuse_only_the_increment_and_accept_a_slot_replacement() {
    let rules = Rules { max_orders: 2, ..RULES };
    let mut book = Clob::default();
    book.submit(rules, Creator::Genesis, 2, h(1), limit(1, Side::Sell, 2, 3), 7, 0, 1, |_| true).unwrap();
    // The other market holds the last global slot.
    let post = book.stage(rules, Creator::Genesis, 2, h(2), limit(2, Side::Buy, 1, 1), 7, 0, 1, |_| true).unwrap();
    assert!(post.projected_len() + 1 > rules.max_orders as usize);
    drop(post);
    let trade = book.stage(rules, Creator::Genesis, 2, h(3), limit(2, Side::Buy, 3, 4), 7, 0, 1, |_| true).unwrap();
    assert_eq!(trade.projected_len() + 1, rules.max_orders as usize);
    let result = trade.commit();
    assert_eq!(result.residual.unwrap().left, 1);
    assert_eq!(book.last(), 2);
    assert_eq!(book.best(), (Some(3), None));
}

#[test]
fn bulk_expiry_matches_serial_release_order_and_keeps_inclusive_endpoints() {
    let mut book = Clob::default();
    for i in (1..=64u64).rev() {
        let (side, price) = if i % 2 == 0 { (Side::Buy, 10) } else { (Side::Sell, 11) };
        let order = Limit { expires_ms: 100 + (i % 3), ..limit(i, side, price, 2) };
        book.submit(RULES, Creator::Genesis, 64, h(i), order, 10 + (i % 5), 1, 1, |_| true).unwrap();
    }
    let mut serial = book.clone();
    for (ms, daa) in [(100, 10), (101, 11), (101, 14), (103, 14)] {
        let expected: Vec<_> = serial.orders().iter()
            .filter(|(_, row)| row.deadline < daa || row.order.expires_ms < ms)
            .map(|(&id, &row)| (id, row)).collect();
        for (id, row) in &expected {
            assert_eq!(serial.cancel(*id, row.order.owner).unwrap(), *row);
        }
        let _ = book.levels();
        assert_eq!(book.expire(ms, daa), expected);
        assert_eq!(book, serial);
        assert_eq!(book.levels(), serial.levels());
    }
}
