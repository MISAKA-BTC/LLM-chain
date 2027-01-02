use super::*;
use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_model_market_v1::moe3::MarketAmounts};
fn h(i: u64) -> Hash64 {
    Hash64::from_u64_word(i)
}
fn profile() -> Profile {
    Profile {
        activation_daa: 1,
        max_step_ms: ROUND_MS,
        lot_atoms: 1,
        max_tick: 160,
        max_orders: 8,
        max_lots: 100,
        mdc: None,
        listing: Some(Policy { reference: 100, low: 95, high: 105, max_matches: 4 }),
    }
}
fn opening() -> (Route, Profile, Listing) {
    let mut r = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    let p = profile();
    let c = Listing::new(h(3), h(4), 0).unwrap();
    let first = Band { listing: c.listing, policy: p.listing.unwrap(), reserves: Some((950000, 100)), prefix: None, source: None };
    r.aux.insert((TABLE, row(BAND, c.model, 0)), borsh::to_vec(&first).unwrap());
    (r, p, c)
}
fn close_round(r: &mut Route, n: u8, blue: u64, tick: u32, qualified: bool) -> Hash64 {
    let (model, block, root) = (h(3), h(30 + u64::from(n)), h(70 + u64::from(n)));
    let id = receipt_id(block, model, u64::from(n), root);
    let receipt: Receipt = ((block, model, u64::from(n), root), (95 * u64::from(tick), 4, 0, 0, 0), h(22));
    let value = Deal { receipt: id, blue, qualified };
    r.aux.insert((TABLE, index(CLOSE, id)), borsh::to_vec(&receipt).unwrap());
    r.aux.insert((TABLE, row(DEAL, model, n)), borsh::to_vec(&value).unwrap());
    id
}
fn start(r: &mut Route, n: u8, anchor: Option<Anchor>) -> Band {
    let b = next_band(r, profile(), h(3), n, anchor).unwrap();
    r.aux.insert((TABLE, row(BAND, h(3), n)), borsh::to_vec(&b).unwrap());
    b
}

#[test]
fn latest_confirmed_receipt_moves_once_and_reorg_replaces_the_source() {
    let (mut r, p, c) = opening();
    let first = close_round(&mut r, 0, 11, 105, true);
    let same_height_other_branch = Some((h(99), 11));
    assert_eq!(start(&mut r, 1, same_height_other_branch).source, None);
    let second = close_round(&mut r, 1, 12, 95, true);
    let cut = Some((h(30), 11));
    let previous = start(&mut r, 2, cut);
    assert_eq!((previous.policy.reference, previous.source), (102, Some(first)));
    let bytes = borsh::to_vec(&previous).unwrap();
    assert_eq!(borsh::from_slice::<Band>(&bytes).unwrap(), previous);
    assert_eq!(start(&mut r, 3, cut).policy, previous.policy);
    let original = start(&mut r, 4, Some((h(31), 12)));
    assert_eq!((original.source, original.policy.reference), (Some(second), 100));
    assert_eq!(start(&mut r, 5, Some((h(33), 14))).policy, original.policy);
    assert_eq!(band(&r, c.model, 2).unwrap(), previous);
    let prior = r.aux.remove(&(TABLE, row(BAND, c.model, 4))).unwrap();
    assert_eq!(start(&mut r, 4, cut).policy.reference, 102);
    r.aux.insert((TABLE, row(BAND, c.model, 4)), prior);
    assert_eq!(next_band(&r, p, c.model, 4, Some((h(31), 12))).unwrap(), original);
}

#[test]
fn fourth_round_is_inclusive_and_older_receipts_expire_even_on_a_jump() {
    for (n, reference) in [(4, 102), (5, 100)] {
        let (mut r, _, _) = opening();
        close_round(&mut r, 0, 11, 105, true);
        for i in 1..n {
            assert_eq!(start(&mut r, i, None).policy.reference, 100);
            close_round(&mut r, i, 11 + u64::from(i), 95, false);
        }
        assert_eq!(start(&mut r, n, Some((h(90), 90))).policy.reference, reference);
    }
}

#[test]
fn two_sided_filled_owners_exclude_unfilled_orders_and_pool_volume() {
    let mut o = Owners::default();
    for (id, buy, lots) in [(1, true, 2), (1, true, 2), (2, true, 0), (3, false, 1), (4, false, 3)] {
        o.add(h(id), buy, lots).unwrap();
    }
    assert!(!o.qualified(4));
    o.add(h(2), true, 1).unwrap();
    assert!(!o.qualified(3));
    assert!(o.qualified(4));
    assert!(o.add(h(2), false, 1).is_err());
}

#[test]
fn quote_uses_latest_five_second_boundary_and_never_leaks_a_stale_sample() {
    let (mut r, _, mut c) = opening();
    for (ms, sample) in [(4999, 0), (5000, 5000), (5001, 5000), (14999, 10000)] {
        c.observed = ms;
        assert_eq!(display(&r, c).unwrap(), (None, sample, None));
    }
    let mut set = |ms, tick, lots| {
        let q: Quote = (ms, tick, lots);
        r.aux.insert((TABLE, index(QUOTE, c.model)), borsh::to_vec(&q).unwrap());
        display(&r, c)
    };
    assert_eq!(set(10000, None, 0).unwrap().2, Some((None, 0)));
    assert_eq!(set(10000, Some(105), 1).unwrap().2, Some((Some(105), 1)));
    assert!(set(5000, Some(100), 1).is_err());
    assert!(set(10000, Some(106), 1).is_err());
    assert!(set(10000, None, 1).is_err());
}

#[test]
fn valid_two_sided_orders_allow_a_published_zero_and_expiry_suppresses_it() {
    let build = |bid, ask| {
        let (mut r, p, c) = opening();
        let market =
            MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
        r.aux.insert((TABLE, key(b'n', c.model.as_byte_slice())), borsh::to_vec(&market).unwrap());
        r.aux.insert((TABLE, key(b'z', c.model.as_byte_slice())), h(1).as_byte_slice().to_vec());
        let mut changes = reservations::Changes::new();
        for i in 0..4 {
            let buy = i < 2;
            let order: Pending =
                ((c.model, h(60 + i), slot(c), buy), (if buy { bid } else { ask }, 1, 10000, ROUND_MS), (20 + i, false));
            reservations::rebuild(&mut changes, p, order).unwrap();
            r.aux.insert((TABLE, index(OPEN, h(40 + i))), borsh::to_vec(&order).unwrap());
        }
        for (k, value) in changes {
            r.aux.insert((TABLE, k), borsh::to_vec(&value).unwrap());
        }
        r.rebuild_market_schedule().unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(r);
        (state, p, c)
    };
    let (s, p, c) = build(95, 105);
    assert_eq!(indication::sample(&s, c, p, 20).unwrap(), Some((None, 0)));
    assert_eq!(indication::sample(&s, c, p, 21).unwrap(), None);
    let (s, p, c) = build(100, 100);
    assert_eq!(indication::sample(&s, c, p, 20).unwrap(), Some((Some(100), 2)));
}

#[test]
fn replay_requires_the_same_round_price_and_the_same_close_identity() {
    let (mut r, _, c) = opening();
    let point = PalwBlockContextV2 { block: c.listing, blue_score: 4, daa_score: 4, subsidy: 0 };
    let put = |key: Vec<u8>, value: Vec<u8>| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(value) };
    let a = put(index(ACTIVE, c.model), borsh::to_vec(&(c, 0u64)).unwrap());
    let price = put(row(BAND, c.model, 0), borsh::to_vec(&band(&r, c.model, 0).unwrap()).unwrap());
    let opening = [a, price];
    edge(&r, point, &opening).unwrap();
    assert!(edge(&r, point, &opening[..1]).is_err());
    assert!(edge(&r, point, &opening[1..]).is_err());
    let receipt = close_round(&mut r, 0, 11, 100, true);
    let key = index(CLOSE, receipt);
    let close = put(key.clone(), r.aux[&(TABLE, key)].clone());
    let point = PalwBlockContextV2 { block: h(30), blue_score: 11, ..point };
    assert!(edge(&r, point, &[close]).is_err());
}

#[test]
fn legacy_snapshot_may_not_adopt_an_orphan_market_one_band() {
    let (mut r, p, c) = opening();
    assert!(snapshot(&r, Some((0, 0, p))).is_err());
    r.aux.remove(&(TABLE, row(BAND, c.model, 0))).unwrap();
    snapshot(&r, Some((0, 0, p))).unwrap();
    assert_eq!(policy(&r, p, c.model, ROUND_BASE).unwrap(), p.listing.unwrap());
}

#[test]
fn one_band_governs_limits_no_match_releases_and_clearing_candidates() {
    let (_, p, c) = opening();
    let dynamic = p.listing.unwrap().next_band(p.rules(), 105).unwrap();
    assert_eq!((dynamic.low, dynamic.high), (97, 107));
    let mk = |owner, side, tick| Limit { owner: h(owner), side, tick, lots: 1, max_fee: 10000, expires_ms: ROUND_MS };
    let mut book = Book::listing(c, p.rules()).unwrap();
    let mut place = |id, buy, tick| {
        book.submit_listing(
            c,
            dynamic,
            h(id),
            mk(id + 100, if buy { Direction::Buy } else { Direction::Sell }, tick),
            Creator::Genesis,
        )
    };
    assert!(place(5, true, 96).is_err());
    assert!(place(6, false, 108).is_err());
    let buy = place(7, true, 97).unwrap();
    let sell = place(8, false, 107).unwrap();
    let next = c.advance(ROUND_MS, |_| None).unwrap();
    let market =
        MarketAmounts { virtual_cash: 950000, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
    let released = book.clear_listing(next, dynamic, market, Creator::Genesis, |_, _| true).unwrap();
    assert_eq!(released.tick, None);
    assert_eq!(released.fills[&h(7)].release, buy);
    assert_eq!(released.fills[&h(8)].release, sell);
    let mut crossing = Book::listing(c, p.rules()).unwrap();
    for (id, side) in [(9, Direction::Buy), (10, Direction::Sell)] {
        crossing.submit_listing(c, dynamic, h(id), mk(id + 100, side, 107), Creator::Genesis).unwrap();
    }
    let result = crossing.clear_listing(next, dynamic, market, Creator::Genesis, |_, _| true).unwrap();
    assert_eq!(result.tick, Some(107));
    assert_eq!(result.matched, 1);
}
