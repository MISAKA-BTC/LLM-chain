//! Trial envelope in logical units. Never consult the host clock, allocator
//! or verification cache for admission. Existing native writer and per-block
//! mass checks still apply. The signed TX window also bounds rejected traffic.
use super::super::provisional::MarketLimitsV1;
use super::*;
mod peak;
pub use peak::SimultaneousPeak;
pub(super) use peak::INDEX_STACK_BYTES;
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
        let peak = self.simultaneous_peak(n)?;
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
        let history_bytes = extra.checked_mul(1024)?.checked_add(batch * 40 * 1024)?;
        let base = peak.live_orders.checked_mul(16384)?;
        let clocks = peak.active_clocks.checked_mul(1024)?;
        let q = Budget {
            orders: n,
            signature_checks: peak.incoming_actions.checked_mul(2)?,
            max_price_probes: peak.probes()?.checked_add(fixed * 5000 + extra * 8 + batch * 256)?,
            workspace_bytes: base.checked_add(65536 + fixed * 524288 + history_bytes)?
                .checked_add(clocks)?.checked_add(peak.phase_workspace_bytes)?,
            delta_bytes: base.checked_add(fixed * 393216 + history_bytes)?
                .checked_add(clocks)?.checked_add(peak.continuous_fills.checked_mul(8192)?)?,
            changed_keys: n.checked_mul(32)?.checked_add(fixed * 280 + extra + batch)?
                .checked_add(peak.active_clocks.checked_mul(2)?)?.checked_add(peak.continuous_fills.checked_mul(16)?)?,
        };
        (q.signature_checks <= 512
            && q.max_price_probes <= 90_000
            && q.workspace_bytes <= 5 * 1024 * 1024
            && q.delta_bytes <= 4 * 1024 * 1024
            && q.changed_keys <= 8192)
            .then_some(q)
    }
    /// Include MDC history even at a fresh opening. A later handover must
    /// fit without borrowing another market's capacity or an empty cache.
    pub fn t13_market_budget(self, orders: u64) -> Option<Budget> {
        if self.listing.is_none() || !self.valid() {
            return None;
        }
        let mut q = self.budget_with_history(orders, self.mdc.is_some_and(mdc::Trial::rolling))?;
        // All clocks can cross a boundary together, including empty books.
        // Allow 9 old and 9 new grants (both row images), the live indices,
        // lane, assignment, cutoff, prices and quote per crossed round. A
        // skipped round cannot release. Only one already frozen publication
        // per market can be reconstructed on this selected edge. Dealer stock
        // and advance preparation remain reserved separately by SCHEDULE.
        use crate::palw_model_market_v1::moe3::auction::listing::{ROUNDS, ROUND_MS};
        let clocks = u64::try_from(venue::MAX_ACTIVE).ok()?;
        let turns = self.max_step_ms.div_ceil(ROUND_MS).clamp(1, u64::from(ROUNDS));
        let steps = clocks.checked_mul(turns)?;
        let proofs = clocks.checked_mul(venue::supply::PUBLICATION_BYTES)?;
        q.delta_bytes = q.delta_bytes.checked_add(proofs)?.checked_add(steps.checked_mul(65536)?)?;
        q.changed_keys = q.changed_keys.checked_add(steps.checked_mul(64)?)?.checked_add(clocks.checked_mul(32)?)?;
        q.workspace_bytes = q.workspace_bytes.checked_add(proofs)?.checked_add(clocks.checked_mul(65536)?)?;
        q.max_price_probes = q.max_price_probes.checked_add(steps.checked_mul(1024)?)?;
        Some(q)
    }

    pub(crate) fn fits_listing_supply(self, limits: MarketLimitsV1) -> bool {
        let Some(q) = self.t13_market_budget(self.max_orders.into()) else { return false };
        q.workspace_with_counters().is_some_and(|n| n <= limits.max_ram_bytes)
            && q.replay_ops().is_some_and(|n| n <= limits.max_replay_ops)
            && q.delta_bytes <= limits.max_delta_bytes && q.changed_keys <= limits.max_changed_keys
            && q.delta_bytes <= limits.max_disk_bytes && q.delta_bytes <= limits.max_io_bytes / 2
    }

    /// Refuse a missing or stale total even when the selected prefix covers
    /// every transaction in the open orders. Never scan past the book bound.
    pub(in crate::palw_state_v2::moe3_order) fn t13_obligations(self, state: &PalwChainStateV2) -> Option<Budget> {
        let live = open_count(state);
        let held = self.t13_market_budget(u64::try_from(live).ok()?)?;
        (pending(state).take(live.checked_add(1)?).count() == live).then_some(held)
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

#[test]
fn t13_obligations_reopen_market_wide_reservations_before_any_new_order() {
    let h = Hash64::from_u64_word;
    let book = Profile {
        activation_daa: 10,
        max_step_ms: 500,
        max_tick: 150,
        max_lots: 50,
        max_orders: 64,
        lot_atoms: 1,
        listing: Some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        mdc: Some(mdc::Trial::MAINNET_V4),
    };
    let mut tip = venue::tests::metering_tip(h(7), book, 0, h(8));
    assert_eq!(book.t13_obligations(&tip), None);
    let mut expected = reservations::Changes::new();
    for (_, raw) in pending(&tip) {
        reservations::rebuild(&mut expected, book, decode(raw).unwrap()).unwrap();
    }
    let route = tip.kernel_route.as_mut().unwrap();
    for (key, row) in expected {
        route.aux.insert((TABLE, key), borsh::to_vec(&row).unwrap());
    }
    let held = book.t13_obligations(&tip).unwrap();
    let fixed = book.t13_market_budget(0).unwrap();
    assert_eq!(held.orders, 2);
    assert_eq!(held.delta_bytes - fixed.delta_bytes, 2 * MarketLimitsV1::T13_MARKET_1.reserve_bytes_per_order);
    assert_eq!(held.changed_keys - fixed.changed_keys, 2 * MarketLimitsV1::T13_MARKET_1.reserve_keys_per_order);
    assert_eq!(held, book.t13_market_budget(2).unwrap());
    assert!(held.delta_bytes > book.budget_with_history(2, true).unwrap().delta_bytes);
    let q = book.t13_market_budget(book.max_orders.into()).unwrap();
    let limits = MarketLimitsV1 {
        max_delta_bytes: q.delta_bytes, max_changed_keys: q.changed_keys,
        max_ram_bytes: q.workspace_with_counters().unwrap(), max_replay_ops: q.replay_ops().unwrap(),
        ..MarketLimitsV1::T13_MARKET_1
    };
    assert!(book.fits_listing_supply(limits));
    assert!(!book.fits_listing_supply(MarketLimitsV1 { max_changed_keys: q.changed_keys - 1, ..limits }));
    assert!(!book.fits_listing_supply(MarketLimitsV1 { max_delta_bytes: q.delta_bytes - 1, ..limits }));
    assert!(!book.fits_listing_supply(MarketLimitsV1 { max_ram_bytes: limits.max_ram_bytes - 1, ..limits }));
    assert!(!book.fits_listing_supply(MarketLimitsV1 { max_replay_ops: limits.max_replay_ops - 1, ..limits }));
    assert!(held.replay_ops().unwrap() > fixed.replay_ops().unwrap());
    assert_eq!(book.t13_market_budget(65), None);
    tip.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(OPEN, h(11))));
    assert_eq!(book.t13_obligations(&tip), None);
}
