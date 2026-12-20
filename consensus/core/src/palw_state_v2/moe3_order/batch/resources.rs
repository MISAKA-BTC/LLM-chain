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
impl Profile {
    pub fn budget(self, n: u64) -> Option<Budget> {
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
        // v6: at most n incoming actions plus n previously live orders.
        // Every fill retires a maker or the incoming order. Thus <=2n
        // fills including partial fills. Also bound clock/phase writes for
        // all 256 active listings even if there are no orders to settle.
        let staged = u64::from(self.listing.is_some());
        let q = Budget {
            orders: n,
            signature_checks: n * 2,
            max_price_probes: probes + fixed * 5000 + staged * (256 * 40 + n * 8),
            workspace_bytes: 65536 + n * 16384 + fixed * 524288 + staged * (262144 + n * 8192),
            delta_bytes: n * 16384 + fixed * 393216 + staged * (262144 + n * 16384),
            changed_keys: n * 32 + fixed * 280 + staged * (512 + n * 32),
        };
        (q.signature_checks <= 512
            && q.max_price_probes <= 90_000
            && q.workspace_bytes <= 5 * 1024 * 1024
            && q.delta_bytes <= 4 * 1024 * 1024
            && q.changed_keys <= 8192)
            .then_some(q)
    }
    pub fn fits(self, l: MarketLimitsV1) -> bool {
        let Some(total) = self.budget(self.max_orders.into()) else { return false };
        let Some(fixed) = self.budget(0) else { return false };
        let Some(one) = self.budget(1) else { return false };
        l.valid()
            && l.max_orders >= total.orders
            && l.max_ram_bytes >= total.workspace_bytes + 4096
            && l.max_delta_bytes >= total.delta_bytes
            && l.max_changed_keys >= total.changed_keys
            && l.max_replay_ops >= total.max_price_probes + total.signature_checks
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
    limits.reserve_keys_per_order -= 1;
    assert!(!p.fits(limits));
    limits.reserve_keys_per_order += 1;
    limits.max_ram_bytes = 1 << 20;
    assert!(!p.fits(limits));
    limits.max_ram_bytes = 2 << 20;
    limits.max_replay_ops = 100;
    assert!(!p.fits(limits));
}
