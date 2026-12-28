use super::*;
use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_state_v2::moe3_order::fixture_market_stage};
use misaka_palw_kernel::rows::LedgerScalarsV1;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

#[test]
fn signed_listing_period_never_aliases_an_older_market() {
    for internal in (ROUND_BASE..ROUND_BASE + 40).chain([CONTINUOUS]) {
        let signed = signed_period(true, internal).unwrap();
        assert!(period_v7(signed));
        assert_eq!(internal_period(false, signed), None);
        assert_eq!(internal_period(true, internal), None);
        assert_eq!(internal_period(true, signed), Some(internal));
        assert_eq!(signed_period(false, internal), Some(internal));
    }
    assert_eq!(internal_period(true, MARKET_1_ROUND_BASE + 40), None);
    assert_eq!(internal_period(false, ROUND_BASE + 40), None);
}

#[test]
fn listing_draw_uses_the_first_unbiased_little_endian_word_and_exact_domain() {
    assert_eq!(reduce([255; 32], 10), None);
    assert_eq!(reduce([255; 32], 8), Some(7));
    let mut bytes = [255; 32];
    bytes[16..24].copy_from_slice(&13u64.to_le_bytes());
    assert_eq!(reduce(bytes, 10), Some(3));
    let terms = (h(1), h(2), h(3));
    let serial = 0x4142434445464748u64;
    for i in 0..9u8 {
        let mut outcomes = BTreeSet::new();
        for j in 0..=255u8 {
            let seed = [j; 32];
            let mut raw = b"MISAKA/T13-MARKET-1/close".to_vec();
            raw.extend_from_slice(h(2).as_byte_slice());
            raw.extend_from_slice(h(1).as_byte_slice());
            raw.push(1);
            raw.extend_from_slice(h(4).as_byte_slice());
            raw.extend_from_slice(h(5).as_byte_slice());
            raw.extend_from_slice(&[39, i]);
            raw.extend_from_slice(&serial.to_le_bytes());
            raw.extend_from_slice(&seed);
            let expected = match reduce(Sha256::digest(raw).into(), 10 - i) {
                Some(0) => DRAW,
                Some(_) => CONTINUE,
                None => REJECTED,
            };
            assert_eq!(draw(terms, h(4), h(5), 39, i, (serial, seed)).unwrap(), expected);
            outcomes.insert(expected);
        }
        assert!(outcomes.contains(&DRAW) && outcomes.contains(&CONTINUE));
    }
    assert!(draw(terms, h(4), h(5), 39, 9, (serial, [1; 32])).is_err());
}

#[test]
fn release_requires_later_selected_position_and_excludes_the_right_endpoint() {
    let terms = (h(1), h(2), h(3));
    let a = Allocation { listing: h(5), start: 120, assigned: (h(5), 7, 120), ids: Some(std::array::from_fn(|n| h(50 + n as u64))) };
    for i in 0..9u8 {
        let t = at(a.start, i).unwrap();
        let e = Event { frozen: (h(6), 10, t), input: h(9), decided: None, proof: None, outcome: WAIT };
        let valid = |e, now| restore::verify_event(terms, h(4), 0, i, a, e, now).is_ok();
        assert!(!valid(Event { frozen: (h(6), 10, t - 1), ..e }, t));
        assert!(valid(e, t) && valid(e, t + 1) && valid(e, t + 14999));
        assert!(!valid(e, t + 15000));
        let late = (h(7), 11, t + 15000);
        assert!(valid(Event { decided: Some(late), outcome: TIMEOUT, ..e }, late.2));
        assert!(valid(Event { frozen: late, decided: Some(late), outcome: SKIPPED, ..e }, late.2));
        assert!(valid(Event { decided: Some((h(7), 11, t)), outcome: CONFLICT, ..e }, t));
        for outcome in [DRAW, CONTINUE] {
            let proof = (0..=255u8).map(|x| (81, [x; 32])).find(|&q| draw(terms, h(4), h(5), 0, i, q).unwrap() == outcome).unwrap();
            let decided = Event { outcome, proof: Some(proof), decided: Some((h(7), 11, t)), ..e };
            assert!(valid(decided, t));
            assert!(valid(Event { decided: Some((h(7), 11, t + 14999)), ..decided }, t + 14999));
            assert!(!valid(Event { decided: Some(late), ..decided }, late.2));
            assert!(!valid(Event { decided: Some((h(7), 10, t)), ..decided }, t));
            assert!(!valid(Event { decided: Some((h(6), 11, t)), ..decided }, t));
            assert!(!valid(Event { outcome: WAIT, ..decided }, t));
        }
    }
    let last = (h(8), 28, a.start + 885000);
    let e = Event { frozen: last, input: h(9), decided: Some(last), proof: None, outcome: LAST };
    assert!(restore::verify_event(terms, h(4), 0, 9, a, e, last.2).is_ok());
    assert!(restore::verify_event(terms, h(4), 0, 9, a, Event { proof: Some((1, [0; 32])), ..e }, last.2).is_err());
}

#[test]
fn two_unassigned_markets_freeze_once_and_reopen_all_forty_rounds_before_clob() {
    let mut stage = fixture_market_stage();
    stage.schedule.schedule_partition.0[5] = u64::MAX / 2;
    stage.schedule.max_reservation_changes = 36;
    let p = stage.market.unwrap().book;
    let terms = (h(1), h(2), crate::palw_tx_profile::TxProfile::market_1_book_id(h(1), h(2), &p));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let mut initial = PalwChainStateV2::genesis();
    initial.kernel_route = Some(Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 20, burned: 0 }));
    let extras = PalwTransitionExtrasV1 {
        batch_auction: Some(p),
        exec_schedule_policy: Some(stage.schedule),
        t13_market_1: Some(terms),
        ..Default::default()
    };
    let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    let ctx = |n| PalwBlockContextV2 { block: h(200 + n), daa_score: 20, blue_score: n, subsidy: 0 };
    activate(&mut b, p, true).unwrap();
    for model in [h(10), h(11)] {
        let mut clock = Listing::new(model, ctx(1).block, 0).unwrap();
        open(&mut b, &ctx(1), 17, clock).unwrap();
        assert!(open(&mut b, &ctx(1), 17, clock).is_err());
        for n in 0..40u8 {
            let start = u64::from(n) * ROUND_MS;
            assert_eq!(allocation(db(&b.state).unwrap(), model, n).unwrap().ids, None);
            for (step, offset) in
                [599999, 600000, 600001, 749999, 750000, 750001, 884999, 885000, 885001, 899999, 900000].into_iter().enumerate()
            {
                let point = ctx(2 + u64::from(n) * 12 + step as u64);
                clock = advance(&mut b, &point, p, 17, clock, start + offset).unwrap();
                assert_eq!(clock.admits(n, true), offset < 600000);
                assert_eq!(clock.admits(n, false), offset < 750000);
                if offset >= 750000 {
                    let e = event(db(&b.state).unwrap(), model, n, 0).unwrap();
                    assert_eq!(e.outcome, UNASSIGNED);
                    assert_eq!(e.frozen.2, 17 + start + 750000);
                }
            }
            assert_eq!(clock.settled, n + 1);
        }
        assert_eq!(slot(clock), CONTINUOUS);
        assert_eq!(advance(&mut b, &ctx(500), p, 17, clock, 40 * ROUND_MS + 1).unwrap().phase(), Phase::Continuous);
        assert!(allocation(db(&b.state).unwrap(), model, 40).is_err());
        assert_eq!(entries(db(&b.state).unwrap(), EVENT).filter(|(k, _)| k.starts_with(model.as_byte_slice())).count(), 40);
    }
    assert_eq!(entries(db(&b.state).unwrap(), ROUND).count(), 80);
    assert!(advance(&mut b, &ctx(2), p, 17, Listing::new(h(99), ctx(1).block, 0).unwrap(), 750000).is_err());
}

#[test]
fn simultaneous_selected_clock_jump_restores_both_books_and_detects_missing_history() {
    use crate::palw_model_market_v1::moe3::{MarketAmounts, auction::listing::SWITCH_MS};
    let mut stage = fixture_market_stage();
    stage.schedule.schedule_partition.0[5] = u64::MAX / 2;
    stage.schedule.max_reservation_changes = 36;
    let p = Profile { max_step_ms: SWITCH_MS, ..stage.market.unwrap().book };
    let terms = (h(1), h(2), crate::palw_tx_profile::TxProfile::market_1_book_id(h(1), h(2), &p));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let mut initial = PalwChainStateV2::genesis();
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: p.activation_daa, burned: 0 });
    let m = MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
    for model in [h(10), h(11)] {
        r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&m).unwrap());
    }
    initial.kernel_route = Some(r);
    let extras = PalwTransitionExtrasV1 {
        batch_auction: Some(p),
        moe3_burn_only: true,
        exec_schedule_policy: Some(stage.schedule),
        t13_market_1: Some(terms),
        ..Default::default()
    };
    let ctx = |n| PalwBlockContextV2 { block: h(300 + n), daa_score: p.activation_daa, blue_score: n, subsidy: 0 };
    let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    for model in [h(10), h(11)] {
        super::super::opened(&mut b, &ctx(1), model).unwrap();
    }
    advance_at(&mut b, &ctx(1), p, 100).unwrap();
    for (step, elapsed) in [599999, 600000, 750000, SWITCH_MS - 1, SWITCH_MS, SWITCH_MS + 1].into_iter().enumerate() {
        let mut next = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        advance_at(&mut next, &ctx(step as u64 + 2), p, 100 + elapsed).unwrap();
        let r = db(&next.state).unwrap();
        let time = Some((100, 100 + elapsed, p));
        snapshot(r, time).unwrap();
        supply::snapshot(r).unwrap();
        pricing::snapshot(r, time).unwrap();
        for model in [h(10), h(11)] {
            let (period, now, intake, cancel) = next.state.market_phase(model).unwrap().unwrap();
            assert_eq!(now, elapsed);
            if elapsed >= SWITCH_MS {
                assert_eq!((period, intake, cancel), (MARKET_1_CONTINUOUS, true, true));
            } else {
                assert_eq!(period, MARKET_1_ROUND_BASE + elapsed / ROUND_MS);
                assert_eq!((intake, cancel), (elapsed % ROUND_MS < 750000, elapsed % ROUND_MS < 600000));
            }
        }
        b = next;
    }
    let r = b.state.kernel_route.as_mut().unwrap();
    let time = Some((100, 101 + SWITCH_MS, p));
    assert_eq!(entries(r, RUN).count(), 2);
    assert_eq!(entries(r, ACTIVE).count(), 0);
    assert_eq!(entries(r, EVENT).count(), 80);
    let k = (TABLE, coordinate(EVENT, h(10), 18, Some(0)));
    let saved = r.aux.remove(&k).unwrap();
    assert!(snapshot(r, time).is_err());
    r.aux.insert(k, saved);
    snapshot(r, time).unwrap();
    assert!(check_contract(r, None).is_err());
    assert!(check_contract(r, Some((terms.0, h(777), terms.2))).is_err());
}

#[test]
fn only_explicit_zero_cut_queues_the_original_genesis_pool_once() {
    let (model, artifact, genesis) = (h(10), h(11), h(2));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let base = fixture_market_stage().market.unwrap().book;
    for (cut, queued, declared, accepted) in
        [(0, false, artifact, true), (0, true, artifact, true), (0, false, h(99), false), (1, false, artifact, true)]
    {
        let p = Profile { activation_daa: cut, ..base };
        let mut initial = PalwChainStateV2::genesis();
        let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: cut, burned: 0 });
        let active = crate::palw_state_v2::moe3_migration::ACTIVE;
        r.aux.insert((TABLE, index(active, model)), borsh::to_vec(&genesis).unwrap());
        r.aux.insert((TABLE, key(b'z', model.as_byte_slice())), borsh::to_vec(&artifact).unwrap());
        if queued {
            r.aux.insert((TABLE, index(NEW, model)), borsh::to_vec(&genesis).unwrap());
        }
        initial.kernel_route = Some(r);
        let book = crate::palw_tx_profile::TxProfile::market_1_book_id(h(1), genesis, &p);
        let extras = PalwTransitionExtrasV1 {
            batch_auction: Some(p),
            t13_market_1: Some((h(1), genesis, book)),
            autonomous_genesis_models: Some(std::sync::Arc::new(vec![(model, declared)])),
            ..Default::default()
        };
        let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
        assert_eq!(activate(&mut b, p, true).is_ok(), accepted);
        if accepted {
            let r = db(&b.state).unwrap();
            assert_eq!(entries(r, NEW).count(), usize::from(cut == 0));
            assert_eq!(read::<Hash64>(r, NEW, model).unwrap(), (cut == 0).then_some(genesis));
            assert!(activate(&mut b, p, true).is_err());
        }
    }
}
