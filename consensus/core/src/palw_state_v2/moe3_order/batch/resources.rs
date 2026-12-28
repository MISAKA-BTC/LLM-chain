//! Trial envelope in logical units. Never consult the host clock, allocator
//! or verification cache for admission. Existing native writer and per-block
//! mass checks still apply. The signed TX window also bounds rejected traffic.
use super::super::provisional::MarketLimitsV1;
use super::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Budget {
    pub orders: u64,
    pub signature_checks: u64,
    pub max_price_probes: u64,
    pub workspace_bytes: u64,
    pub delta_bytes: u64,
    pub changed_keys: u64,
}
impl Budget {
    /// Logical bytes only. These are the two fixed 256-bucket counters
    /// in MarketWindowV1, independent of the host ABI or allocator.
    pub fn workspace_with_counters(self) -> Option<u64> {
        self.workspace_bytes.checked_add(2 * 256 * 8)
    }

    /// Charge both passes even if an earlier cryptographic success is hot.
    pub fn replay_ops(self) -> Option<u64> {
        self.max_price_probes.checked_add(self.signature_checks)
    }
}
impl Profile {
    pub fn budget(self, n: u64) -> Option<Budget> {
        self.budget_with_history(n, false)
    }
    pub(super) fn budget_with_history(self, n: u64, migration: bool) -> Option<Budget> {
        if n > u64::from(self.max_orders) || n > (PALW_V2_MAX_PENDING_PAYOUTS / 4) as u64 {
            return None;
        }
        // Each occupied level creates <=2 intervals plus one tail per
        // market. At most 64 quantity bisections and 32 price bisections
        // per interval plus the nearest-curve search per market.
        let probes = n * (3 * (64 + 32 + 1) + 32);
        // Include one compact checkpoint, the time index and split, and
        // retirement of up to 256 waiting burns. Keep the same node limits.
        let fixed = u64::from(self.mdc.is_some_and(|t| t.rolling()));
        // The fold permits one MOE2 or MOE3 award. In addition to a full
        // retirement batch, allow a cut anchor, paid identity, time index
        // and <=32 deadline tree nodes. Keys are <= 96 bytes, row values
        // <= 192 bytes. Reserve 1 KiB each for framing and both versions.
        if migration && fixed == 0 {
            return None;
        }
        let extra = u64::from(migration) * (1 + 2 + u32::BITS as u64);
        // One immutable confirmation row for up to 256 (DAA, receipt)
        // pairs. Allow two copies including framing, in addition to the
        // existing rolling journal and the 35 fixed-size migration rows.
        let batch = u64::from(migration);
        let history_bytes = extra * 1024 + batch * 40 * 1024;
        // v6: at most n incoming actions plus n previously live orders.
        // Every fill retires a maker or the incoming order. Thus <=2n
        // fills including partial fills. Also bound clock/phase writes for
        // all 256 active listings even if there are no orders to settle.
        let staged = u64::from(self.listing.is_some());
        let q = Budget {
            orders: n,
            signature_checks: n * 2,
            max_price_probes: probes + fixed * 5000 + extra * 8 + batch * 256 + staged * (256 * 40 + n * 8),
            workspace_bytes: 65536 + n * 16384 + fixed * 524288 + history_bytes + staged * (262144 + n * 8192),
            delta_bytes: n * 16384 + fixed * 393216 + history_bytes + staged * (262144 + n * 16384),
            changed_keys: n * 32 + fixed * 280 + extra + batch + staged * (512 + n * 32),
        };
        (q.signature_checks <= 512
            && q.max_price_probes <= 90_000
            && q.workspace_bytes <= 5 * 1024 * 1024
            && q.delta_bytes <= 4 * 1024 * 1024
            && q.changed_keys <= 8192)
            .then_some(q)
    }
    pub fn fits(self, l: MarketLimitsV1) -> bool {
        self.fits_with_history(l, false)
    }
    pub(crate) fn fits_selected(self, network: Hash64, l: MarketLimitsV1) -> bool {
        let Ok(migration) = mdc::history::migration(network, self) else { return false };
        self.fits_with_history(l, migration)
    }
    pub(crate) fn fits_with_history(self, l: MarketLimitsV1, migration: bool) -> bool {
        let Some(total) = self.budget_with_history(self.max_orders.into(), migration) else { return false };
        let Some(fixed) = self.budget_with_history(0, migration) else { return false };
        let Some(one) = self.budget_with_history(1, migration) else { return false };
        l.valid()
            && l.max_orders >= total.orders
            && total.workspace_with_counters().is_some_and(|required| l.max_ram_bytes >= required)
            && l.max_delta_bytes >= total.delta_bytes
            && l.max_changed_keys >= total.changed_keys
            && total.replay_ops().is_some_and(|required| l.max_replay_ops >= required)
            && l.reserve_bytes_per_order >= one.delta_bytes - fixed.delta_bytes
            && l.reserve_keys_per_order >= one.changed_keys - fixed.changed_keys
    }
}
#[test]
fn all_markets_reserve_before_admission() {
    let p = Profile {
        activation_daa: 10,
        max_step_ms: 500,
        lot_atoms: 1,
        max_tick: 512,
        max_orders: 64,
        max_lots: 4096,
        listing: None,
        mdc: None,
    };
    let mut limits = MarketLimitsV1 {
        max_blocks: 100,
        max_orders: 64,
        max_cash_flows: 64,
        max_account_orders: 64,
        max_model_orders: 64,
        max_delta_bytes: 1048576,
        max_changed_keys: 2048,
        max_ram_bytes: 2097152,
        max_disk_bytes: 3145728,
        max_io_bytes: 4194304,
        max_replay_ops: 25000,
        max_replay_millis: 1000,
        reserve_bytes_per_order: 16384,
        reserve_keys_per_order: 32,
    };
    assert!(p.valid() && p.fits(limits));
    assert_eq!(p.budget(64).unwrap().signature_checks, 128);
    assert!(p.budget(65).is_none());
    let full = p.budget(64).unwrap();
    let exact = MarketLimitsV1 {
        max_ram_bytes: full.workspace_with_counters().unwrap(),
        max_replay_ops: full.replay_ops().unwrap(),
        ..limits
    };
    assert!(p.fits(exact));
    assert!(!p.fits(MarketLimitsV1 { max_ram_bytes: exact.max_ram_bytes - 1, ..exact }));
    assert!(!p.fits(MarketLimitsV1 { max_replay_ops: exact.max_replay_ops - 1, ..exact }));
    assert!(!p.fits(MarketLimitsV1 { max_replay_ops: full.max_price_probes, ..exact }));
    limits.reserve_keys_per_order -= 1;
    assert!(!p.fits(limits));
    limits.reserve_keys_per_order += 1;
    limits.max_ram_bytes = 1 << 20;
    assert!(!p.fits(limits));
    limits.max_ram_bytes = 2 << 20;
    limits.max_replay_ops = 100;
    assert!(!p.fits(limits));
}

#[test]
fn mdc24_migration_reserves_debt_even_with_full_burn_retirement() {
    let p = Profile {
        activation_daa: 10,
        max_step_ms: 500,
        lot_atoms: 1,
        max_tick: 512,
        max_orders: 8,
        max_lots: 4096,
        listing: None,
        mdc: Some(mdc::Trial {
            base_30_days: crate::palw_model_market_v1::moe3::mdc24::opening::BASE_30_DAYS,
            supply_limit: u64::MAX,
            max_events: 0,
            maturity_daa: 2,
        }),
    };
    let fresh = p.budget(8).unwrap();
    let reserved = p.budget_with_history(8, true).unwrap();
    assert_eq!(reserved.changed_keys, fresh.changed_keys + 36);
    assert_eq!(reserved.delta_bytes, fresh.delta_bytes + 75 * 1024);
    let mut limits = MarketLimitsV1 {
        max_blocks: 100,
        max_orders: 8,
        max_cash_flows: 8,
        max_account_orders: 8,
        max_model_orders: 8,
        max_delta_bytes: reserved.delta_bytes,
        max_changed_keys: reserved.changed_keys,
        max_ram_bytes: reserved.workspace_bytes + 4096,
        max_disk_bytes: reserved.delta_bytes,
        max_io_bytes: 4194304,
        max_replay_ops: reserved.max_price_probes + reserved.signature_checks,
        max_replay_millis: 1000,
        reserve_bytes_per_order: 16384,
        reserve_keys_per_order: 32,
    };
    assert!(p.valid() && p.fits_with_history(limits, true));
    limits.max_changed_keys -= 1;
    assert!(!p.fits_with_history(limits, true));
    assert!(p.fits_selected(Hash64::default(), limits));
    limits.max_changed_keys += 1;
    limits.max_delta_bytes -= 1;
    assert!(p.fits(limits) && !p.fits_with_history(limits, true));
    assert!(Profile { mdc: None, ..p }.budget_with_history(0, true).is_none());
}


#[test]
fn invalid_resource_totals_cannot_wrap_to_a_smaller_envelope() {
    let q = Budget {
        orders: 1, signature_checks: 2, max_price_probes: u64::MAX - 1,
        workspace_bytes: u64::MAX - 4095, delta_bytes: 0, changed_keys: 0,
    };
    assert_eq!(q.workspace_with_counters(), None);
    assert_eq!(q.replay_ops(), None);
}
