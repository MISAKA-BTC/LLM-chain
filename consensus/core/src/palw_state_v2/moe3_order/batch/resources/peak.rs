//! Aggregate logical work at a single boundary. Splitting the same rows
//! over more models or more workers never creates another order allowance.
use super::*;
use crate::palw_model_market_v1::moe3::auction::listing::ROUNDS;

pub(in super::super) const INDEX_STACK_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SimultaneousPeak {
    pub live_orders: u64,
    pub incoming_actions: u64,
    pub price_intervals: u64,
    pub active_clocks: u64,
    pub round_steps: u64,
    pub continuous_fills: u64,
    pub phase_workspace_bytes: u64,
}

impl Profile {
    pub fn simultaneous_peak(self, n: u64) -> Option<SimultaneousPeak> {
        if n > u64::from(self.max_orders) || n > (PALW_V2_MAX_PENDING_PAYOUTS / 4) as u64 {
            return None;
        }
        // For each book which actually clears, 2 intervals per distinct
        // level and one tail. Both levels and nonempty books sum to <= n.
        // Empty clocks advance without a price search. A jump through many
        // rounds never reuses an expired order in a later auction.
        let price_intervals = n.checked_mul(2)?.checked_add(n)?;
        let (active_clocks, continuous_fills) = if self.listing.is_some() {
            // ACTIVE and NEW share one cap. Each fill retires a maker or
            // the incoming order, from at most n prior and n incoming rows.
            (u64::try_from(venue::MAX_ACTIVE).ok()?, n.checked_add(n)?)
        } else {
            (0, 0)
        };
        Some(SimultaneousPeak {
            live_orders: n,
            incoming_actions: n,
            price_intervals,
            active_clocks,
            round_steps: active_clocks.checked_mul(u64::from(ROUNDS))?,
            continuous_fills,
            // Existing 8 KiB per listing order, shared between the
            // disjoint index-build and continuous execution phases.
            phase_workspace_bytes: continuous_fills.checked_mul(4096)?,
        })
    }

    pub(in super::super) fn index_stack_fits(self) -> bool {
        // Use only the listing phase area of the *full* admitted window.
        // No credit from other models, cache hits or unused MDC history.
        let n = self.max_orders.into();
        self.budget(n).is_some()
            && self.simultaneous_peak(n).is_some_and(|peak| peak.phase_workspace_bytes >= INDEX_STACK_BYTES as u64)
    }
}

impl SimultaneousPeak {
    pub(super) fn probes(self) -> Option<u64> {
        // Quantity bisection, tick bisection, candidate and nearest tick.
        let interval = u64::from(u64::BITS + u32::BITS + 1);
        self.price_intervals
            .checked_mul(interval)?
            .checked_add(self.live_orders.checked_mul(u64::from(u32::BITS))?)?
            .checked_add(self.round_steps)?
            .checked_add(self.continuous_fills.checked_mul(4)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Profile {
        Profile {
            activation_daa: 10,
            max_step_ms: 500,
            lot_atoms: 1,
            max_tick: 512,
            max_orders: 64,
            max_lots: 4096,
            mdc: None,
            listing: Some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        }
    }

    #[test]
    fn empty_clocks_and_full_disjoint_books_share_one_peak() {
        let p = p();
        let idle = p.simultaneous_peak(0).unwrap();
        assert_eq!((idle.active_clocks, idle.round_steps, idle.price_intervals), (256, 10240, 0));
        assert_eq!(p.budget(0).unwrap().max_price_probes, idle.round_steps);
        let full = p.simultaneous_peak(64).unwrap();
        assert_eq!((full.price_intervals, full.continuous_fills, full.phase_workspace_bytes), (192, 128, 524288));
        for occupied in 1..=64 {
            // 64 occupied prices in one book, or spread over up to 64
            // nonempty books. All other clocks still have to advance.
            let intervals = 2 * 64 + occupied;
            assert!(intervals <= full.price_intervals);
            let probes = intervals * 97 + occupied * 32 + 256 * 40 + 128 * 4;
            assert!(probes <= full.probes().unwrap());
        }
        assert_eq!(full.probes(), Some(31424));
        assert!(p.simultaneous_peak(65).is_none());
        assert!(p.simultaneous_peak(u64::MAX).is_none());
        assert!(SimultaneousPeak { price_intervals: u64::MAX, ..full }.probes().is_none());
    }

    #[test]
    fn single_and_split_books_preserve_signed_legacy_and_listing_units() {
        for p in [p(), Profile { listing: None, ..p() }] {
            let listing = u64::from(p.listing.is_some());
            for n in 0..=64 {
                let q = p.budget(n).unwrap();
                assert_eq!(q.signature_checks, 2 * n);
                assert_eq!(q.max_price_probes, 323 * n + listing * (10240 + 8 * n));
                assert_eq!(q.workspace_bytes, 65536 + 16384 * n + listing * (262144 + 8192 * n));
                assert_eq!(q.delta_bytes, 16384 * n + listing * (262144 + 16384 * n));
                assert_eq!(q.changed_keys, 32 * n + listing * (512 + 32 * n));
            }
        }
    }
}
