//! Provisional listing quote for one selected state. Use aggregated prices
//! without constructing an execution book or publishing individual orders.
use super::*;

type Prices = BTreeMap<u32, (u64, u64)>;

fn subtract(levels: &mut Prices, row: Pending) -> ResultV<()> {
    let (bids, asks) = levels.get_mut(&row.1.0).ok_or_else(bad)?;
    let side = if row.0.3 { bids } else { asks };
    *side = side.checked_sub(row.1.1).ok_or_else(bad)?;
    Ok(())
}

pub(super) fn selected(state: &PalwChainStateV2, clock: Listing, p: Profile) -> ResultV<(Creator, Option<u32>, u64)> {
    let daa = state.last_point().map_or(p.activation_daa, |point| point.daa_score);
    aggregate(state, clock, p, daa, false)?.ok_or_else(bad)
}

/// Apply the publication threshold *after* excluding expired originals.
/// This reads the model-local price and expiry indexes only at a sample.
pub(super) fn sample(state: &PalwChainStateV2, clock: Listing, p: Profile, daa: u64) -> ResultV<Option<(Option<u32>, u64)>> {
    Ok(aggregate(state, clock, p, daa, true)?.map(|(_, tick, lots)| (tick, lots)))
}

fn aggregate(
    state: &PalwChainStateV2,
    clock: Listing,
    p: Profile,
    daa: u64,
    suppress: bool,
) -> ResultV<Option<(Creator, Option<u32>, u64)>> {
    let r = db(state)?;
    let model = clock.model;
    let policy = pricing::policy(r, p, model, slot(clock))?;
    let market = state.read_moe3_market(model)?.ok_or_else(bad)?;
    let mut prices = Prices::new();
    reservations::visit_prices(state, model, p.rules(), |tick, buy, sell| {
        if !(policy.low..=policy.high).contains(&tick) {
            return Err(bad());
        }
        prices.insert(tick, (buy, sell));
        Ok(())
    })?;
    // OPEN is the only source of the two signed expiries. Read it once,
    // bounded across all markets. Every indexed lot must have a backing
    // order even if that order is no longer executable at the next close.
    let mut unseen = prices.clone();
    let mut owners = BTreeMap::new();
    let mut fee_contract = None;
    let start = u64::from(clock.settled) * ROUND_MS;
    let end = start + ROUND_MS;
    let mut visible = [BTreeSet::new(), BTreeSet::new()];
    for entry in expiry::market_orders(r, p, model)? {
        let (_, row) = entry?;
        let who = creator(r, row)?;
        if row.0.2 != slot(clock)
            || row.1.3 < start
            || fee_contract.replace(who).is_some_and(|old| old != who)
            || owners.insert(row.0.1, row.0.3).is_some_and(|buy| buy != row.0.3)
        {
            return Err(bad());
        }
        limit(row).checked(p.rules(), who).map_err(|_| bad())?;
        subtract(&mut unseen, row)?;
        // The exact close DAA is unknown. An already expired deadline
        // cannot recover on this branch. Both signed endpoints are inclusive.
        if row.1.3 < end || row.2.0 < daa {
            subtract(&mut prices, row)?;
        } else if suppress {
            visible[usize::from(row.0.3)].insert(row.0.1);
        }
    }
    if unseen.values().any(|&v| v != (0, 0)) {
        return Err(bad());
    }
    if suppress && visible.iter().any(|owners| owners.len() < 2) {
        return Ok(None);
    }
    prices.retain(|_, v| *v != (0, 0));
    let who = fee_contract.unwrap_or(fee::rate(r, model)?);
    let (tick, lots) = Book::indication_from_levels(p.rules(), policy, market, who, &prices).map_err(|_| bad())?;
    Ok(Some((who, tick, lots)))
}

#[test]
fn selected_indication_uses_both_inclusive_deadlines_and_keeps_holds() {
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_model_market_v1::moe3::MarketAmounts;
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    let h = Hash64::from_u64_word;
    let model = h(10);
    let policy = Policy { low: 95, reference: 100, high: 105, max_matches: 4 };
    let p = Profile {
        activation_daa: 10,
        max_step_ms: ROUND_MS,
        lot_atoms: 1,
        max_tick: 150,
        max_orders: 8,
        max_lots: 50,
        listing: Some(policy),
        mdc: None,
    };
    let clock = Listing::new(model, h(1), 0).unwrap();
    let close = clock.advance(ROUND_MS, |_| None).unwrap();
    let market =
        MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
    let mut state = PalwChainStateV2::genesis();
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 10, burned: 0 });
    r.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&(0u64, 0u64, p)).unwrap());
    r.aux.insert((TABLE, index(ACTIVE, model)), borsh::to_vec(&(clock, 0u64)).unwrap());
    r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&market).unwrap());
    r.aux.insert((TABLE, key(b'z', model.as_byte_slice())), h(1).as_byte_slice().to_vec());
    let rows = [
        (h(31), h(21), true, ROUND_MS, 20u64),
        (h(32), h(21), true, ROUND_MS, 21),
        (h(33), h(21), true, ROUND_MS - 1, 22),
        (h(34), h(22), false, ROUND_MS, 22),
        (h(35), h(22), false, ROUND_MS, 22),
    ];
    let mut book = restored(model, clock, p).unwrap();
    let mut index_rows = reservations::Changes::new();
    for (id, owner, buy, expires, deadline) in rows {
        let row: Pending = ((model, owner, slot(clock), buy), (100, 1, 10000, expires), (deadline, false));
        restore_order(&r, &mut book, clock, p, id, row).unwrap();
        reservations::rebuild(&mut index_rows, p, row).unwrap();
        r.aux.insert((TABLE, index(OPEN, id)), borsh::to_vec(&row).unwrap());
    }
    for (key, value) in &index_rows {
        r.aux.insert((TABLE, key.clone()), borsh::to_vec(value).unwrap());
    }
    r.rebuild_market_schedule().unwrap();
    state.kernel_route = Some(r);
    // A selected-branch rollback must recover the earlier quote.
    for (daa, lots) in [(20u64, 2u64), (21, 1), (22, 0), (23, 0), (20, 2)] {
        state.last_point = Some(PalwBlockContextV2 { block: h(daa), daa_score: daa, blue_score: daa, subsidy: 0 });
        let root = state.state_root();
        let expected = book
            .clear_listing(close, policy, market, Creator::Genesis, |id, _| {
                rows.iter().any(|&(key, _, _, _, deadline)| key == id && deadline >= daa)
            })
            .unwrap();
        assert_eq!(sample(&state, clock, p, daa).unwrap(), None);
        let quote = state.listing_status(model).unwrap();
        assert_eq!(quote["indication"]["tick"], serde_json::json!(expected.tick));
        assert_eq!(quote["indication"]["lots"], expected.matched + expected.pool_lots);
        assert_eq!(quote["indication"]["lots"], lots);
        assert_eq!(state.state_root(), root);
        assert_eq!(reservations::balances(&state, model, h(21)).unwrap(), (30000, 0));
        assert_eq!(reservations::balances(&state, model, h(22)).unwrap(), (0, 2));
    }
    // A signer must not rely on a stale or substituted listing band.
    let order = Order {
        genesis: h(1),
        model,
        bond: None,
        deadline: 20,
        side: Side::Limit {
            buy: true,
            period: slot(clock),
            tick: policy.low,
            lots: 1,
            max_fee: 10000,
            expires_ms: ROUND_MS,
            nonce: 1,
        },
    };
    let mut quote = state.listing_status(model).unwrap();
    assert!(state.listing_clock_allows(p, order, 20, &quote).unwrap());
    assert!(!state.listing_clock_allows(p, order, 21, &quote).unwrap());
    quote["priceBand"] = serde_json::json!([policy.low - 1, policy.high]);
    assert!(!state.listing_clock_allows(p, order, 20, &quote).unwrap());
    quote["priceBand"] = serde_json::json!([policy.low, policy.high]);
    quote["referenceTick"] = serde_json::json!(policy.reference + 1);
    assert!(!state.listing_clock_allows(p, order, 20, &quote).unwrap());

    // An orphaned expiry must not hide a mismatched depth index.
    state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(OPEN, h(33))));
    assert!(state.listing_status(model).is_err());
}
