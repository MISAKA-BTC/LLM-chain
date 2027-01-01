use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_model_market_v1::moe3::{MarketAmounts, auction::listing::SWITCH_MS};
use misaka_palw_kernel::rows::LedgerScalarsV1;

// Metering-only fixture. Keep the encoded clock keys private to the venue.
pub(in crate::palw_state_v2::moe3_order) fn metering_tip(model: Hash64, p: Profile, elapsed: u64, owner: Hash64) -> PalwChainStateV2 {
    let h = Hash64::from_u64_word;
    let mut selected = PalwChainStateV2::genesis();
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 20, burned: 0 });
    let clock = Listing::new(model, h(3), 17).unwrap().advance(17 + elapsed, |_| None).unwrap();
    let row: State = (clock, 0);
    let time: Clock = (100, 117 + elapsed, p);
    r.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&time).unwrap());
    let prefix = if clock.settled == ROUNDS { RUN } else { ACTIVE };
    r.aux.insert((TABLE, index(prefix, model)), borsh::to_vec(&row).unwrap());
    if clock.settled < ROUNDS {
        let pending: Pending = ((model, owner, slot(clock), true), (100, 1, 10000, SWITCH_MS), (20, false));
        r.aux.insert((TABLE, index(OPEN, h(11))), borsh::to_vec(&pending).unwrap());
        let foreign: Pending = ((model, h(98), slot(clock), true), pending.1, pending.2);
        r.aux.insert((TABLE, index(OPEN, h(12))), borsh::to_vec(&foreign).unwrap());
    }
    selected.kernel_route = Some(r);
    selected
}

fn profile() -> Profile {
    Profile {
        activation_daa: 10,
        max_step_ms: SWITCH_MS,
        lot_atoms: 1,
        max_tick: 150,
        max_orders: 8,
        max_lots: 50,
        listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        mdc: Some(mdc::Trial { base_7_days: 7_000_000 * 100_000_000, supply_limit: u64::MAX, max_events: 0, maturity_daa: 2 }),
    }
}

#[test]
fn interleaved_continuous_expiry_reads_once_per_market_and_preserves_release_order() {
    let h = Hash64::from_u64_word;
    let (a, b, c) = (h(3), h(2), h(1));
    let now = SWITCH_MS + 400;
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 20, burned: 0 });
    for (model, opened) in [(a, 300), (b, 200), (c, 100)] {
        let clock = Listing::new(model, h(4), opened).unwrap().advance(now, |_| None).unwrap();
        let value: State = (clock, 0);
        r.aux.insert((TABLE, index(RUN, model)), borsh::to_vec(&value).unwrap());
    }
    let order = |model, expiry: u64, deadline| -> Pending {
        ((model, h(9), CONTINUOUS, true), (100, 1, 10000, SWITCH_MS + expiry), (deadline, false))
    };
    let rows = [order(a, 100, 20), order(b, 150, 21), order(a, 99, 21), order(c, 300, 20), order(b, 250, 19), order(a, 101, 21)];
    for (stamp, expected) in [(now, vec![2, 3, 5]), (now + 1, vec![1, 2, 3, 4, 5])] {
        let mut clocks = ExpiryClocks::default();
        let mut reads = vec![];
        let mut releases = vec![];
        for (i, row) in rows.iter().enumerate() {
            let expired = clocks
                .expired(row, 20, |model| {
                    reads.push(model);
                    Ok(state(&r, model, stamp)?.ok_or_else(bad)?.0)
                })
                .unwrap();
            let direct = state(&r, row.0.0, stamp).unwrap().unwrap().0;
            assert_eq!(expired, row.1.3 < direct.elapsed() || row.2.0 < 20);
            if expired {
                releases.push(i + 1);
            }
        }
        assert_eq!(reads, [a, b, c]);
        assert_eq!(releases, expected);
    }
}

#[test]
fn failed_clock_checks_are_never_cached_and_cached_clocks_do_not_override_order_phase() {
    let h = Hash64::from_u64_word;
    let clock = Listing::new(h(1), h(2), 10).unwrap();
    let mut row: Pending = ((h(1), h(3), CONTINUOUS, true), (100, 1, 10000, SWITCH_MS), (20, false));
    let mut clocks = ExpiryClocks::default();
    assert!(clocks.expired(&row, 21, |_| Err(bad())).is_err());
    assert!(clocks.expired(&row, 21, |_| Ok(clock)).is_err());
    let live = clock.advance(10 + SWITCH_MS, |_| None).unwrap();
    assert!(!clocks.expired(&row, 20, |_| Ok(live)).unwrap());
    assert!(clocks.expired(&row, 21, |_| panic!("same market")).unwrap());
    assert!(clocks.others.is_empty());
    row.0.2 = ROUND_BASE;
    assert!(clocks.expired(&row, 21, |_| panic!("invalid phase")).is_err());
    row.0 = (h(4), h(3), CONTINUOUS, true);
    assert!(clocks.expired(&row, 21, |_| Err(bad())).is_err());
    assert!(clocks.others.is_empty());
}

#[test]
fn profile_tags_do_not_reinterpret_older_clocks() {
    let p = profile();
    for mdc in [None, p.mdc] {
        let v = Profile { listing: None, mdc, ..p };
        let old = (v.activation_daa, v.max_step_ms, v.lot_atoms, v.max_tick, v.max_orders, v.max_lots, v.mdc);
        let raw = borsh::to_vec(&old).unwrap();
        assert_eq!(raw, borsh::to_vec(&v).unwrap());
        assert_eq!(borsh::from_slice::<Profile>(&raw).unwrap(), v);
    }
    let bytes = borsh::to_vec(&p).unwrap();
    assert_eq!(borsh::from_slice::<Profile>(&bytes).unwrap(), p);
    assert!(borsh::from_slice::<Profile>(&bytes[..bytes.len() - 1]).is_err());
}

// Use a selected auction and one continuous execution. Each altered
// ledger still satisfies the MDC receipt/height/pending checks in isolation.
fn check_pending_clob_burn(r: &Route) {
    let pending = b"MOE3/batch/v1/unconfirmed/";
    let clock: Clock = r.aux_row(TABLE, CLOCK).unwrap();
    let (id, receipt) = entries(r, CLOSE)
        .find_map(|(k, raw)| {
            let row: Receipt = borsh::from_slice(raw).unwrap();
            (row.0.2 == CONTINUOUS).then(|| (id(k).unwrap(), row))
        })
        .unwrap();
    let source: u64 = read(r, HEIGHT, id).unwrap().unwrap();
    assert_eq!(read::<(u64, Hash64, u64)>(r, pending, id).unwrap(), Some((source, id, 1365)));
    let reject = |changed: &Route| {
        mdc::restore(changed, Some(clock)).unwrap();
        assert!(check_snapshot(changed, &BTreeSet::new(), None).is_err());
    };
    check_snapshot(r, &BTreeSet::new(), None).unwrap();
    let mut missing = r.clone();
    for prefix in [CLOSE, HEIGHT, pending.as_slice()] {
        missing.aux.remove(&(TABLE, index(prefix, id))).unwrap();
    }
    reject(&missing);
    // A pre-burn-only genesis book retains its original import checks.
    let mut legacy = missing.clone();
    legacy.aux.remove(&(TABLE, BURN_ONLY.to_vec())).unwrap();
    check_snapshot(&legacy, &BTreeSet::new(), None).unwrap();
    let mut duplicate = r.clone();
    let mut copy = receipt;
    copy.0.3 = Hash64::from_u64_word(912);
    let other = receipt_id(copy.0.0, copy.0.1, copy.0.2, copy.0.3);
    duplicate.aux.insert((TABLE, index(CLOSE, other)), borsh::to_vec(&copy).unwrap());
    duplicate.aux.insert((TABLE, index(HEIGHT, other)), borsh::to_vec(&source).unwrap());
    duplicate.aux.insert((TABLE, index(pending, other)), borsh::to_vec(&(source, other, copy.1.3)).unwrap());
    reject(&duplicate);
    for field in 0..3 {
        let mut changed = r.clone();
        let mut copy = receipt;
        match field {
            0 => copy.1.3 += 1,
            1 => copy.2 = Hash64::from_u64_word(913),
            _ => copy.1.4 += 1,
        }
        changed.aux.insert((TABLE, index(CLOSE, id)), borsh::to_vec(&copy).unwrap());
        changed.aux.insert((TABLE, index(pending, id)), borsh::to_vec(&(source, id, copy.1.3)).unwrap());
        reject(&changed);
    }
}

fn check_auction_inputs(r: &Route, receipt: Hash64, close: Receipt, order: Hash64) {
    let pending = b"MOE3/batch/v1/unconfirmed/";
    let reject = |changed: &Route| {
        mdc::restore(changed, changed.aux_row(TABLE, CLOCK)).unwrap();
        assert!(check_snapshot(changed, &BTreeSet::new(), None).is_err());
    };
    let mut changed = r.clone();
    changed.aux.remove(&(TABLE, index(FILL, order))).unwrap();
    reject(&changed);
    let mut changed = r.clone();
    for prefix in [CLOSE, HEIGHT, pending.as_slice()] {
        changed.aux.remove(&(TABLE, index(prefix, receipt))).unwrap();
    }
    reject(&changed);
    let mut changed = r.clone();
    let mut outcome: Outcome = read(r, FILL, order).unwrap().unwrap();
    outcome.0.0 = Hash64::from_u64_word(805);
    changed.aux.insert((TABLE, index(FILL, order)), borsh::to_vec(&outcome).unwrap());
    reject(&changed);
    for field in 0..4 {
        let mut changed = r.clone();
        let mut copy = close;
        match field {
            0 => copy.1.3 -= 1,
            1 => copy.2 = Hash64::from_u64_word(806),
            2 => copy.1.2 += 1,
            _ => copy.1.4 += 1,
        }
        let source: u64 = read(r, HEIGHT, receipt).unwrap().unwrap();
        changed.aux.insert((TABLE, index(CLOSE, receipt)), borsh::to_vec(&copy).unwrap());
        changed.aux.insert((TABLE, index(pending, receipt)), borsh::to_vec(&(source, receipt, copy.1.3)).unwrap());
        reject(&changed);
    }
}

// Each simulated fold borrows the protection boundary of that block,
// including forks whose selected view precedes a later maturity.
fn advance_selected<'a>(
    views: &'a [PalwTransitionExtrasV1],
    builder: &mut TransitionBuilder<'a>,
    ctx: &PalwBlockContextV2,
    profile: Profile,
    time: u64,
) -> Result<(), PalwStateV2Error> {
    builder.extras = &views[ctx.daa_score as usize];
    advance_at(builder, ctx, profile, time)
}

// Preserve both copies and all cash, owner and lot totals while changing
// only the reported execution order.
fn change_fill_index(state: &mut PalwChainStateV2, maker: Hash64, taker: Hash64, ordinal: u32) {
    let route = state.kernel_route.as_mut().unwrap();
    for (a, b) in [(maker, taker), (taker, maker)] {
        let key = [TRADE, a.as_byte_slice(), b.as_byte_slice()].concat();
        let bytes = route.aux.get_mut(&(TABLE, key)).unwrap();
        let mut row: (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(bytes).unwrap();
        row.3 = ordinal;
        *bytes = borsh::to_vec(&row).unwrap();
    }
}

#[test]
fn native_last_round_partial_fifo_restart_and_boundary_reorg() {
    let h = Hash64::from_u64_word;
    let (model, a, s) = (h(10), h(21), h(22));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let mut initial = PalwChainStateV2::genesis();
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 });
    let market =
        MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
    initial.classes.insert(
        model,
        PalwClassStateV2 {
            artifact_root: model,
            slash_value_per_pwu: 1,
            pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
            status: PalwClassStatusV2::Active,
            registered_daa: 0,
            registrant_bond: None,
            fused_attention: false,
        },
    );
    r.aux.insert((TABLE, key(b'z', model.as_byte_slice())), borsh::to_vec(&model).unwrap());
    r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&market).unwrap());
    r.aux.insert((TABLE, wallet_position(model, s)), borsh::to_vec(&100u128).unwrap());
    initial.kernel_route = Some(r);
    let p = profile();
    let extras = PalwTransitionExtrasV1 {
        batch_auction: Some(p),
        moe3_burn_only: true,
        current_protocol_cut: Some(1),
        ..Default::default()
    };
    let views: Vec<_> = (0..=20)
        .map(|daa| PalwTransitionExtrasV1 { batch_protected_before: Some(daa), ..extras.clone() })
        .collect();
    let ctx = |n| PalwBlockContextV2 { block: h(200 + n), daa_score: n, blue_score: n, subsidy: 0 };
    let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    let order = |side| Order { genesis: h(1), model, bond: None, deadline: 70, side };
    let limit = |period, buy, tick, lots, nonce| {
        order(Side::Limit { period, buy, tick, lots, nonce, max_fee: 10000, expires_ms: SWITCH_MS + 30_000 })
    };
    let last = ROUND_BASE + 39;
    advance_selected(&views, &mut b, &ctx(11), p, 112).unwrap();
    assert!(b.state.market_phase(model).unwrap().is_none());
    opened(&mut b, &ctx(12), model).unwrap();
    advance_selected(&views, &mut b, &ctx(12), p, 500).unwrap();
    assert!(opened(&mut b, &ctx(12), model).is_err());
    {
        // Empty rounds still advance to the continuous book. The whole
        // transition must be reversible without creating trades or fees.
        let mut idle = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let before = idle.state.state_root();
        advance_selected(&views, &mut idle, &ctx(13), p, 500 + SWITCH_MS).unwrap();
        let after = idle.state.state_root();
        assert_ne!(before, after);
        assert_eq!(idle.state.market_phase(model).unwrap().unwrap().0, CONTINUOUS);
        assert_eq!(open_count(&idle.state), 0);
        assert_eq!(idle.state.moe3_wallet_atoms(model, s), 100);
        assert_eq!(idle.state.moe3_wallet_atoms(model, a), 0);
        assert_eq!(idle.state.moe3_market(model), Some(market));
        let r = db(&idle.state).unwrap();
        for prefix in [CLOSE, FILL, TRADE, CANCEL] {
            assert!(entries(r, prefix).next().is_none());
        }
        check_snapshot(r, &BTreeSet::new(), None).unwrap();
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&idle.entries).unwrap()).unwrap();
        for entry in delta.iter().rev() {
            apply_delta_entry(&mut idle.state, entry, true).unwrap();
        }
        assert_eq!(idle.state.state_root(), before);
        assert_eq!(idle.state.market_phase(model).unwrap().unwrap().0, ROUND_BASE);
        for entry in &delta {
            apply_delta_entry(&mut idle.state, entry, false).unwrap();
        }
        assert_eq!(idle.state.state_root(), after);
    }
    {
        // A completed first auction while the listing is still ACTIVE.
        // Two sales at 9595 by one owner charge floor(19190/20) = 959.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        for n in 0..2 {
            accept_order(&mut fork, &ctx(12), limit(ROUND_BASE, false, 101, 1, n), s, h(700 + n)).unwrap();
        }
        accept_order(&mut fork, &ctx(12), limit(ROUND_BASE, true, 101, 2, 0), a, h(702)).unwrap();
        let before = fork.state.state_root();
        let cut = fork.entries.len();
        advance_selected(&views, &mut fork, &ctx(13), p, 500 + ROUND_MS).unwrap();
        // The same authenticated receipt can have several fills. Verify the
        // old reservation bytes even though none survive in the child book.
        let journal = &fork.entries[cut..];
        let replay = |delta: &[PalwDeltaEntryV2]| checkpoint::check_replay(&fork.state, ctx(13), delta);
        replay(journal).unwrap();
        let copy = || borsh::from_slice::<Vec<PalwDeltaEntryV2>>(&borsh::to_vec(&journal).unwrap()).unwrap();
        let mut missing = copy();
        missing.retain(|e| !matches!(e, PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. } if key.starts_with(CLOSE)));
        assert!(replay(&missing).is_err());
        for (prefix, order) in [(OPEN, h(702)), (FILL, h(700)), (CLOSE, h(0))] {
            let mut changed = copy();
            for e in &mut changed {
                let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
                if prefix == OPEN && *key == index(OPEN, order) {
                    let mut row = decode(old.as_deref().unwrap()).unwrap();
                    row.1.0 -= 1;
                    *old = Some(borsh::to_vec(&row).unwrap());
                } else if prefix == FILL && *key == index(FILL, order) {
                    let mut row: Outcome = borsh::from_slice(new.as_deref().unwrap()).unwrap();
                    row.1.3 += 1;
                    *new = Some(borsh::to_vec(&row).unwrap());
                } else if prefix == CLOSE && key.starts_with(CLOSE) {
                    let mut row: Receipt = borsh::from_slice(new.as_deref().unwrap()).unwrap();
                    row.1.1 += 1;
                    *new = Some(borsh::to_vec(&row).unwrap());
                }
            }
            assert!(replay(&changed).is_err());
        }
        let validate = |s: &PalwChainStateV2| check_snapshot(db(s).unwrap(), &BTreeSet::new(), None).unwrap();
        validate(&fork.state);
        let r = db(&fork.state).unwrap();
        let ((receipt, _, _), _): Outcome = read(r, FILL, h(702)).unwrap().unwrap();
        let close: Receipt = read(r, CLOSE, receipt).unwrap().unwrap();
        assert_eq!((close.0.2, close.1), (0, (9595, 2, 0, 1969, 0)));
        check_auction_inputs(r, receipt, close, h(700));
        let sale = fork.state.checked_auction_order(p, h(700)).unwrap();
        assert_eq!(sale["grossSompi"], 9595);
        assert_eq!(sale["feeScope"], "owner-round");
        assert!(sale["feeSompi"].is_null());
        assert!(sale["sellerNetSompi"].is_null());
        let partial = fork.state.auction_orders(&[h(700), h(702)]).unwrap();
        assert!(partial["orders"][h(700).to_string()].get("ownerRoundSale").is_none());
        let rows = fork.state.auction_orders(&[h(702), h(701), h(700)]).unwrap();
        let total = &rows["orders"][h(700).to_string()]["ownerRoundSale"];
        assert_eq!(total["grossSompi"], 19190);
        assert_eq!(total["feeSompi"], 959);
        assert_eq!(total["sellerNetSompi"], 18231);
        assert_eq!(rows["orders"][h(701).to_string()]["ownerRoundSale"], *total);
        assert_eq!(rows["orders"][h(702).to_string()]["feeSompi"], 1010);
        advance_selected(&views, &mut fork, &ctx(15), p, 501 + ROUND_MS).unwrap();
        let after = fork.state.state_root();
        assert_eq!(fork.state.mdc_trial().unwrap().unwrap().credit(), (1575, 0, 0, 1));
        validate(&fork.state);
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&fork.entries[cut..]).unwrap()).unwrap();
        for e in delta.iter().rev() {
            apply_delta_entry(&mut fork.state, e, true).unwrap();
        }
        assert_eq!(fork.state.state_root(), before);
        validate(&fork.state);
        for e in &delta {
            apply_delta_entry(&mut fork.state, e, false).unwrap();
        }
        assert_eq!(fork.state.state_root(), after);
        validate(&fork.state);
    }
    {
        // The pool can sell a lot even with no matched user pair.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(12), limit(ROUND_BASE, true, 105, 1, 0), a, h(703)).unwrap();
        let cut = fork.entries.len();
        advance_selected(&views, &mut fork, &ctx(13), p, 500 + ROUND_MS).unwrap();
        checkpoint::check_replay(&fork.state, ctx(13), &fork.entries[cut..]).unwrap();
        let r = db(&fork.state).unwrap();
        let ((receipt, _, _), _): Outcome = read(r, FILL, h(703)).unwrap().unwrap();
        let close: Receipt = read(r, CLOSE, receipt).unwrap().unwrap();
        assert_eq!((close.1.1, close.1.2), (0, 1));
        check_snapshot(r, &BTreeSet::new(), None).unwrap();
    }
    advance_selected(&views, &mut b, &ctx(13), p, 500 + 39 * ROUND_MS).unwrap();
    assert_eq!(b.state.market_phase(model).unwrap().unwrap().0, last);
    accept_order(&mut b, &ctx(13), limit(last, false, 94, 2, 0), s, h(50)).unwrap();
    assert_eq!(open_count(&b.state), 0);
    accept_order(&mut b, &ctx(13), limit(last, false, 100, 2, 0), s, h(51)).unwrap();
    accept_order(&mut b, &ctx(13), limit(last, true, 101, 1, 0), a, h(52)).unwrap();
    assert_eq!(b.state.listing_status(model).unwrap()["indication"]["lots"], 1);
    let seller = b.state.checked_auction_order(p, h(51)).unwrap();
    assert_eq!(seller["remainingLots"], 2);
    assert_eq!(seller["heldAtoms"], "2");
    {
        let account = [reservations::ACCOUNT, model.as_byte_slice(), s.as_byte_slice()].concat();
        let mut broken = b.state.clone();
        broken.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, account));
        // OPEN proves a live sell. An absent owner hold is not a zero.
        assert!(broken.checked_auction_order(p, h(51)).is_err());
        assert!(broken.auction_orders(&[h(51), h(52)]).is_err());
    }
    {
        let mut broken = b.state.clone();
        broken.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, s)), borsh::to_vec(&99u128).unwrap());
        assert!(broken.checked_auction_order(p, h(51)).is_err());
        let mut broken = b.state.clone();
        let payout = palw_model_refund_payout_key_v1(&h(52));
        broken.pending_payouts.insert(payout, PalwPayoutV2 { payload: a, amount: 10_100 });
        assert!(broken.checked_auction_order(p, h(52)).is_err());
        assert!(broken.auction_orders(&[h(51), h(52)]).is_err());
        let mut stale = b.state.clone();
        let route = stale.kernel_route.as_mut().unwrap();
        let mut pending: Pending = read(route, OPEN, h(52)).unwrap().unwrap();
        pending.0.2 -= 1;
        route.aux.insert((TABLE, index(OPEN, h(52))), borsh::to_vec(&pending).unwrap());
        assert!(stale.checked_auction_order(p, h(52)).is_err());
    }
    assert_eq!(seller["deadlineDaa"], 70);
    assert_eq!(seller["expiresMs"], SWITCH_MS + 30_000);
    assert_eq!(seller["maxFeeSompi"], 10000);
    assert_eq!(b.state.checked_auction_order(p, h(52)).unwrap()["heldSompi"], 10100);
    assert!(b.state.checked_auction_order(Profile { max_lots: 49, ..p }, h(52)).is_err());
    assert!(b.state.checked_auction_order(p, Hash64::default()).is_err());
    assert_eq!(b.state.checked_auction_order(p, h(777)).unwrap()["status"], "not-found");
    // A live opening auction and an unknown ID expose the same absence.
    for id in [h(51), h(52), h(777)] {
        assert_eq!(b.state.continuous_order_snapshot(p, id, u64::MAX).unwrap(), None);
    }
    assert!(b.state.continuous_order_snapshot(Profile { max_lots: 49, ..p }, h(51), u64::MAX).is_err());
    let change = |target, buy, lots, nonce| {
        order(Side::Replace { target, buy, period: last, tick: 101, lots, nonce, max_fee: 10_000, expires_ms: SWITCH_MS + 1 })
    };
    {
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let prior = fork.state.state_root();
        for (payer, action) in [(s, change(h(51), false, 50, 1)), (a, change(h(51), false, 1, 1))] {
            assert!(fork.state.preview_batch_limit(p, action, payer, 13, Some(1)).unwrap().is_none());
            accept_order(&mut fork, &ctx(13), action, payer, h(60)).unwrap();
            assert_eq!(fork.state.state_root(), prior);
        }
        assert!(fork.state.preview_batch_limit(p, change(h(51), false, 3, 1), s, 13, Some(1)).unwrap().is_some());
        accept_order(&mut fork, &ctx(13), change(h(51), false, 3, 1), s, h(61)).unwrap();
        accept_order(&mut fork, &ctx(13), change(h(52), true, 2, 1), a, h(62)).unwrap();
        checkpoint::check_replay(&fork.state, ctx(13), &fork.entries).unwrap();
        assert_eq!(open_count(&fork.state), 2);
        assert_eq!(fork.state.moe3_wallet_atoms(model, s), 97);
        assert!(fork.state.batch_order_owned_by(model, h(61), s, last));
        assert!(!fork.state.batch_order_owned_by(model, h(51), s, last));
        assert_eq!(fork.state.moe3_next_nonce(model, s).unwrap(), 2);
        assert_eq!(fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(52))).unwrap().amount, 10_100);
        // The old cancellation stores no original price, quantity or
        // owner. Never infer them from the current payout queue.
        let cancelled = fork.state.checked_auction_order(p, h(52)).unwrap();
        assert_eq!(cancelled["status"], "cancelled");
        assert!(cancelled["releasedSompi"].is_null());
        assert_eq!(reservations::balances(&fork.state, model, a).unwrap(), (20_200, 0));
        check_snapshot(db(&fork.state).unwrap(), &BTreeSet::new(), Some(&fork.state.pending_payouts)).unwrap();
    }
    {
        // The signed order must still fit the selected tip, even if neither
        // the signer nonce nor the market balances changed in the last block.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let cancel = order(Side::Cancel { target: h(51), period: last, nonce: 1 });
        let sell = limit(last, false, 100, 1, 1);
        let replace = change(h(51), false, 1, 1);
        let start = 500 + 39 * ROUND_MS;
        for (block, offset, cancels, limits) in [(14, 599_999, true, true), (15, 600_000, false, true), (16, 750_000, false, false)] {
            advance_selected(&views, &mut fork, &ctx(block), p, start + offset).unwrap();
            let mut latest = fork.state.listing_status(model).unwrap();
            for (action, ok) in [(cancel, cancels), (replace, cancels), (sell, limits)] {
                assert_eq!(b.state.listing_clock_allows(p, action, block, &latest).unwrap(), ok);
                assert_eq!(fork.state.selected_listing_accepts(p, action, block).unwrap(), ok);
            }
            latest["clockAllowsCancel"] = serde_json::json!(true);
            if !cancels {
                assert!(!b.state.listing_clock_allows(p, cancel, block, &latest).unwrap());
            }
            latest["listingBlock"] = serde_json::json!(h(99));
            assert!(!b.state.listing_clock_allows(p, sell, block, &latest).unwrap());
        }
        advance_selected(&views, &mut fork, &ctx(17), p, 500 + SWITCH_MS).unwrap();
        let latest = fork.state.listing_status(model).unwrap();
        let next = limit(CONTINUOUS, false, 100, 1, 1);
        for action in [cancel, sell, next] {
            assert!(!b.state.listing_clock_allows(p, action, 17, &latest).unwrap());
        }
        assert!(fork.state.listing_clock_allows(p, next, 17, &latest).unwrap());
        assert!(fork.state.selected_listing_accepts(p, next, 17).unwrap());
        assert!(!fork.state.selected_listing_accepts(p, sell, 17).unwrap());
        assert_eq!(latest["burnOnly"], serde_json::json!(true));
        for wrong_fee in [serde_json::json!(false), serde_json::Value::Null] {
            let mut wrong = latest.clone();
            wrong["burnOnly"] = wrong_fee;
            assert!(!fork.state.listing_clock_allows(p, next, 17, &wrong).unwrap());
        }
        advance_selected(&views, &mut fork, &ctx(18), p, 500 + SWITCH_MS + 30_001).unwrap();
        let late = fork.state.listing_status(model).unwrap();
        assert!(!fork.state.listing_clock_allows(p, next, 18, &late).unwrap());
        assert!(!fork.state.listing_clock_allows(p, next, 17, &latest).unwrap());
    }
    advance_selected(&views, &mut b, &ctx(14), p, 500 + 39 * ROUND_MS + 600_000).unwrap();
    let locked = b.state.state_root();
    accept_order(&mut b, &ctx(14), change(h(51), false, 3, 1), s, h(63)).unwrap();
    assert_eq!(b.state.state_root(), locked);
    accept_order(&mut b, &ctx(14), order(Side::Cancel { target: h(51), period: last, nonce: 1 }), s, h(53)).unwrap();
    assert_eq!(open_count(&b.state), 2);
    advance_selected(&views, &mut b, &ctx(15), p, 499 + SWITCH_MS).unwrap();
    assert_eq!(b.state.listing_status(model).unwrap()["phase"], "intake-closed");
    {
        let mut corrupt = db(&b.state).unwrap().clone();
        let (mut c, rank) = read::<State>(&corrupt, ACTIVE, model).unwrap().unwrap();
        c.tested = 2;
        c.cutoff = Some(c.cutoff.unwrap() + crate::palw_model_market_v1::moe3::auction::listing::SLOT_MS);
        c.validate().unwrap();
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        fork.write_kernel_row_encoded_v1(TABLE, &index(ACTIVE, model), Some(&(c, rank))).unwrap();
        assert!(advance_selected(&views, &mut fork, &ctx(16), p, 500 + SWITCH_MS).is_err());
        corrupt.aux.insert((TABLE, index(ACTIVE, model)), borsh::to_vec(&(c, rank)).unwrap());
        assert!(check_snapshot(&corrupt, &BTreeSet::new(), None).is_err());
    }
    let root = b.state.state_root();
    let image = |state: &PalwChainStateV2, n| {
        let mut snap = state.auction_orders(&[h(51), h(52)]).unwrap();
        let queue: Vec<_> = state.pending_payouts_iter().enumerate().map(|(i, (k, v))| {
            serde_json::json!({"key":k,"owner":v.payload,"sompi":v.amount,"scheduled":i<PALW_V2_MAX_PAYOUTS_PER_BLOCK})
        }).collect();
        snap["payouts"] = serde_json::json!(queue);
        let wallets = [a, s].map(|owner| {
            (owner, state.moe3_wallet_atoms(model, owner).to_string(), state.moe3_next_nonce(model, owner).unwrap().to_string())
        });
        serde_json::json!({"auction":snap,"market":state.listing_status(model).unwrap(),
            "block":ctx(n).block,"daa":n,"root":state.state_root(),"wallets":wallets})
    };
    {
        use crate::palw_bmr1::{ReceiptScope, RetirementLotScope};
        use crate::palw_tb1::mad2_admission::retirement::{Ballot, Record};
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let record = Record {
            ballot: Ballot {
                genesis: h(1),
                parent: ctx(15).block,
                state_root: root,
                case_id: h(82),
                opening: h(81),
                model,
                artifact: model,
                sequence: 1,
                deadline: 70,
                market,
                lots: RetirementLotScope { digest: h(83), count: 0, registrant_sompi: 0, mining_sompi: 0 },
                receipts: ReceiptScope { digest: h(84), claims: 0, remaining_quanta: 0, unissued_budget_sompi: 0 },
            },
            quorum: [1; 64],
            block: ctx(16).block,
            daa: 16,
        };
        fork.write_kernel_row(TABLE, key(b'n', model.as_byte_slice()), None).unwrap();
        fork.write_kernel_row_encoded_v1(TABLE, &index(b"BMR1/retired-model/", model), Some(&record)).unwrap();
        assert!(fork.state.frozen_market(model, 16).is_none());
        fork.write_kernel_row_encoded_v1(TABLE, &index(b"BMR1/retired-root/", model), Some(&model)).unwrap();
        assert!(fork.state.frozen_market(model, 15).is_none());
        assert_eq!(fork.state.frozen_market(model, 16), Some(market));
        advance_selected(&views, &mut fork, &ctx(16), p, 500 + SWITCH_MS).unwrap();
        assert_eq!(fork.state.listing_status(model).unwrap()["phase"], "retired");
        assert!(fork.state.moe3_market(model).is_none());
        check_snapshot(db(&fork.state).unwrap(), &BTreeSet::new(), None).unwrap();
        assert_eq!(open_count(&fork.state), 0);
        assert_eq!(fork.state.moe3_wallet_atoms(model, s), 100);
        assert_eq!(fork.state.moe3_wallet_atoms(model, a), 0);
        assert_eq!(fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(52))).unwrap().amount, 10_100);
    }
    let opening = image(&b.state, 15);
    let split = b.entries.len();
    advance_selected(&views, &mut b, &ctx(16), p, 500 + SWITCH_MS).unwrap();
    assert_eq!(b.state.listing_status(model).unwrap()["phase"], "continuous");
    assert_eq!(open_count(&b.state), 0);
    assert_eq!(b.state.moe3_wallet_atoms(model, s), 99);
    let sale = b.state.checked_auction_order(p, h(51)).unwrap();
    assert_eq!(sale["unfilledLots"], 1);
    assert_eq!(sale["remainingLots"], 0);
    assert_eq!(sale["releasedAtoms"], "1");
    assert_eq!(sale["heldAtoms"], "0");
    assert_eq!(sale["priceSompi"], 9500);
    assert_eq!(sale["sellerNetSompi"], 9025);
    assert_eq!(sale["feeSompi"], 475);
    let purchase = b.state.checked_auction_order(p, h(52)).unwrap();
    assert_eq!(purchase["priceImprovementSompi"], 100);
    let queue = palw_model_refund_payout_key_v1(&h(52));
    assert_eq!(b.state.pending_payout(&queue).unwrap().amount, 100);
    for (payload, amount) in [(a, 101), (s, 100)] {
        let mut broken = b.state.clone();
        broken.pending_payouts.insert(queue, PalwPayoutV2 { payload, amount });
        assert!(broken.checked_auction_order(p, h(52)).is_err());
    }
    {
        let mut broken = b.state.clone();
        let route = broken.kernel_route.as_mut().unwrap();
        let ((receipt, _, _), _): Outcome = read(route, FILL, h(52)).unwrap().unwrap();
        let mut close: Receipt = read(route, CLOSE, receipt).unwrap().unwrap();
        close.1.1 = 0;
        route.aux.insert((TABLE, index(CLOSE, receipt)), borsh::to_vec(&close).unwrap());
        assert!(broken.checked_auction_order(p, h(52)).is_err());
    }
    assert_eq!(b.state.moe3_wallet_atoms(model, a), 1);
    {
        // Rebuild the last auction close and a partial continuous fill from
        // their retained entries. Only one bid needs the DAA clock, only one
        // needs the elapsed clock, and a third meets both at once.
        let mut live = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let ids = [h(3100), h(3101), h(3102)];
        for (i, (deadline, tail)) in [(17, 30_001), (70, 30_000), (17, 30_000)].into_iter().enumerate() {
            let bid = Order {
                deadline,
                ..order(Side::Limit {
                    period: CONTINUOUS, buy: true, tick: 70, lots: 2, nonce: 1 + i as u64,
                    max_fee: 10000, expires_ms: SWITCH_MS + tail,
                })
            };
            accept_order(&mut live, &ctx(16), bid, a, ids[i]).unwrap();
        }
        accept_order(&mut live, &ctx(16), limit(CONTINUOUS, false, 70, 1, 1), s, h(3103)).unwrap();
        assert_eq!(live.state.checked_auction_order(p, ids[0]).unwrap()["remainingLots"], 1);
        let mut recovered = b.state.clone();
        for entry in b.entries[split..].iter().rev() {
            apply_delta_entry(&mut recovered, entry, true).unwrap();
        }
        assert_eq!(recovered.state_root(), root);
        for entries in [&b.entries[split..], &live.entries[..]] {
            let saved = borsh::to_vec(&entries).unwrap();
            for entry in borsh::from_slice::<Vec<PalwDeltaEntryV2>>(&saved).unwrap() {
                apply_delta_entry(&mut recovered, &entry, false).unwrap();
            }
        }
        assert_eq!(image(&recovered, 16), image(&live.state, 16));
        let mut resumed = TransitionBuilder::new(&recovered, &params, false, false, false, false, &extras);
        for (n, tail) in [(17, 30_000), (18, 30_001)] {
            let start = resumed.entries.len();
            let before = resumed.state.state_root();
            for branch in [&mut live, &mut resumed] {
                advance_selected(&views, branch, &ctx(n), p, 500 + SWITCH_MS + tail).unwrap();
            }
            let delta = &resumed.entries[start..];
            checkpoint::check_replay(&resumed.state, ctx(n), delta).unwrap();
            assert_eq!(image(&resumed.state, n), image(&live.state, n));
            assert_eq!(open_count(&resumed.state), if n == 17 { 3 } else { 0 });
            for (id, amount) in ids.into_iter().zip([7000, 14000, 14000]) {
                let key = palw_model_refund_payout_key_v1(&id);
                let payment = resumed.state.pending_payout(&key).map(|v| (v.payload, v.amount));
                assert_eq!(payment, (n == 18).then_some((a, amount)));
                assert_eq!(resumed.state.checked_auction_order(p, id).unwrap(), live.state.checked_auction_order(p, id).unwrap());
            }
            for entry in delta.iter().rev() {
                apply_delta_entry(&mut resumed.state, entry, true).unwrap();
            }
            assert_eq!(resumed.state.state_root(), before);
            for entry in delta {
                apply_delta_entry(&mut resumed.state, entry, false).unwrap();
            }
            assert_eq!(image(&resumed.state, n), image(&live.state, n));
        }
    }
    // Branch with no other order. Consume the normal scheduled prefix and
    // follow the sole eligible burn through protection and its first slice.
    {
        use crate::palw_state_v2::block_preparation::queue_drain_workspace_v2::drain_consumed_queues_v2;
        let mut payment = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let closed = image(&payment.state, 16);
        assert_eq!(payment.state.pending_payouts_iter().count(), 2);
        let mut images = vec![opening, closed];
        for n in 17..=19 {
            drain_consumed_queues_v2(&mut payment, &ctx(n)).unwrap();
            assert_eq!(payment.state.pending_payouts_iter().count(), 0);
            assert_eq!(payment.state.checked_auction_order(p, h(52)).unwrap(), purchase);
            advance_selected(&views, &mut payment, &ctx(n), p, 500 + SWITCH_MS + (n - 16) * 120_000).unwrap();
            let ledger = payment.state.mdc_trial().unwrap().unwrap();
            assert_eq!(ledger.credit().0, if n < 18 { 0 } else { 780 });
            assert_eq!(ledger.extra(), u64::from(n == 19));
            images.push(image(&payment.state, n));
        }
        let after = payment.state.state_root();
        for entry in payment.entries.iter().rev() {
            apply_delta_entry(&mut payment.state, entry, true).unwrap();
        }
        assert_eq!(payment.state.state_root(), b.state.state_root());
        assert_eq!(payment.state.pending_payouts_iter().count(), 2);
        for entry in &payment.entries {
            apply_delta_entry(&mut payment.state, entry, false).unwrap();
        }
        assert_eq!(payment.state.state_root(), after);
        assert_eq!(payment.state.pending_payouts_iter().count(), 0);
        assert_eq!(payment.state.checked_auction_order(p, h(52)).unwrap(), purchase);
        // The payout is consumed. A divisible reserve implying tick 106
        // still violates the listing ceiling of 105, below max_tick 150.
        let mut broken = payment.state.clone();
        let route = broken.kernel_route.as_mut().unwrap();
        let mut fill: Outcome = read(route, FILL, h(52)).unwrap().unwrap();
        fill.1.2 = 600;
        route.aux.insert((TABLE, index(FILL, h(52))), borsh::to_vec(&fill).unwrap());
        assert!(broken.checked_auction_order(p, h(52)).is_err());
        assert_eq!(payment.state.mdc_trial().unwrap().unwrap().credit().0, 780);
        println!("listing-settlement {}", serde_json::json!(images));
    }
    accept_order(&mut b, &ctx(16), limit(last, false, 100, 1, 1), s, h(54)).unwrap();
    assert_eq!(open_count(&b.state), 0);
    {
        // The first continuous batch fills the board. One bid expires
        // exactly at DAA 16. Its refund still belongs to the actual fold.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let expired = h(2100);
        let payout = palw_model_refund_payout_key_v1(&expired);
        let mut first = limit(CONTINUOUS, true, 70, 1, 1);
        first.deadline = 16;
        accept_order(&mut fork, &ctx(16), first, a, expired).unwrap();
        for i in 1..u64::from(p.max_orders) {
            accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 65, 1, i + 1), a, h(2100 + i)).unwrap();
        }
        let slots = p.max_orders as usize;
        assert_eq!(open_count(&fork.state), slots);
        let next = u64::from(p.max_orders) + 1;
        let bid = limit(CONTINUOUS, true, 64, 1, next);
        let sale = limit(CONTINUOUS, false, 70, 1, 1);
        let before = fork.state.state_root();
        let cut = fork.entries.len();
        // At the inclusive deadline a new resting bid needs a ninth slot.
        // After it, the expired best price must not block a legitimate ask
        // or continue occupying a slot, even when no trade would occur.
        assert!(fork.state.preview_batch_limit(p, bid, a, 16, Some(1)).unwrap().is_none());
        assert!(fork.state.preview_batch_limit(p, sale, s, 16, Some(1)).unwrap().is_some());
        assert!(fork.state.preview_batch_limit(p, bid, a, 17, Some(1)).unwrap().is_some());
        assert!(fork.state.preview_batch_limit(p, sale, s, 17, Some(1)).unwrap().is_some());
        assert_eq!(fork.state.state_root(), before);
        assert!(fork.state.pending_payout(&payout).is_none());
        check_deadlines(db(&fork.state).unwrap(), p, 16).unwrap();
        assert!(check_deadlines(db(&fork.state).unwrap(), p, 17).is_err());
        advance_selected(&views, &mut fork, &ctx(17), p, 501 + SWITCH_MS).unwrap();
        let expiry_delta = &fork.entries[cut..];
        checkpoint::check_replay(&fork.state, ctx(17), expiry_delta).unwrap();
        assert!(checkpoint::check_replay(&fork.state, PalwBlockContextV2 { daa_score: 16, ..ctx(17) }, expiry_delta).is_err());
        check_deadlines(db(&fork.state).unwrap(), p, 17).unwrap();
        assert_eq!(open_count(&fork.state), slots - 1);
        let release = fork.state.pending_payout(&payout).unwrap();
        assert_eq!((release.payload, release.amount), (a, 7000));
        let cancel = order(Side::Cancel { period: CONTINUOUS, target: expired, nonce: next });
        let released = fork.state.state_root();
        accept_order(&mut fork, &ctx(17), cancel, a, h(2200)).unwrap();
        assert_eq!(fork.state.state_root(), released);
        assert_eq!(fork.state.moe3_next_nonce(model, a).unwrap(), next);
        accept_order(&mut fork, &ctx(17), sale, s, h(2201)).unwrap();
        assert_eq!(open_count(&fork.state), slots);
        assert_eq!(fork.state.checked_auction_order(p, expired).unwrap()["status"], "expired");
        assert_eq!(fork.state.checked_auction_order(p, h(2201)).unwrap()["status"], "resting");
        let after = fork.state.state_root();
        for entry in fork.entries[cut..].iter().rev() {
            apply_delta_entry(&mut fork.state, entry, true).unwrap();
        }
        assert_eq!(fork.state.state_root(), before);
        assert!(fork.state.pending_payout(&payout).is_none());
        for entry in &fork.entries[cut..] {
            apply_delta_entry(&mut fork.state, entry, false).unwrap();
        }
        assert_eq!(fork.state.state_root(), after);
        assert_eq!(fork.state.pending_payout(&payout).unwrap().amount, 7000);
        assert_eq!(fork.state.checked_auction_order(p, expired).unwrap()["releasedSompi"], 7000);
        let mut wrong = fork.state.clone();
        wrong.pending_payouts.insert(payout, PalwPayoutV2 { payload: a, amount: 6999 });
        assert!(wrong.checked_auction_order(p, expired).is_err());
    }
    {
        // A completely different market occupies the last global slot.
        // Preview the new ask before and after that other bid's DAA expires.
        let other = h(81);
        let mut base = initial.clone();
        let mut class = base.classes.get(&model).unwrap().clone();
        class.artifact_root = other;
        base.classes.insert(other, class);
        let route = base.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, key(b'z', other.as_byte_slice())), borsh::to_vec(&other).unwrap());
        route.aux.insert((TABLE, key(b'n', other.as_byte_slice())), borsh::to_vec(&market).unwrap());
        route.aux.insert((TABLE, wallet_position(other, s)), borsh::to_vec(&100u128).unwrap());
        let mut fork = TransitionBuilder::new(&base, &params, false, false, false, false, &extras);
        advance_selected(&views, &mut fork, &ctx(11), p, 112).unwrap();
        for id in [model, other] {
            opened(&mut fork, &ctx(12), id).unwrap();
        }
        advance_selected(&views, &mut fork, &ctx(12), p, 500).unwrap();
        advance_selected(&views, &mut fork, &ctx(16), p, 500 + SWITCH_MS).unwrap();
        for i in 0..u64::from(p.max_orders) {
            let mut buy = limit(CONTINUOUS, true, 70, 1, i);
            buy.model = other;
            if i == 0 {
                buy.deadline = 16;
            }
            accept_order(&mut fork, &ctx(16), buy, a, h(2300 + i)).unwrap();
        }
        let ask = limit(CONTINUOUS, false, 70, 1, 0);
        let prior = fork.state.state_root();
        assert_eq!(open_count(&fork.state), p.max_orders as usize);
        assert!(fork.state.preview_batch_limit(p, ask, s, 16, Some(1)).unwrap().is_none());
        assert!(fork.state.preview_batch_limit(p, ask, s, 17, Some(1)).unwrap().is_some());
        assert_eq!(fork.state.state_root(), prior);
        advance_selected(&views, &mut fork, &ctx(17), p, 501 + SWITCH_MS).unwrap();
        accept_order(&mut fork, &ctx(17), ask, s, h(2400)).unwrap();
        assert_eq!(open_count(&fork.state), p.max_orders as usize);
        assert_eq!(fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(2300))).unwrap().amount, 7000);
        assert_eq!(fork.state.checked_auction_order(p, h(2400)).unwrap()["status"], "resting");
    }
    {
        // Fill every slot. The first maker has the highest ID. Rebuild from
        // key order, then consume part of that maker with no spare slot.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let mut books = Books::new();
        for i in 0..u64::from(p.max_orders) {
            let sell = limit(CONTINUOUS, false, 70, 2, i + 1);
            accept_cached(&mut fork, &ctx(16), sell, s, h(160 - i), &mut books).unwrap();
        }
        assert_eq!(open_count(&fork.state), 8);
        assert_eq!(reservations::balances(&fork.state, model, s).unwrap().1, 16);
        let stale = fork.state.state_root();
        for rejected in [limit(CONTINUOUS, false, 70, 1, 9), limit(CONTINUOUS, false, 70, 2, 8)] {
            assert!(fork.state.preview_batch_limit(p, rejected, s, 16, Some(1)).unwrap().is_none());
            accept_cached(&mut fork, &ctx(16), rejected, s, h(161), &mut books).unwrap();
            assert_eq!(fork.state.state_root(), stale);
        }
        let over = limit(CONTINUOUS, true, 70, 9, 1);
        assert!(fork.state.preview_batch_limit(p, over, a, 16, Some(1)).unwrap().is_none());
        let buy = limit(CONTINUOUS, true, 70, 1, 1);
        assert!(fork.state.preview_batch_limit(p, buy, a, 16, Some(1)).unwrap().is_some());
        accept_order(&mut fork, &ctx(16), buy, a, h(162)).unwrap();
        assert_eq!(open_count(&fork.state), 8);
        assert_eq!(fork.state.auction_status(Some(h(160))).unwrap()["order"]["remainingLots"], 1);
        let before_read = fork.state.state_root();
        let own = fork.state.continuous_owner_orders(p, model, s).unwrap();
        assert_eq!(own.len(), 8);
        let partial = own.iter().find(|r| r["orderId"] == serde_json::json!(h(160))).unwrap();
        assert_eq!(partial["lots"], "2");
        assert_eq!(partial["remainingLots"], "1");
        assert_eq!(partial["heldAtoms"], "1");
        assert_eq!(partial["heldSompi"], "0");
        assert!(fork.state.continuous_owner_orders(p, model, a).unwrap().is_empty());
        assert!(fork.state.continuous_owner_orders(p, h(99), s).is_err());
        assert_eq!(fork.state.state_root(), before_read);
        let maker = fork.state.continuous_order_snapshot(p, h(160), 501 + SWITCH_MS + 7).unwrap().unwrap();
        assert_eq!(maker["status"], "partial");
        let (_, cursor, _): Clock = db(&fork.state).unwrap().aux_row(TABLE, CLOCK).unwrap();
        assert_eq!(maker["marketLagMs"], (501 + SWITCH_MS + 7 - cursor).to_string());
        assert!(fork.state.continuous_order_snapshot(p, h(160), cursor - 1).is_err());
        assert_eq!(maker["heldAtoms"], "1");
        assert_eq!(maker["walletAtoms"], "83");
        assert_eq!(maker["filledLots"], "1");
        assert_eq!(maker["remainingLots"], "1");
        assert_eq!(maker["owner"], serde_json::json!(s));
        let buyer = fork.state.continuous_order_snapshot(p, h(162), 501 + SWITCH_MS + 7).unwrap().unwrap();
        assert_eq!(buyer["status"], "filled");
        assert_eq!(buyer["walletAtoms"], "2");
        assert_eq!(buyer["heldSompi"], "0");
        assert_eq!(buyer["settlement"], "provisional");
        assert_eq!(buyer["singleFill"], maker["singleFill"]);
        assert_eq!(buyer["singleFill"]["maker"], serde_json::json!(h(160)));
        assert_eq!(buyer["singleFill"]["taker"], serde_json::json!(h(162)));
        assert_eq!(buyer["singleFill"]["lots"], "1");
        assert_eq!(buyer["singleFillDetails"], maker["singleFillDetails"]);
        assert_eq!(buyer["singleFillDetails"]["priceSompi"], "6650");
        assert_eq!(buyer["singleFillDetails"]["buyerBurnSompi"], "350");
        assert_eq!(buyer["singleFillDetails"]["sellerBurnSompi"], "332");
        assert_eq!(maker["sellerNetSompi"], "6318");
        assert_eq!(maker["maxFeeSompi"], "10000");
        assert!(buyer["maxFeeSompi"].is_null());
        assert_eq!(buyer["unfilledLots"], "0");
        let mut gap = fork.state.clone();
        change_fill_index(&mut gap, h(160), h(162), 1);
        for id in [h(160), h(162)] {
            assert!(gap.continuous_order_snapshot(p, id, cursor).is_err());
            assert!(gap.checked_auction_order(p, id).is_err());
        }
        let mut missing = fork.state.clone();
        let mirror = [TRADE, h(160).as_byte_slice(), h(162).as_byte_slice()].concat();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, mirror));
        for id in [h(160), h(162)] {
            assert!(missing.continuous_order_snapshot(p, id, 501 + SWITCH_MS + 7).is_err());
            assert!(missing.checked_auction_order(p, id).is_err());
        }
        assert_eq!(fork.state.state_root(), before_read);
        let mut broken = fork.state.clone();
        broken.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(RANK, h(160))));
        assert!(broken.continuous_order_snapshot(p, h(160), 501 + SWITCH_MS + 7).is_err());
        let mut broken = fork.state.clone();
        broken.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, s)), vec![1]);
        assert!(broken.continuous_order_snapshot(p, h(160), 501 + SWITCH_MS + 7).is_err());
        assert!(broken.checked_auction_order(p, h(160)).is_err());
        // A live rank or a terminal trade survives loss of HISTORY.
        // Neither is an unknown order. A missing rank must not hide OPEN.
        for id in [h(159), h(162)] {
            let mut missing = fork.state.clone();
            missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(HISTORY, id)));
            assert!(missing.continuous_order_snapshot(p, id, cursor).is_err());
            assert!(missing.checked_auction_order(p, id).is_err());
            missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(RANK, id)));
            assert!(missing.continuous_order_snapshot(p, id, cursor).is_err());
        }
        assert!(fork.state.continuous_order_snapshot(p, h(9999), cursor).unwrap().is_none());
        // This owner has 83 released atoms and 15 held across the
        // partially filled maker and its siblings. Only the first are free.
        let account = [reservations::ACCOUNT, model.as_byte_slice(), s.as_byte_slice()].concat();
        for row in [None, Some((0u64, 15u64, 14u128)), Some((0, 14, 15)), Some((0, 0, 0))] {
            let mut broken = fork.state.clone();
            let aux = &mut broken.kernel_route.as_mut().unwrap().aux;
            let key = (TABLE, account.clone());
            if let Some(row) = row {
                aux.insert(key, borsh::to_vec(&row).unwrap());
                assert!(broken.moe3_position_view(model, s, s, None).is_err());
            } else {
                aux.remove(&key);
            }
            assert!(broken.continuous_order_snapshot(p, h(160), cursor).is_err());
            assert!(broken.checked_auction_order(p, h(160)).is_err());
        }
        let mut excess = fork.state.clone();
        excess.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, s)), borsh::to_vec(&86u128).unwrap());
        assert!(excess.moe3_position_view(model, s, s, None).is_err());
        assert!(excess.continuous_order_snapshot(p, h(160), cursor).is_err());
        assert!(excess.checked_auction_order(p, h(160)).is_err());
        assert!(excess.auction_status(Some(h(160))).is_err());
        assert_eq!(fork.state.checked_auction_order(p, h(160)).unwrap()["heldAtoms"], "1");
        assert_eq!(fork.state.moe3_position_view(model, s, s, None).unwrap().balance, 83);
        assert_eq!(fork.state.state_root(), before_read);
        assert_eq!(fork.state.moe3_wallet_atoms(model, a), 2);
        assert_eq!(fork.state.moe3_wallet_atoms(model, s), 83);
        assert_eq!(reservations::balances(&fork.state, model, s).unwrap().1, 15);
        assert_eq!(reservations::balances(&fork.state, model, a).unwrap().0, 0);
        assert!(fork.state.preview_batch_limit(p, buy, a, 16, Some(1)).unwrap().is_none());
        check_snapshot(db(&fork.state).unwrap(), &BTreeSet::new(), Some(&fork.state.pending_payouts)).unwrap();
    }
    let mut cache = Books::new();
    accept_cached(&mut b, &ctx(16), limit(CONTINUOUS, false, 70, 3, 1), s, h(55), &mut cache).unwrap();
    accept_cached(&mut b, &ctx(16), limit(CONTINUOUS, false, 70, 2, 2), s, h(56), &mut cache).unwrap();
    {
        // An unrelated cancellation and an unfunded sale are soft refusals.
        // They must leave the warmed index available to the next valid taker.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        let mut warm = cache.clone();
        let before = fork.state.state_root();
        let wrong_owner = order(Side::Cancel { target: h(55), period: CONTINUOUS, nonce: 1 });
        accept_cached(&mut fork, &ctx(16), wrong_owner, a, h(750), &mut warm).unwrap();
        assert_eq!(warm, cache);
        accept_cached(&mut fork, &ctx(16), limit(CONTINUOUS, false, 70, 4, 1), a, h(751), &mut warm).unwrap();
        assert_eq!(warm, cache);
        assert_eq!(fork.state.state_root(), before);
        let take = limit(CONTINUOUS, true, 80, 2, 1);
        accept_cached(&mut fork, &ctx(16), take, a, h(752), &mut warm).unwrap();
        let mut serial = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut serial, &ctx(16), take, a, h(752)).unwrap();
        assert_eq!(fork.state.state_root(), serial.state.state_root());
        assert_eq!(warm[&model], continuous::load(db(&serial.state).unwrap(), p, model, 3, Creator::Genesis).unwrap());
    }
    {
        let cancel = order(Side::Cancel { target: h(55), period: CONTINUOUS, nonce: 3 });
        let live = b.state.listing_status(model).unwrap();
        assert!(b.state.listing_clock_allows(p, cancel, 16, &live).unwrap());
        assert!(!b.state.listing_clock_allows(p, cancel, 71, &live).unwrap());
        assert!(b.state.selected_listing_accepts(p, cancel, 16).unwrap());
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        advance_selected(&views, &mut fork, &ctx(17), p, 500 + SWITCH_MS + 30_001).unwrap();
        checkpoint::check_replay(&fork.state, ctx(17), &fork.entries).unwrap();
        assert!(!b.state.listing_clock_allows(p, cancel, 17, &fork.state.listing_status(model).unwrap()).unwrap());
        assert!(!fork.state.selected_listing_accepts(p, cancel, 17).unwrap());
    }
    let check_depth = |state: &PalwChainStateV2| {
        let r = db(state).unwrap();
        let (_, last) = read::<State>(r, RUN, model).unwrap().unwrap();
        let full = continuous::load(r, p, model, last, Creator::Genesis).unwrap();
        assert_eq!(&reservations::continuous_depth(state, model, p.rules()).unwrap(), full.levels());
        let view = state.listing_status(model).unwrap();
        let (bid, ask) = full.best();
        assert_eq!(view["bestBid"], serde_json::json!(bid));
        assert_eq!(view["bestAsk"], serde_json::json!(ask));
        let levels: Vec<_> =
            full.levels().iter().map(|(&(buy, tick), &lots)| serde_json::json!({"buy":buy, "tick":tick, "lots":lots})).collect();
        assert_eq!(view["levels"], serde_json::json!(levels));
    };
    check_depth(&b.state);
    {
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        for (n, tick) in [(1, 69), (2, 64), (3, 69)] {
            accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, tick, 1, n), a, h(180 + n)).unwrap();
            check_depth(&fork.state);
        }
        assert_eq!(fork.state.listing_status(model).unwrap()["bestBid"], 69);
        assert!(reservations::continuous_depth(&fork.state, h(80), p.rules()).unwrap().is_empty());
        // Keep total lots unchanged while crossing the two sides at 70.
        let level = [b"MOE3/batch/v1/i/p".as_slice(), model.as_byte_slice(), &70u32.to_be_bytes()].concat();
        fork.write_kernel_row_encoded_v1(TABLE, &level, Some(&(1u64, 4u64, 0u128))).unwrap();
        assert!(fork.state.listing_status(model).is_err());
        assert!(check_snapshot(db(&fork.state).unwrap(), &BTreeSet::new(), None).is_err());
        fork.write_kernel_row(TABLE, level, None).unwrap();
        assert!(fork.state.listing_status(model).is_err());
    }
    assert_eq!(b.state.listing_status(model).unwrap()["bestAsk"], 70);
    {
        // A single taker consumes two prices. Its limit and the first
        // clearing price are both wrong for the final leg.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, false, 75, 1, 3), s, h(601)).unwrap();
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 80, 6, 1), a, h(602)).unwrap();
        let root = fork.state.state_root();
        let buyer = fork.state.checked_auction_order(p, h(602)).unwrap();
        assert_eq!(buyer["grossSompi"], 42500);
        assert_eq!(buyer["remainingLots"], 0);
        assert_eq!(buyer["priceImprovementSompi"], 5500);
        assert_eq!(buyer["fills"][0]["priceSompi"], 6650);
        assert_eq!(buyer["fills"][1]["priceSompi"], 6650);
        assert_eq!(buyer["fills"][2]["priceSompi"], 7125);
        assert_eq!(buyer["fills"][2]["buyerCostPerLotSompi"], 7500);
        assert_eq!(buyer["fills"][2]["tradeIndex"], 2);
        assert_eq!(buyer["fills"][2], fork.state.checked_auction_order(p, h(601)).unwrap()["fills"][0]);
        // First invert two equally priced makers, then cross the worse
        // price first. All ordinals still form the exact set 0, 1, 2.
        for (a_id, b_id, a_index, b_index) in [(55, 56, 0, 1), (56, 601, 1, 2)] {
            let mut swapped = fork.state.clone();
            change_fill_index(&mut swapped, h(a_id), h(602), b_index);
            change_fill_index(&mut swapped, h(b_id), h(602), a_index);
            assert!(swapped.checked_auction_order(p, h(602)).is_err());
        }
        // A locally balanced expired residual on the middle maker is
        // impossible: the taker went on to consume a third, worse ask.
        let mut skipped = fork.state.clone();
        let route = skipped.kernel_route.as_mut().unwrap();
        let mut row: History = read(route, HISTORY, h(56)).unwrap().unwrap();
        row.1.0 += 1;
        row.1.4 = p.lot_atoms;
        row.2.3 = 3;
        route.aux.insert((TABLE, index(HISTORY, h(56))), borsh::to_vec(&row).unwrap());
        audit::history_terms(route, p, h(56), row).unwrap();
        assert!(skipped.checked_auction_order(p, h(602)).is_err());
        assert_eq!(fork.state.state_root(), root);
    }
    {
        // Sell into a later, higher bid before an earlier lower one. The
        // last maker can retain a residual after the incoming sell fills.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 68, 2, 1), a, h(631)).unwrap();
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 69, 1, 2), a, h(632)).unwrap();
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, false, 68, 2, 3), s, h(633)).unwrap();
        let sell = fork.state.checked_auction_order(p, h(633)).unwrap();
        assert_eq!(sell["fills"][0]["maker"], serde_json::json!(h(632)));
        assert_eq!(sell["fills"][1]["maker"], serde_json::json!(h(631)));
        assert_eq!(fork.state.checked_auction_order(p, h(631)).unwrap()["remainingLots"], 1);
        let partial = fork.state.continuous_order_snapshot(p, h(631), u64::MAX).unwrap().unwrap();
        assert_eq!(partial["singleFillDetails"]["tradeIndex"], "1");
    }
    {
        // The buy consumes five lots at 70, posts two at 80, then
        // another transaction hits one of those lots in the same block.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 80, 7, 1), a, h(610)).unwrap();
        let first = fork.state.checked_auction_order(p, h(610)).unwrap();
        assert_eq!(first["executionSplit"]["takerLots"], 5);
        assert_eq!(first["executionSplit"]["makerLots"], 0);
        assert_eq!(first["heldSompi"], 16000);
        let prior = fork.state.checked_resting_bid(p, model, a, h(610)).unwrap().unwrap();
        assert_eq!(prior["lastPriority"], first["priority"]);
        assert_eq!(prior["grossSompi"], 35000);
        assert_eq!(prior["remainingLots"], 2);
        assert!(fork.state.checked_resting_bid(p, model, s, h(610)).unwrap().is_none());
        assert!(fork.state.checked_resting_bid(p, h(99), a, h(610)).unwrap().is_none());
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, false, 75, 1, 3), s, h(611)).unwrap();
        checkpoint::check_replay(&fork.state, ctx(16), &fork.entries).unwrap();
        let root = fork.state.state_root();
        let later = fork.state.checked_auction_order(p, h(610)).unwrap();
        assert_eq!(later["executionSplit"], serde_json::json!({
            "takerLots":5, "makerLots":1, "takerGrossSompi":35000, "makerGrossSompi":8000,
            "postedLots":2, "selfPreventedLots":0, "priceImprovementSompi":5000, "postedSompi":16000
        }));
        assert_eq!(later["heldSompi"], 8000);
        assert_eq!(later["grossSompi"], 43000);
        assert_eq!(later["fills"][2]["block"], later["fills"][0]["block"]);
        {
            // The original price improvement was a separate fee leg.
            // Only the final resting lot belongs to the cancel refund.
            let mut closing = TransitionBuilder::new(&fork.state, &params, false, false, false, false, &extras);
            advance_selected(&views, &mut closing, &ctx(18), p, 501 + SWITCH_MS).unwrap();
            let cancel = order(Side::Cancel { period: CONTINUOUS, target: h(610), nonce: 2 });
            accept_order(&mut closing, &ctx(18), cancel, a, h(612)).unwrap();
            checkpoint::check_replay(&closing.state, ctx(18), &closing.entries).unwrap();
            let queue = palw_model_refund_payout_key_v1(&h(610));
            assert_eq!(closing.state.pending_payout(&queue).unwrap().amount, 8000);
            let closed = closing.state.checked_auction_order(p, h(610)).unwrap();
            assert_eq!(closed["priceImprovementSompi"], 5000);
            assert_eq!(closed["releasedSompi"], 13000);
            for (payload, amount) in [(a, 13000), (s, 8000)] {
                let mut broken = closing.state.clone();
                broken.pending_payouts.insert(queue, PalwPayoutV2 { payload, amount });
                assert!(broken.checked_auction_order(p, h(610)).is_err());
                assert!(broken.continuous_order_snapshot(p, h(610), u64::MAX).is_err());
            }
        }
        assert_eq!(fork.state.state_root(), root);
        // Even matching copies do not explain a gap in the taker's indices.
        change_fill_index(&mut fork.state, h(56), h(610), 2);
        assert!(fork.state.checked_auction_order(p, h(610)).is_err());
    }
    {
        // Self-prevention at the first resting ask releases the entire
        // incoming reservation. No part was posted or saved on the price.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 80, 2, 3), s, h(620)).unwrap();
        let prevented = fork.state.checked_auction_order(p, h(620)).unwrap();
        assert_eq!(prevented["status"], "self-match-prevented");
        assert_eq!(prevented["releasedSompi"], 16000);
        assert_eq!(prevented["executionSplit"]["selfPreventedLots"], 2);
        assert_eq!(prevented["executionSplit"]["postedSompi"], 0);
        assert_eq!(prevented["executionSplit"]["priceImprovementSompi"], 0);
    }
    {
        // Sell one lot to the better foreign bid, then encounter our own
        // bid. Only the unsold lot returns, and the old orders survive.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 69, 1, 1), a, h(621)).unwrap();
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 68, 1, 3), s, h(622)).unwrap();
        let before = fork.state.moe3_wallet_atoms(model, s);
        accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, false, 68, 2, 4), s, h(623)).unwrap();
        let sale = fork.state.checked_auction_order(p, h(623)).unwrap();
        assert_eq!(sale["status"], "self-match-prevented");
        assert_eq!(sale["filledLots"], 1);
        assert_eq!(sale["fills"][0]["maker"], serde_json::json!(h(621)));
        assert_eq!(sale["releasedAtoms"], "1");
        assert_eq!(sale["heldAtoms"], "0");
        assert_eq!(sale["executionSplit"]["selfPreventedLots"], 1);
        assert_eq!(fork.state.checked_auction_order(p, h(622)).unwrap()["status"], "resting");
        assert_eq!(fork.state.moe3_wallet_atoms(model, s), before - 1);
        assert_eq!(reservations::balances(&fork.state, model, s).unwrap().1, 5);
    }
    {
        // Three independent takers hit the same resting maker in a block.
        // The first and third fills are byte-identical; both must count.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        for n in 1..=3 {
            accept_order(&mut fork, &ctx(16), limit(CONTINUOUS, true, 70, 1, n), a, h(600 + n)).unwrap();
        }
        let validate = |s: &PalwChainStateV2| check_snapshot(db(s).unwrap(), &BTreeSet::new(), None).unwrap();
        validate(&fork.state);
        // 975 + 3 * 350 + (332 + 333 + 332) = 3022.
        let maker = fork.state.checked_auction_order(p, h(55)).unwrap();
        assert_eq!(maker["feeSompi"], 997);
        assert_eq!(maker["sellerNetSompi"], 18953);
        assert_eq!(maker["executionSplit"]["postedAtoms"], "3");
        assert_eq!(maker["executionSplit"]["takerSellerNetSompi"], 0);
        assert_eq!(maker["executionSplit"]["makerSellerNetSompi"], 18953);
        for (index, burn) in [332, 333, 332].into_iter().enumerate() {
            let fill = &maker["fills"][index];
            assert_eq!(fill["priceSompi"], 6650);
            assert_eq!(fill["sellerBurnSompi"], burn);
            assert_eq!(fill["buyerBurnSompi"], 350);
            assert_eq!(fill["tradeSequence"], index as u64 + 3);
            assert_eq!(fill["tradeIndex"], 0);
            assert_eq!(fork.state.checked_auction_order(p, h(601 + index as u64)).unwrap()["fills"][0], *fill);
        }
        // Swap the first two carries in both mirrors. All totals and
        // per-fill fee bounds still hold, but the chronology is wrong.
        let mut shifted = fork.state.clone();
        for (x, y) in [(55, 601), (601, 55), (55, 602), (602, 55)] {
            let key = [TRADE, h(x).as_byte_slice(), h(y).as_byte_slice()].concat();
            let raw = shifted.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE, key)).unwrap();
            let mut row: (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(raw).unwrap();
            row.4.burn = if x == 601 || y == 601 { 683 } else { 682 };
            row.4.proceeds = row.4.paid - row.4.burn;
            *raw = borsh::to_vec(&row).unwrap();
        }
        assert!(shifted.checked_auction_order(p, h(55)).is_err());
        advance_selected(&views, &mut fork, &ctx(18), p, 501 + SWITCH_MS).unwrap();
        assert_eq!(fork.state.mdc_trial().unwrap().unwrap().credit(), (2417, 0, 0, 3));
        validate(&fork.state);
    }
    {
        let route = db(&b.state).unwrap();
        let targets = BTreeMap::from([(model, (2, Creator::Genesis)), (h(80), (9, Creator::LegacyRegistered))]);
        let staged = independent::load_markets(route, p, &targets).unwrap();
        let before = b.state.state_root();
        let apply = |mut books: Books| {
            let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
            accept_cached(&mut fork, &ctx(16), limit(CONTINUOUS, true, 80, 2, 1), a, h(57), &mut books).unwrap();
            (
                fork.state.state_root(),
                fork.state.moe3_wallet_atoms(model, s),
                fork.state.moe3_wallet_atoms(model, a),
                fork.state.auction_status(Some(h(55))).unwrap(),
                fork.state.auction_status(Some(h(57))).unwrap(),
            )
        };
        let serial = apply(Books::new());
        assert_ne!(serial.0, before);
        assert_eq!(apply(staged.clone()), serial);
        for (id, (rank, who)) in targets {
            assert_eq!(staged[&id], continuous::load(route, p, id, rank, who).unwrap());
        }
        let invalid = BTreeMap::from([(model, (1, Creator::Genesis))]);
        assert!(independent::load_markets(route, p, &invalid).is_err());
    }
    accept_cached(&mut b, &ctx(16), limit(CONTINUOUS, true, 80, 2, 1), a, h(57), &mut cache).unwrap();
    check_depth(&b.state);
    assert_eq!(cache[&model], continuous::load(db(&b.state).unwrap(), p, model, 3, Creator::Genesis).unwrap());
    assert_eq!(b.state.auction_status(Some(h(55))).unwrap()["order"]["remainingLots"], 1);
    assert_eq!(b.state.auction_status(Some(h(57))).unwrap()["order"]["releasedSompi"], 2000);
    assert_eq!(b.state.checked_auction_order(p, h(57)).unwrap()["priceImprovementSompi"], 2000);
    assert_eq!(b.state.moe3_market(model), Some(market));
    {
        let mut corrupt = db(&b.state).unwrap().clone();
        let key = [TRADE, h(55).as_byte_slice(), h(57).as_byte_slice()].concat();
        assert!(corrupt.aux.remove(&(TABLE, key)).is_some());
        assert!(check_snapshot(&corrupt, &BTreeSet::new(), None).is_err());
        let mut corrupt = db(&b.state).unwrap().clone();
        // Corrupt both mirror copies identically, preserving the paid sum,
        // seller proceeds and all order-level fields.
        for wrong_split in [true, false] {
            let mut altered = corrupt.clone();
            for (l, r) in [(55, 57), (57, 55)] {
                let k = [TRADE, h(l).as_byte_slice(), h(r).as_byte_slice()].concat();
                let bytes = altered.aux.get_mut(&(TABLE, k)).unwrap();
                let mut row: (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(bytes).unwrap();
                if wrong_split {
                    row.4.burn -= 1;
                    row.4.creator += 1;
                } else {
                    row.3 = 1;
                }
                *bytes = borsh::to_vec(&row).unwrap();
            }
            assert!(check_snapshot(&altered, &BTreeSet::new(), None).is_err());
        }
        let mut hst: History = read(&corrupt, HISTORY, h(57)).unwrap().unwrap();
        hst.1.3 += 1;
        corrupt.aux.insert((TABLE, index(HISTORY, h(57))), borsh::to_vec(&hst).unwrap());
        assert!(check_snapshot(&corrupt, &BTreeSet::new(), None).is_err());
    }
    check_pending_clob_burn(db(&b.state).unwrap());
    let mid = b.state.state_root();
    let partial_seller = b.state.checked_auction_order(p, h(55)).unwrap();
    let partial_book = b.state.continuous_owner_orders(p, model, s).unwrap();
    let original = partial_book.iter().find(|item| item["orderId"] == serde_json::json!(h(55))).unwrap();
    assert_eq!(original["remainingLots"], "1");
    assert_schedule_rebuild(&b.state);
    {
        let route = db(&b.state).unwrap();
        let bytes = borsh::to_vec(route).unwrap();
        let decoded: Route = borsh::from_slice(&bytes).unwrap();
        assert_eq!(decoded.market_schedule, route.market_schedule);
        assert_eq!(borsh::to_vec(&decoded).unwrap(), bytes);
        let page = route.rows_page_v1(None, usize::MAX);
        assert!(page.next.is_none());
        let served = Route::from_served_rows_v1(
            &borsh::to_vec(&route.header).unwrap(), page.rows, &route.ledger_root(), &route.aux_root(),
        ).unwrap();
        assert_eq!(served.market_schedule, route.market_schedule);
        assert_eq!(served.aux_root(), route.aux_root());
        for restored in [decoded, served] {
            let mut snapshot = b.state.clone();
            snapshot.kernel_route = Some(restored);
            assert_eq!(snapshot.continuous_owner_orders(p, model, s).unwrap(), partial_book);
        }
    }
    let bytes = borsh::to_vec(&b.entries).unwrap();
    #[cfg(not(target_arch = "wasm32"))]
    super::super::storage_tests::reopen(&initial, initial.state_root(), mid, &bytes);
    let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&bytes).unwrap();
    for e in journal[split..].iter().rev() {
        apply_delta_entry(&mut b.state, e, true).unwrap();
    }
    assert_eq!(b.state.state_root(), root);
    assert_schedule_rebuild(&b.state);
    assert_eq!(open_count(&b.state), 2);
    for e in &journal[split..] {
        apply_delta_entry(&mut b.state, e, false).unwrap();
    }
    check_depth(&b.state);
    assert_eq!(b.state.state_root(), mid);
    assert_schedule_rebuild(&b.state);
    assert_eq!(b.state.checked_auction_order(p, h(55)).unwrap(), partial_seller);
    assert_eq!(b.state.continuous_owner_orders(p, model, s).unwrap(), partial_book);
    advance_selected(&views, &mut b, &ctx(18), p, 501 + SWITCH_MS).unwrap();
    {
        // The existing maker must be removed before the cross. Cancelling
        // a same-block order cannot consume its owner's nonce.
        let mut fork = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
        // Two transaction carriers share the book. The third source
        // cannot cancel the maker or spend the same buyer nonce first.
        let sources = Sources::Merged(BTreeSet::from([h(2002), h(2003)]));
        let act = |order, payer, n, source| {
            AcceptedOrder(AuthenticatedAction::Trade { order, payer, txid: h(n) }, None).with_source(h(source))
        };
        let instructions = [
            act(limit(CONTINUOUS, true, 70, 1, 2), a, 74, 2001),
            act(limit(CONTINUOUS, true, 70, 1, 2), a, 70, 2003),
            act(order(Side::Cancel { target: h(55), period: CONTINUOUS, nonce: 3 }), s, 75, 2001),
            act(order(Side::Cancel { target: h(70), period: CONTINUOUS, nonce: 2 }), a, 71, 2003),
            act(order(Side::Cancel { target: h(55), period: CONTINUOUS, nonce: 3 }), s, 72, 2002),
            act(limit(CONTINUOUS, false, 71, 1, 4), s, 73, 2002),
        ];
        let seen: Vec<_> = ordered(&instructions, false).map(|item| {
            let AuthenticatedAction::Trade { txid, .. } = item.0 else { panic!() };
            txid
        }).collect();
        assert_eq!(seen, [h(75), h(71), h(72), h(74), h(70), h(73)]);
        fold_with_sources(&mut fork, &ctx(18), &instructions, &sources).unwrap();
        let returned = fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(74))).unwrap();
        assert_eq!((returned.payload, returned.amount), (a, 7_000));
        assert!(fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(75))).is_none());
        assert_eq!(fork.state.auction_status(Some(h(55))).unwrap()["order"]["status"], "cancelled");
        let cancelled = fork.state.continuous_order_snapshot(p, h(55), u64::MAX).unwrap().unwrap();
        assert_eq!(cancelled["status"], "cancelled");
        assert_eq!(cancelled["heldAtoms"], "0");
        assert_eq!(cancelled["remainingLots"], "0");
        assert_eq!(cancelled["unfilledLots"], "1");
        assert_eq!(cancelled["releasedAtoms"], "1");
        let closed = fork.state.checked_auction_order(p, h(55)).unwrap();
        assert_eq!(closed["fills"], partial_seller["fills"]);
        assert_eq!(closed["releasedAtoms"], "1");
        let mut broken = fork.state.clone();
        broken.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, s)), borsh::to_vec(&market.holders).unwrap());
        assert!(broken.checked_auction_order(p, h(55)).is_err());
        assert_eq!(b.state.checked_auction_order(p, h(55)).unwrap(), partial_seller);
        assert_eq!(cancelled["cancelTransaction"], serde_json::json!(h(72)));
        assert_eq!(cancelled["cancelBlock"], serde_json::json!(ctx(18).block));
        assert!(cancelled["expiresMs"].is_null());
        assert!(cancelled["deadlineDaa"].is_null());
        assert_eq!(fork.state.auction_status(Some(h(56))).unwrap()["order"]["remainingLots"], 1);
        assert_eq!(fork.state.auction_status(Some(h(70))).unwrap()["order"]["status"], "filled");
        check_depth(&fork.state);
        assert_eq!(fork.state.moe3_next_nonce(model, s).unwrap(), 5);
        check_snapshot(db(&fork.state).unwrap(), &BTreeSet::new(), Some(&fork.state.pending_payouts)).unwrap();
    }
    let before = b.state.mdc_trial().unwrap().unwrap().credit();
    // Auction 975 + first continuous taker 700 + 665.
    assert_eq!(before, (1872, 0, 0, 0));
    accept_order(&mut b, &ctx(18), limit(CONTINUOUS, true, 70, 2, 2), a, h(58)).unwrap();
    assert_eq!(b.state.auction_status(Some(h(55))).unwrap()["order"]["status"], "filled");
    assert_eq!(b.state.continuous_order_snapshot(p, h(55), u64::MAX).unwrap().unwrap()["status"], "filled");
    for id in [h(55), h(58)] {
        let multi = b.state.continuous_order_snapshot(p, id, u64::MAX).unwrap().unwrap();
        assert_eq!(multi.get("singleFill"), Some(&serde_json::Value::Null));
    }
    assert_eq!(b.state.auction_status(Some(h(56))).unwrap()["order"]["remainingLots"], 1);
    let unconfirmed = b.state.state_root();
    let buyer = b.state.checked_auction_order(p, h(58)).unwrap();
    assert_eq!(buyer["fills"][0]["tradeIndex"], 0);
    assert_eq!(buyer["fills"][1]["tradeIndex"], 1);
    assert_eq!(buyer["fills"][0]["tradeSequence"], buyer["fills"][1]["tradeSequence"]);
    let boundary = b.entries.len();
    check_snapshot(db(&b.state).unwrap(), &BTreeSet::new(), None).unwrap();
    advance_selected(&views, &mut b, &ctx(20), p, 501 + SWITCH_MS + 30_000).unwrap();
    let expired = b.state.checked_auction_order(p, h(56)).unwrap();
    assert_eq!(expired["status"], "expired");
    assert_eq!(expired["remainingLots"], 0);
    assert_eq!(expired["unfilledLots"], 1);
    assert_eq!(expired["releasedAtoms"], "1");
    assert_eq!(expired["executionSplit"]["postedAtoms"], "2");
    assert_eq!(expired["executionSplit"]["selfPreventedLots"], 0);
    assert!(expired["cancelTransaction"].is_null());
    assert_eq!(open_count(&b.state), 0);
    check_depth(&b.state);
    assert_eq!(b.state.moe3_wallet_atoms(model, s), 95);
    assert_eq!(b.state.moe3_wallet_atoms(model, a), 5);
    assert_eq!(b.state.moe3_market(model), Some(market));
    // The next taker crosses two makers. Each seller contributes 332,
    // the buyer 700. The final division of 4 * (2340 + 1364) leaves 1.
    let confirmed = b.state.state_root();
    let credit = |s: &PalwChainStateV2| s.mdc_trial().unwrap().unwrap().credit();
    assert_eq!(credit(&b.state), (2963, 0, 0, 1));
    {
        // Keep the number of receipts, the confirmed total and the head
        // unchanged while moving one sompi between the two takers.
        let mut shifted = db(&b.state).unwrap().clone();
        for n in [16, 18] {
            let (k, mut row) = entries(&shifted, CLOSE)
                .find_map(|(k, raw)| {
                    let row: Receipt = borsh::from_slice(raw).unwrap();
                    (row.0.0 == ctx(n).block && row.0.2 == CONTINUOUS).then(|| (id(k).unwrap(), row))
                })
                .unwrap();
            row.1.3 = if n == 16 { row.1.3 - 1 } else { row.1.3 + 1 };
            shifted.aux.insert((TABLE, index(CLOSE, k)), borsh::to_vec(&row).unwrap());
        }
        mdc::restore(&shifted, shifted.aux_row(TABLE, CLOCK)).unwrap();
        assert!(check_snapshot(&shifted, &BTreeSet::new(), None).is_err());
    }
    let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[boundary..]).unwrap()).unwrap();
    for entry in delta.iter().rev() {
        apply_delta_entry(&mut b.state, entry, true).unwrap();
    }
    assert_eq!(b.state.state_root(), unconfirmed);
    assert_schedule_rebuild(&b.state);
    assert_eq!(credit(&b.state), before);
    check_snapshot(db(&b.state).unwrap(), &BTreeSet::new(), None).unwrap();
    for entry in &delta {
        apply_delta_entry(&mut b.state, entry, false).unwrap();
    }
    assert_eq!(b.state.state_root(), confirmed);
    assert_schedule_rebuild(&b.state);
    assert_eq!(credit(&b.state), (2963, 0, 0, 1));
    check_snapshot(db(&b.state).unwrap(), &BTreeSet::new(), Some(&b.state.pending_payouts)).unwrap();
}

fn expiry_inventory() -> (PalwChainStateV2, BTreeMap<Hash64, (Listing, Listing)>) {
    let h = Hash64::from_u64_word;
    let p = profile();
    let mut selected = PalwChainStateV2::genesis();
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 20, burned: 0 });
    let listing = Listing::new(h(11), h(12), SWITCH_MS).unwrap();
    let active = BTreeMap::from([(listing.model, (listing, listing.advance(SWITCH_MS + 1, |_| None).unwrap()))]);
    let run = Listing::new(h(20), h(21), 0).unwrap().advance(SWITCH_MS, |_| None).unwrap();
    let mut changes = reservations::Changes::new();
    for i in 1..=8u64 {
        let key = h(i);
        let (model, period, deadline) = if i == 2 || i == 6 {
            let rank: Rank = (i, 3, 0);
            route.aux.insert((TABLE, index(RANK, key)), borsh::to_vec(&rank).unwrap());
            (run.model, CONTINUOUS, 20)
        } else {
            // These DAA deadlines have already passed. Auction holds still
            // retire only at their own close.
            (listing.model, slot(listing), 18)
        };
        let row: Pending = ((model, h(80), period, true), (100, 3, 10000, SWITCH_MS + 1), (deadline, false));
        reservations::rebuild(&mut changes, p, row).unwrap();
        route.aux.insert((TABLE, index(OPEN, key)), borsh::to_vec(&row).unwrap());
    }
    for (k, value) in changes {
        route.aux.insert((TABLE, k), borsh::to_vec(&value).unwrap());
    }
    let view: Clock = (0, SWITCH_MS + 1, p);
    let live: State = (run, 6);
    route.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&view).unwrap());
    route.aux.insert((TABLE, index(RUN, run.model)), borsh::to_vec(&live).unwrap());
    route.rebuild_market_schedule().unwrap();
    selected.kernel_route = Some(route);
    (selected, active)
}

#[test]
fn sparse_rank_scan_skips_unsettled_auctions_and_preserves_open_id_order() {
    let (selected, mut active) = expiry_inventory();
    let route = db(&selected).unwrap();
    let scan = |updates: &BTreeMap<_, _>| {
        let mut visited = Vec::new();
        expiry::visit(&selected, profile(), updates, |key, row| {
            visited.push((key, row));
            Ok(())
        }).unwrap();
        visited
    };
    let pending: Vec<_> = entries(route, OPEN).map(|(k, v)| (id(k).unwrap(), decode(v).unwrap())).collect();
    let filtered: Vec<_> = pending.iter().copied().filter(|(_, row)| row.0.2 == CONTINUOUS).collect();
    assert_eq!(filtered.len(), 2);
    assert_eq!(scan(&active), filtered);
    let (old, next) = active.values_mut().next().unwrap();
    *next = old.advance(SWITCH_MS + ROUND_MS, |_| None).unwrap();
    assert_eq!(scan(&active), pending);
}

#[test]
fn sparse_rank_scan_refuses_missing_or_misdirected_ranks_and_incorrect_market_lots() {
    let h = Hash64::from_u64_word;
    let (selected, active) = expiry_inventory();
    for mode in 0..4 {
        let mut changed = selected.clone();
        let route = changed.kernel_route.as_mut().unwrap();
        let rank = route.aux.remove(&(TABLE, index(RANK, h(2)))).unwrap();
        match mode {
            0 => (),
            1 => { route.aux.insert((TABLE, index(RANK, h(3))), rank); }
            2 => {
                route.aux.insert((TABLE, index(RANK, h(2))), rank);
                let market = [reservations::MARKET, h(20).as_byte_slice()].concat();
                route.aux.insert((TABLE, market), borsh::to_vec(&(0u64, 7u64, 0u128)).unwrap());
            }
            _ => { route.aux.insert((TABLE, index(RANK, h(2))), vec![0]); }
        }
        assert!(expiry::visit(&changed, profile(), &active, |_, _| Ok(())).is_err());
    }
}

#[test]
fn restored_deadline_and_replayed_expiry_use_the_two_inclusive_clocks() {
    let h = Hash64::from_u64_word;
    let (mut selected, _) = expiry_inventory();
    let route = db(&selected).unwrap();
    let key = h(2);
    let row: Pending = read(route, OPEN, key).unwrap().unwrap();
    check_deadlines(route, profile(), 20).unwrap();
    assert!(check_deadlines(route, profile(), 21).is_err());
    let point = |daa_score| PalwBlockContextV2 { block: h(101), daa_score, blue_score: 10, subsidy: 0 };
    let history: History = ((h(20), h(80), true, 100), (3, 0, 0, 30000, 0), (0, 0, 2, 3));
    let route = selected.kernel_route.as_mut().unwrap();
    route.aux.remove(&(TABLE, index(OPEN, key)));
    route.aux.remove(&(TABLE, index(RANK, key)));
    route.aux.insert((TABLE, index(HISTORY, key)), borsh::to_vec(&history).unwrap());
    assert!(check_replayed_expiry(&selected, point(20), key, row, true).is_err());
    check_replayed_expiry(&selected, point(21), key, row, true).unwrap();
    assert!(check_replayed_expiry(&selected, point(21), key, row, false).is_err());
    let mut expired = row;
    expired.1.3 -= 1;
    check_replayed_expiry(&selected, point(20), key, expired, true).unwrap();
    expired.1.1 -= 1;
    assert!(check_replayed_expiry(&selected, point(20), key, expired, true).is_err());
}

fn assert_schedule_rebuild(selected: &PalwChainStateV2) {
    let route = db(selected).unwrap();
    let bytes = borsh::to_vec(route).unwrap();
    let mut copy = route.clone();
    copy.market_schedule = Default::default();
    assert_eq!(borsh::to_vec(&copy).unwrap(), bytes);
    assert_eq!(copy.aux_root(), route.aux_root());
    copy.rebuild_market_schedule().unwrap();
    assert_eq!(copy.market_schedule, route.market_schedule);
}

#[test]
fn selected_schedule_visits_only_due_orders_in_original_order_once() {
    let (selected, mut active) = expiry_inventory();
    let r = db(&selected).unwrap();
    let check_due = |updates: &BTreeMap<Hash64, (Listing, Listing)>, now, daa| {
        let mut seen = Vec::new();
        expiry::visit_due(&selected, profile(), updates, now, daa, |id, row| {
            seen.push((id, row));
            Ok(())
        }).unwrap();
        let mut oracle = Vec::new();
        for (k, raw) in entries(r, OPEN) {
            let row = decode(raw).unwrap();
            let due = if let Some((old, new)) = updates.get(&row.0.0) {
                old.settled != new.settled
            } else {
                let (clock, _): State = read(r, RUN, row.0.0).unwrap().unwrap();
                row.1.3 < now - clock.opened || row.2.0 < daa
            };
            if due {
                oracle.push((id(k).unwrap(), row));
            }
        }
        assert_eq!(seen, oracle);
        seen.len()
    };
    assert_eq!(check_due(&active, SWITCH_MS + 1, 20), 0);
    assert_eq!(check_due(&active, SWITCH_MS + 2, 20), 2);
    assert_eq!(check_due(&active, SWITCH_MS + 1, 21), 2);
    assert_eq!(check_due(&active, SWITCH_MS + 2, 21), 2);
    let (old, next) = active.values_mut().next().unwrap();
    *next = old.advance(SWITCH_MS + ROUND_MS, |_| None).unwrap();
    assert_eq!(check_due(&active, SWITCH_MS + ROUND_MS, 21), 8);
}

#[test]
fn derived_schedule_survives_reversed_delta_and_rejects_changed_deadlines() {
    let h = Hash64::from_u64_word;
    let (mut selected, _) = expiry_inventory();
    let r = db(&selected).unwrap();
    let original = r.market_schedule.clone();
    let row: Pending = read(r, OPEN, h(2)).unwrap().unwrap();
    let mut residual = row;
    residual.1.1 -= 1;
    let change = |next: Option<Pending>| PalwDeltaEntryV2::KernelRouteRow {
        table: TABLE,
        key: index(OPEN, h(2)),
        old: Some(borsh::to_vec(&row).unwrap()),
        new: next.map(|v| borsh::to_vec(&v).unwrap()),
    };
    let partial = change(Some(residual));
    apply_delta_entry(&mut selected, &partial, false).unwrap();
    assert_eq!(db(&selected).unwrap().market_schedule, original);
    apply_delta_entry(&mut selected, &partial, true).unwrap();
    let remove = change(None);
    apply_delta_entry(&mut selected, &remove, false).unwrap();
    assert_ne!(db(&selected).unwrap().market_schedule, original);
    assert_schedule_rebuild(&selected);
    apply_delta_entry(&mut selected, &remove, true).unwrap();
    assert_eq!(db(&selected).unwrap().market_schedule, original);
    residual.2.0 += 1;
    assert!(apply_delta_entry(&mut selected, &change(Some(residual)), false).is_err());
    assert_eq!(db(&selected).unwrap().market_schedule, original);
    assert_schedule_rebuild(&selected);
}

#[test]
fn selected_schedule_rebuilds_from_unordered_markets_and_saturates_unreachable_deadline() {
    let h = Hash64::from_u64_word;
    let (mut selected, active) = expiry_inventory();
    let r = selected.kernel_route.as_mut().unwrap();
    let mut later = read::<Pending>(r, OPEN, h(2)).unwrap().unwrap();
    later.0.0 = h(23);
    later.1.3 = u64::MAX;
    later.2.0 = u64::MAX;
    let run = Listing::new(h(23), h(31), 5).unwrap().advance(SWITCH_MS + 5, |_| None).unwrap();
    r.aux.insert((TABLE, index(RUN, h(23))), borsh::to_vec(&(run, 9u64)).unwrap());
    r.aux.insert((TABLE, index(OPEN, h(2))), borsh::to_vec(&later).unwrap());
    assert!(check_deadlines(r, profile(), 20).is_err());
    r.rebuild_market_schedule().unwrap();
    check_deadlines(r, profile(), 20).unwrap();
    let mut keys = Vec::new();
    expiry::visit_due(&selected, profile(), &active, u64::MAX, u64::MAX, |key, _| {
        keys.push(key);
        Ok(())
    }).unwrap();
    assert_eq!(keys, [h(6)]);
}

#[test]
fn owner_index_reconciles_cross_market_cash_and_exact_lots_before_reporting() {
    let h = Hash64::from_u64_word;
    let (mut selected, _) = expiry_inventory();
    let (owner, model, listing) = (h(80), h(20), h(11));
    // Two resting bids plus six bids in a different, still-open auction.
    let r = selected.kernel_route.as_mut().unwrap();
    // All eight OPEN rows have the creator leg disabled at book opening.
    r.aux.insert((TABLE, BURN_ONLY.to_vec()), borsh::to_vec(&profile().activation_daa).unwrap());
    for i in [2u64, 6] {
        let history: History = ((model, owner, true, 100), (3, 0, 0, 0, 0), (0, 0, i, 0));
        r.aux.insert((TABLE, index(HISTORY, h(i))), borsh::to_vec(&history).unwrap());
    }
    let own = selected.continuous_owner_orders(profile(), model, owner).unwrap();
    assert_eq!(own.len(), 2);
    assert_eq!(own[0]["orderId"], serde_json::json!(h(2)));
    assert_eq!(own[1]["orderId"], serde_json::json!(h(6)));
    assert_eq!(reservations::balances(&selected, model, owner).unwrap(), (240_000, 0));
    assert!(selected.continuous_owner_orders(profile(), model, h(81)).unwrap().is_empty());
    let mut unpinned = selected.clone();
    unpinned.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, BURN_ONLY.to_vec())).unwrap();
    assert!(unpinned.continuous_owner_orders(profile(), model, owner).is_err());
    // A bid-lot discrepancy preserves aggregate cash and can pass the
    // one-tick floor on both markets. Require the exact signed quantities.
    for (market, incorrect) in [(model, 5u64), (listing, 17u64)] {
        let account = [reservations::ACCOUNT, market.as_byte_slice(), owner.as_byte_slice()].concat();
        let mut bad = selected.clone();
        bad.kernel_route.as_mut().unwrap().aux.insert((TABLE, account), borsh::to_vec(&(incorrect, 0u64, 0u128)).unwrap());
        assert_eq!(reservations::balances(&bad, model, owner).unwrap(), (240_000, 0));
        assert!(bad.continuous_owner_orders(profile(), model, owner).is_err());
    }
}

#[test]
fn owner_index_follows_selected_originals_and_rejects_in_place_owner_change() {
    let h = Hash64::from_u64_word;
    let (mut selected, _) = expiry_inventory();
    let route = selected.kernel_route.as_mut().unwrap();
    let row: Pending = read(route, OPEN, h(2)).unwrap().unwrap();
    let mut changed = row;
    changed.0.1 = h(81);
    let key = (TABLE, index(OPEN, h(2)));
    let bytes = borsh::to_vec(&changed).unwrap();
    let before = route.market_schedule.clone();
    assert!(route.update_market_schedule(&key, Some(&bytes)).is_err());
    assert_eq!(route.market_schedule, before);
    route.aux.insert(key, bytes);
    assert!(check_deadlines(route, profile(), 20).is_err());
    route.rebuild_market_schedule().unwrap();
    for owner in [h(80), h(81), h(82)] {
        let expected: Vec<_> = entries(route, OPEN)
            .map(|(k, raw)| (id(k).unwrap(), decode(raw).unwrap()))
            .filter(|(_, row)| row.0.1 == owner)
            .collect();
        let actual = expiry::owner_orders(route, profile(), owner).unwrap().collect::<ResultV<Vec<_>>>().unwrap();
        assert_eq!(actual, expected);
    }
    // A query for the moved order does not read another owner's original.
    route.aux.insert((TABLE, index(OPEN, h(3))), vec![0]);
    let actual = expiry::owner_orders(route, profile(), h(81)).unwrap().collect::<ResultV<Vec<_>>>().unwrap();
    assert_eq!(actual, [(h(2), changed)]);
    assert!(expiry::owner_orders(route, profile(), h(80)).unwrap().collect::<ResultV<Vec<_>>>().is_err());
}

// Component boundary after the award writer. Verify each native ALL and
// buyer funding output before exercising the existing selected book fixture.
// Block carriage and coinbase payout are separate integration checks.
impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn check_direct_award_sale_fixture(
        &self, model: Hash64, seller: Hash64, check_open: impl Fn(&PalwChainStateV2, u128),
    ) -> PalwChainStateV2 {
        use crate::{
            hashing::{
                sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
                sighash_type::SIG_HASH_ALL,
            },
            mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
            tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
        };
        use libcrux_ml_dsa::ml_dsa_87::portable as mldsa;
        let h = Hash64::from_u64_word;
        let p = profile();
        let mut initial = self.clone();
        initial.classes.insert(
            model,
            PalwClassStateV2 {
                artifact_root: model,
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        initial.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(b'z', model.as_byte_slice())), borsh::to_vec(&model).unwrap());
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 {
            batch_auction: Some(p),
            moe3_burn_only: true,
            current_protocol_cut: Some(1),
            ..Default::default()
        };
        let views: Vec<_> =
            (0..=16).map(|daa| PalwTransitionExtrasV1 { batch_protected_before: Some(daa), ..extras.clone() }).collect();
        let ctx = |n| PalwBlockContextV2 { block: h(200 + n), daa_score: n, blue_score: n, subsidy: 0 };
        let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
        advance_selected(&views, &mut b, &ctx(11), p, 112).unwrap();
        opened(&mut b, &ctx(12), model).unwrap();
        advance_selected(&views, &mut b, &ctx(12), p, 500).unwrap();
        advance_selected(&views, &mut b, &ctx(13), p, 500 + SWITCH_MS).unwrap();
        advance_selected(&views, &mut b, &ctx(16), p, 501 + SWITCH_MS).unwrap();
        let signed = |seed: u8, input, side| {
            let pair = mldsa::generate_key_pair([seed; 32]);
            let pk: &[u8; MLDSA87_PUBKEY_LEN] = pair.verification_key.as_ref();
            let owner = kaspa_hashes::blake2b_512_address_payload(pk);
            let order = Order { genesis: h(1), model, bond: None, deadline: 70, side };
            let gross = side.deposit().map_or(0, |(n, _)| n);
            let spk = p2pkh_mldsa87_spk(&owner.as_bytes());
            let mut outputs = Vec::new();
            if gross != 0 {
                outputs.push(TransactionOutput::new(gross, order.sink(owner)));
            }
            outputs.push(TransactionOutput::new(100_000, spk.clone()));
            let entry = UtxoEntry::new(gross + 200_000, spk, 7, false);
            let mut tx = Transaction::new(
                0,
                vec![TransactionInput::new(TransactionOutpoint::new(h(input), 0), vec![], 0, 1)],
                outputs,
                0,
                crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                order.payload(),
            );
            let digest = calc_mldsa87_signature_hash(
                &PopulatedTransaction::new(&tx, vec![entry.clone()]),
                0,
                SIG_HASH_ALL,
                &Mldsa87SigHashReusedValuesUnsync::new(),
            );
            let signature = mldsa::sign(&pair.signing_key, digest.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", [seed; 32]).unwrap();
            let script = &mut tx.inputs[0].signature_script;
            script.push(0x4d);
            script.extend_from_slice(&((MLDSA87_SIGNATURE_LEN + 1) as u16).to_le_bytes());
            script.extend_from_slice(signature.as_ref());
            script.extend_from_slice(&[SIG_HASH_ALL.to_u8(), 0x4d]);
            script.extend_from_slice(&(MLDSA87_PUBKEY_LEN as u16).to_le_bytes());
            script.extend_from_slice(pk);
            let rejected = |candidate: &Transaction, coin| {
                let invalid = PopulatedTransaction::new(candidate, vec![coin]);
                assert!(Order::accepted_for_market(&invalid, h(1), true, MarketMode::Listing).is_none());
            };
            let mut foreign = entry.clone();
            foreign.script_public_key = p2pkh_mldsa87_spk(&h(99).as_bytes());
            rejected(&tx, foreign);
            let mut wrong = tx.clone();
            wrong.inputs[0].signature_script[3] ^= 1;
            rejected(&wrong, entry.clone());
            wrong.inputs[0].signature_script.clear();
            rejected(&wrong, entry.clone());
            let populated = PopulatedTransaction::new(&tx, vec![entry]);
            let accepted = Order::accepted_for_market(&populated, h(1), true, MarketMode::Listing).unwrap();
            let AuthenticatedAction::Trade { order, payer, txid } = accepted.0 else { panic!() };
            assert_eq!(payer, owner);
            (order, payer, txid)
        };
        let limit = |buy, lots| Side::Limit {
            period: CONTINUOUS,
            buy,
            tick: 70,
            lots,
            nonce: 0,
            max_fee: 10_000,
            expires_ms: SWITCH_MS + 30_000,
        };
        let before = b.state.state_root();
        let cut = b.entries.len();
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 3);
        assert_eq!(b.state.moe3_next_nonce(model, seller).unwrap(), 0);
        let (ask, payer, maker) = signed(91, 500, limit(false, 2));
        assert_eq!(payer, seller);
        accept_order(&mut b, &ctx(16), ask, payer, maker).unwrap();
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 1);
        assert_eq!(reserved_wallet_atoms(&b.state, model, seller).unwrap(), 2);
        assert_eq!(b.state.moe3_wallet_status(model, seller).unwrap(), (true, 1));
        check_open(&b.state, 2);
        let (bid, buyer, taker) = signed(92, 501, limit(true, 1));
        accept_order(&mut b, &ctx(16), bid, buyer, taker).unwrap();
        assert_eq!(b.state.moe3_wallet_atoms(model, buyer), 1);
        assert_eq!(reserved_wallet_atoms(&b.state, model, seller).unwrap(), 1);
        check_open(&b.state, 1);
        let (cancel, signer, id) = signed(91, 502, Side::Cancel { period: CONTINUOUS, target: maker, nonce: 1 });
        accept_order(&mut b, &ctx(16), cancel, signer, id).unwrap();
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 2);
        assert_eq!(b.state.moe3_next_nonce(model, seller).unwrap(), 2);
        assert_eq!(reserved_wallet_atoms(&b.state, model, seller).unwrap(), 0);
        assert_eq!(
            b.state.pending_payouts_iter().filter(|(_, p)| p.payload == seller).map(|(_, p)| p.amount).collect::<Vec<_>>(),
            [6318]
        );
        b.state.check_position_supply().unwrap();
        let after = b.state.state_root();
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[cut..]).unwrap()).unwrap();
        checkpoint::check_replay(&b.state, ctx(16), &delta).unwrap();
        for e in delta.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 3);
        for e in &delta {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        assert_eq!(b.state.state_root(), after);
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 2);
        b.state
    }
}
