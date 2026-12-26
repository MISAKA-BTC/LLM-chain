//! Matched counterfactuals in sompi. One registrant coalition owns both
//! internal accounts, with equal end inventories. No mark-to-market gain.
use super::*;
use crate::palw_model_market_v1::moe3::{MarketAmounts, auction::*, trade::Creator::LegacyRegistered};

fn cross(lots: u64, tick: u32) -> Clearing {
    let market = MarketAmounts {
        virtual_cash: 930_000,
        real_cash: 10_000,
        seed_floor: 10_000,
        inventory: 100,
        holders: 100,
        retired: 0,
        issued: 200,
    };
    let mut book = Book::open(
        h(8),
        0,
        Rules {
            lot_atoms: 1,
            max_tick: 200,
            max_orders: 32,
            max_lots: 500,
        },
    )
    .unwrap();
    for (i, side) in [(1, Side::Buy), (2, Side::Sell)] {
        book.admit(
            359999,
            h(i),
            Limit {
                owner: h(i),
                side,
                tick,
                lots,
                expires_ms: 360000,
                max_fee: 1_000_000,
            },
            LegacyRegistered,
        )
        .unwrap();
    }
    let out = book.clear(360000, market, LegacyRegistered, |_| true).unwrap();
    assert_eq!((out.matched, out.pool_lots, out.after), (lots, 0, market));
    assert_eq!(out.proceeds[&h(1)].atoms, u128::from(lots));
    // The seller's net plus registrant fees is the buyer's gross less burn.
    assert_eq!(
        out.proceeds[&h(2)].sompi + out.creator + out.burn,
        lots * 100 * u64::from(tick)
    );
    out
}

/// Same total Work capacity and evaluation time on both histories. A Work
/// owner captures the entire *incremental* distribution in its chosen ticks,
/// an upper bound, with common base rewards held constant.
fn earned(out: &Clearing, delay: u64, gets: impl Fn(u64) -> bool) -> i128 {
    let mut ledger = new();
    let mut profit = 0;
    for k in 0..=HORIZON + 3 {
        let time = PERIOD_MS + k * TICK;
        ledger.advance(time).unwrap();
        if k == delay {
            ledger
                .record_settled(id(7), out, out.burn, true, true)
                .unwrap()
        }
        let full = ledger.available();
        let extra = ledger.extra();
        assert_eq!(full, ledger.base() + extra);
        ledger
            .reserve(source(1000 + k), full, full, time, &[(h(8), 1)])
            .unwrap();
        assert_eq!(ledger.issue(source(1000 + k)).unwrap(), full);
        if gets(k) {
            profit += i128::from(extra)
        }
    }
    assert_eq!(ledger.credit().0, ledger.credit().1);
    profit
}
#[test]
fn batch_profit_deltas_are_relative_to_the_same_work_and_inventory() {
    let a = cross(10, 100);
    let b = cross(20, 100);
    let all = |_| true;
    let profit = |out: &Clearing| earned(out, 0, all) - i128::from(out.burn);
    // 10 additional internal lots, all creator fees returned, no added cost.
    let collusion = profit(&b) - profit(&a);
    assert_eq!(collusion, -1940);
    let high = cross(10, 101);
    let price_without_external = profit(&high) - profit(&a);
    let outside = 2 * i128::from(high.price - a.price);
    assert!(price_without_external < 0 && price_without_external + outside > 0);
    // Delayed by a full six-minute batch, identical crosses. The same
    // participant earns only the final three ticks of the observation.
    let late = |k| k > HORIZON;
    let censorship = earned(&a, 3, late) - earned(&a, 0, late) - 5;
    assert!(censorship > 0);
    // A different winning Work can replace another before protection.
    // Compare the same extra share on that branch, never sum both histories.
    let first = |k| k == 1;
    let reroute = earned(&a, 0, first) - earned(&a, 0, |_| false) - 5;
    assert!(reroute > 0);
    eprintln!(
        "delta_sompi collusion={collusion} price_only={price_without_external} external={} delay={censorship} reorg_extra={reroute}",
        price_without_external + outside
    );
}
