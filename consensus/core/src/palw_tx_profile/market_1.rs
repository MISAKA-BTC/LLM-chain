//! RFC-0014, RFC-0016 §11.7 and RFC-0018 §11.1. Explicit opt-in;
//! neither an old 600-permit profile nor a v4 opening selects this contract.
use super::*;
use crate::{
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::fast_vss::listing as supply,
    palw_state_v2::moe3_order::batch::{Profile, mdc::Trial},
};

impl RecoveryPolicy {
    pub const T13_MARKET_1: Self =
        Self { idle_ms: 120_000, interval_ms: 120_000, burst_limit: 4, cooldown_ms: 180_000, max_inactivity_ms: 240_000 };
}

impl Params {
    /// Detect detached descriptors even when the TX and book were both
    /// removed. A public Court alone may still pin a future P2 market.
    pub(crate) fn check_t13_market_1_startup(&self) -> Result<(), &'static str> {
        let gc2 = self.isolated_gc2_profile();
        let public = gc2.and_then(|p| p.public_minimal_activation());
        let private = gc2.and_then(|p| p.minimal_activation());
        let pinned = self.palw_public_court.and_then(|c| c.market).is_some_and(|m| m.tx.t13_market_1.is_some());
        let Some(tx) = self.palw_tx_profile.filter(|tx| tx.t13_market_1.is_some()) else {
            if pinned && (gc2.is_some() || self.palw_tx_profile.is_some() || self.palw_batch_auction.is_some())
                || public.is_some_and(|m| m.is_t13_market_1())
                || private.is_some_and(|m| m.is_t13_market_1())
            {
                return Err("T13-MARKET-1 descriptor requires its original TX contract");
            }
            return Ok(());
        };

        let schedule = self.palw_exec_schedule.ok_or("T13-MARKET-1 requires SCHEDULE")?;
        let profile = self.palw_fast_final600.ok_or("T13-MARKET-1 requires FastFinal600")?;
        let h = tx.activation_daa;
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        if profile.activation_daa != h
            || profile.network != network
            || profile.carrier_policy != Self::fast_final600_schedule_id(&schedule)
            || schedule.rate_clock != (NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: profile.origin_ms })
            || !tx.matches_schedule(&schedule)
        {
            return Err("T13-MARKET-1 network, FastFinal600, clock or TX cut differs");
        }
        let native = crate::palw_native_carriage_v22::NativeCarriageMassParamsV22::from_consensus_params(self);
        schedule.check_minimum_plan_capacity(&native).map_err(|_| "T13-MARKET-1 cannot carry and retain one complete SCHEDULE round")?;
        // During construction the public P2 predecessor does not yet
        // carry the Minimal annex required by the runtime listing reader.
        let book = self.palw_batch_auction.as_ref().ok_or("T13-MARKET-1 requires its original book")?;
        tx.check_market_1_book(network, self.genesis.hash, book)?;
        let adopted = if self.is_paid_devnet() {
            self.isolated_gc2_profile_at(h).is_some_and(|p| p.exec_terms_match(h, self.genesis.hash, network, &schedule, &tx))
        } else {
            self.mainnet_market_at(h).is_some_and(|m| m.tx == tx && m.book == *book)
        };
        if !adopted || self.palw_active_exec_schedule_at(h) != Some(schedule) {
            return Err("T13-MARKET-1 requires an adopted market and funded service partition at H");
        }
        profile.court.check_native_supply(self, h)?;

        // Isolated adoption installs the annex at H. Public P2 installs
        // the market at H, then a distinct Minimal cut can enable issuance.
        let issuance = if self.is_paid_devnet() {
            if public.is_some() || pinned || private.is_none_or(|m| m.activation_daa != h || m.profile != profile) {
                return Err("T13-MARKET-1 requires its isolated Minimal at H");
            }
            h
        } else {
            if !self.uses_genesis_contract() || !pinned || private.is_some() {
                return Err("T13-MARKET-1 requires its Genesis Court and public P2");
            }
            let Some(m) = public else {
                return Ok(());
            };
            if !m.is_t13_market_1() || m.activation_daa <= h || m.profile != profile {
                return Err("T13-MARKET-1 requires the matching later public Minimal");
            }
            profile.court.check_native_supply(self, m.activation_daa)?;
            m.activation_daa
        };
        if issuance.checked_add(schedule.credit_lifetime_daa).is_none() || !self.realtime_exec_active_at(issuance) {
            return Err("T13-MARKET-1 Minimal cannot open its original EXEC contract and credit lifetime");
        }
        Ok(())
    }
}

impl TxProfile {
    pub const MARKET_1_PERMITS: u16 = 600;
    pub const MARKET_1_EXEC_MASK: u64 = 0xfefe_fefe_fefe_fefe;

    /// Pinned by the TX profile, then SCHEDULE, Court and P2 predecessor.
    /// Keep the inner book digest independent of the enclosing schedule.
    pub fn market_1_book_id(network: Hash64, genesis: Hash64, book: &Profile) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/T13-MARKET-1/book")
                // Explicitly opt in to the independent finite provider. A
                // pre-provider candidate cannot silently acquire its duties.
                .chain_update(supply::SUPPLY)
                .chain_update(b"coexisting-plan-and-lease-stock/v1")
                .chain_update(supply::PAIRS.to_le_bytes())
                .chain_update(supply::stock_per_lane().to_le_bytes())
                .chain_update(borsh::to_vec(&(network, genesis, book)).expect("fixed-size listing"))
                .finalize()
                .into(),
        )
    }

    pub(super) fn market_1_base_id(&self, book_id: Hash64) -> Hash64 {
        let terms = (book_id, self.activation_daa, self.permits, self.provisional, self.market, self.recovery);
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/T13-MARKET-1/TX")
                .chain_update(borsh::to_vec(&terms).expect("fixed-size TX policy"))
                .finalize()
                .into(),
        )
    }

    pub(super) fn valid_market_1_terms(&self, id: Hash64) -> bool {
        id != Hash64::default()
            && self.external_lock.is_none()
            && self.provisional
            && self.permits == Self::MARKET_1_PERMITS
            && self.market == MarketLimitsV1::T13_MARKET_1
            && self.recovery == RecoveryPolicy::T13_MARKET_1
    }

    pub(crate) fn valid_market_1_calendar(schedule: &SchedulePolicy) -> bool {
        schedule.credit_lifetime_daa == 720
            && schedule.activation_daa.checked_add(schedule.credit_lifetime_daa).is_some()
            && schedule.permit_lifetime_slots == 63
            && schedule.publication_lead_slots == 2
            && schedule.exec_slot_mask == Self::MARKET_1_EXEC_MASK
            && matches!(schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { .. })
            && schedule.purpose_domain != Hash64::default()
            && tx_policy_id(Self::MARKET_1_PERMITS, true) == Some(schedule.allocation_policy)
            // Each new credit is one reservation change. A calendar cannot
            // freeze the entire budget, even with a long scheduling horizon.
            && (1..u32::from(Self::MARKET_1_PERMITS)).contains(&schedule.max_reservation_changes)
            && schedule.max_schedule_slots > 0
            && schedule.calendar_can_progress()
    }

    pub fn check_market_1_book(&self, network: Hash64, genesis: Hash64, book: &Profile) -> Result<(), &'static str> {
        if !self.valid()
            || network == Hash64::default()
            || genesis == Hash64::default()
            || self.activation_daa != book.activation_daa
            || !book.valid()
            || book.listing.is_none()
            || book.mdc != Some(Trial::MAINNET_V4)
            || self.t13_market_1 != Some(Self::market_1_book_id(network, genesis, book))
        {
            return Err("T13-MARKET-1 requires the exact network, Genesis, listing, monetary terms and market cut");
        }
        Ok(())
    }
}

// This checks the ordering of already authenticated descriptors. Only the
// installer can establish the adoption parent, network and activation pins.
fn annex_matches(
    runtime: bool,
    isolated: bool,
    market: &crate::palw_fast_final600::FastFinalProfileV1,
    genesis: Hash64,
    schedule: &SchedulePolicy,
    annex: Option<crate::palw_gc2::minimal_activation_v1::IsolatedMinimalActivationV1>,
) -> bool {
    let Some(m) = annex else { return !runtime && !isolated };
    m.is_t13_market_1()
        && m.network == market.network
        && m.genesis == genesis
        && m.schedule == *schedule
        && m.profile == *market
        && if isolated { m.activation_daa == market.activation_daa } else { m.activation_daa > market.activation_daa }
}

impl Params {
    /// P2 is a predecessor assembled before the public Minimal annex.
    /// Validate that predecessor separately. Only the final startup gate
    /// permits a complete, immutable, matching chain of descriptors.
    pub(crate) fn check_market_1_supply(&self, runtime: bool) -> Result<(), &'static str> {
        let Some(tx) = self.palw_tx_profile.filter(|t| t.t13_market_1.is_some()) else { return Ok(()) };
        let err = "T13-MARKET-1 requires an independent listing randomness provider contract";
        let cut = tx.activation_daa;
        let schedule = self.palw_exec_schedule.ok_or(err)?;
        let profile = self.palw_fast_final600_at(cut).ok_or(err)?;
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        let gc2 = self.isolated_gc2_profile_at(cut).ok_or(err)?;
        if !self.resident_service_v3_active_at(cut)
            || profile.network != network
            || profile.activation_daa != cut
            || profile.validate().is_err()
            || profile.carrier_policy != Self::fast_final600_schedule_id(&schedule)
            || !matches!(schedule.rate_clock,NativeRateClockPolicy::SelectedPrefixMonotonicV2{origin_ms} if origin_ms==profile.origin_ms)
            || self.palw_active_exec_schedule_at(cut) != Some(schedule)
            || !tx.matches_schedule(&schedule)
            || supply::configured_lanes(&schedule, self.palw_tb1_carriage.is_some_and(|r| r.version == crate::palw_tb1::carriage::EDGE_MARKET_VERSION)).is_none()
            || gc2.manifest().network != network
            || gc2.manifest().genesis != self.genesis.hash
            || self.palw_tb1_stage_capacity_policy().is_none()
        {
            return Err(err);
        }
        let minimal = if self.is_paid_devnet() {
            gc2.minimal_activation()
        } else {
            if self.mainnet_market_at(cut).is_none() {
                return Err(err);
            }
            gc2.public_minimal_activation().map(|m| m.common)
        };
        if !annex_matches(runtime, self.is_paid_devnet(), &profile, self.genesis.hash, &schedule, minimal)
            || minimal.is_some_and(|m| !gc2.exec_annex_at(m.activation_daa))
        {
            return Err(err);
        }
        Ok(())
    }

    // Only the public history inspector may examine an intermediate P2.
    // A worker, signer, or selected fold must still use t13_market_1_at.
    pub(crate) fn market_1_history_at(&self, daa: u64) -> bool {
        let Some(gc2) = self.palw_public_gc2.filter(|g| g.active_at(daa)) else { return false };
        if gc2.public_minimal_activation().is_some() {
            return self.t13_market_1_at(daa);
        }
        self.mainnet_market_at(daa).is_some_and(|m| m.tx.t13_market_1.is_some())
            && self.check_market_1_supply(false).is_ok()
            && !self.t13_market_1_at(daa)
    }

    /// The reader never projects the new rules onto earlier market windows.
    /// A proposed or detached descriptor does not constitute an adoption.
    pub fn t13_market_1_at(&self, daa: u64) -> bool {
        let Some(tx) = self.palw_tx_profile_at(daa).filter(|tx| tx.t13_market_1.is_some()) else { return false };
        let Some(book) = self.palw_batch_auction.as_ref() else { return false };
        let Some(schedule) = self.palw_exec_schedule.as_ref() else { return false };
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        if self.check_market_1_supply(true).is_err()
            || !tx.matches_schedule(schedule)
            || tx.check_market_1_book(network, self.genesis.hash, book).is_err()
        {
            return false;
        }
        if !self.is_paid_devnet() {
            // palw_tx_profile_at already checked the Court and its public P2.
            return self.uses_genesis_contract();
        }
        self.isolated_gc2_profile_at(daa).is_some_and(|gc2| {
            gc2.exec_terms_match(daa, self.genesis.hash, network, schedule, &tx)
                && gc2.minimal_activation().is_some_and(|m| {
                    m.activation_daa == tx.activation_daa && Some(m.profile) == self.palw_fast_final600
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_gc2::{
            mainnet_contract_tests::market_exec_chain,
            minimal_activation_v1::T13_MARKET_1_VERSION,
            public_court_activation_v1::{MAINNET_MDC_VERSION, PublicCourtActivationV1},
            public_minimal_activation_v1::PublicMinimalActivationV1,
        },
        palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
        palw_state_v2::moe3_order::fixture_market_stage,
    };

    fn market(payout: bool) -> PublicCourtActivationV1 {
        let mut stage = fixture_market_stage();
        stage.version = MAINNET_MDC_VERSION;
        stage.responsibility_profile = Some(Hash64::from_u64_word(17));
        let market = stage.market.as_mut().unwrap();
        market.book.mdc = Some(Trial::MAINNET_V4);
        let tx = &mut market.tx;
        tx.permits = 600;
        tx.market = MarketLimitsV1::T13_MARKET_1;
        tx.recovery = RecoveryPolicy::T13_MARKET_1;
        tx.t13_market_1 = Some(TxProfile::market_1_book_id(stage.network, stage.genesis, &market.book));
        if payout {
            let base_id = tx.base_id();
            tx.external_payout.as_mut().unwrap().tx_profile = base_id;
        } else {
            tx.external_payout = None;
        }
        let calendar = &mut stage.schedule;
        calendar.allocation_policy = tx_policy_id(600, true).unwrap();
        calendar.purpose_domain = tx.id();
        calendar.credit_lifetime_daa = 720;
        calendar.permit_lifetime_slots = 63;
        calendar.publication_lead_slots = 2;
        calendar.exec_slot_mask = TxProfile::MARKET_1_EXEC_MASK;
        calendar.max_reservation_changes = 56;
        calendar.max_schedule_slots = 64;
        let clock = Params::fast_final600_schedule_id(calendar);
        stage.profile.carrier_policy = clock;
        stage.profile.review.as_mut().unwrap().clock_policy = clock;
        stage.profile.retarget.as_mut().unwrap().clock_policy = clock;
        stage
    }

    #[test]
    fn market_1_binds_the_book_network_and_genesis_with_or_without_external_payout() {
        for payout in [false, true] {
            let stage = market(payout);
            let bytes = stage.to_bytes().unwrap();
            let mut frame = NativeWireReaderV1::new(&bytes[8..], (bytes.len() - 8) as u64);
            PublicCourtActivationV1::scan_native_wire_v1(&mut frame).unwrap();
            assert_eq!(frame.remaining(), 0);
            assert_eq!(PublicCourtActivationV1::from_bytes(&bytes).unwrap(), stage);
            let m = stage.market.unwrap();
            let tx = m.tx;
            assert!(tx.matches_schedule(&stage.schedule));
            assert_eq!(serde_json::from_slice::<TxProfile>(&serde_json::to_vec(&tx).unwrap()).unwrap(), tx);
            let other = Hash64::from_u64_word(9001);
            assert!(tx.check_market_1_book(stage.network, other, &m.book).is_err());
            assert!(tx.check_market_1_book(other, stage.genesis, &m.book).is_err());
            let mut changed = stage;
            changed.market.as_mut().unwrap().book.max_lots -= 1;
            assert!(changed.validate().is_err());
            let mut unbound = tx;
            unbound.t13_market_1 = None;
            assert_ne!(tx.base_id(), unbound.base_id());
            if payout {
                assert!(!unbound.valid());
            } else {
                assert!(unbound.valid());
                assert!(!unbound.matches_schedule(&stage.schedule));
                let legacy = (tx.activation_daa, tx.permits, tx.provisional, tx.market, tx.recovery, tx.external_lock);
                assert_eq!(borsh::to_vec(&legacy).unwrap(), borsh::to_vec(&unbound).unwrap());
            }
        }
    }

    #[test]
    fn v7_p2_construction_and_runtime_have_distinct_minimal_requirements() {
        let stage = market(false);
        let (_, _, mut value) = market_exec_chain();
        value.common.profile = stage.profile;
        value.common.schedule = stage.schedule;
        value.common.version = T13_MARKET_1_VERSION;
        let mut m = value.common;
        let cut = stage.profile.activation_daa;
        let valid = |runtime, isolated, annex| annex_matches(runtime, isolated, &stage.profile, stage.genesis, &stage.schedule, annex);
        assert!(valid(false, false, None));
        assert!(!valid(true, false, None));
        assert!(!valid(false, true, None));
        m.activation_daa = cut;
        assert!(valid(true, true, Some(m)));
        assert!(!valid(true, false, Some(m)));
        m.activation_daa = cut + 1;
        assert!(!valid(true, true, Some(m)));
        assert!(valid(true, false, Some(m)));
        let mut wrong = m;
        wrong.schedule.generation ^= 1;
        assert!(!valid(true, false, Some(wrong)));
        wrong = m;
        wrong.genesis = Hash64::default();
        assert!(!valid(false, false, Some(wrong)));
        m.version = crate::palw_gc2::minimal_activation_v1::VERSION;
        assert!(!valid(true, false, Some(m)));
    }

    #[test]
    fn v7_pre_provider_commitment_and_detached_schedule_cannot_activate() {
        let stage = market(false);
        let terms = stage.market.unwrap();
        let legacy = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/T13-MARKET-1/book")
                .chain_update(borsh::to_vec(&(stage.network, stage.genesis, terms.book)).unwrap())
                .finalize()
                .into(),
        );
        assert_ne!(terms.tx.t13_market_1, Some(legacy));
        // A candidate that sized its lanes before accounting for the
        // retained plan cannot silently select the revised capacity rule.
        let separate = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/T13-MARKET-1/book")
                .chain_update(supply::SUPPLY)
                .chain_update(supply::PAIRS.to_le_bytes())
                .chain_update(supply::stock_per_lane().to_le_bytes())
                .chain_update(borsh::to_vec(&(stage.network, stage.genesis, terms.book)).unwrap())
                .finalize()
                .into(),
        );
        assert_ne!(terms.tx.t13_market_1, Some(separate));
        let mut params = crate::config::params::DEVNET_PARAMS.clone();
        params.palw_tx_profile = Some(terms.tx);
        params.palw_batch_auction = Some(terms.book);
        params.palw_fast_final600 = Some(stage.profile);
        params.palw_exec_schedule = Some(stage.schedule);
        params.palw_resident_service_v3 = Some(terms.tx.activation_daa);
        assert!(params.check_market_1_supply(true).is_err());
        for at in [terms.tx.activation_daa.saturating_sub(1), terms.tx.activation_daa, terms.tx.activation_daa.saturating_add(7)] {
            assert_eq!(params.listing_contract_at(at), None);
        }
    }

    #[test]
    fn calendar_rejects_drift_and_an_all_at_once_freeze() {
        let stage = market(false);
        let tx = stage.market.unwrap().tx;
        let s = stage.schedule;
        assert_eq!((0..64).filter(|&i| s.exec_slot(i)).count(), 56);
        for slot in 0..128 {
            assert_eq!(s.exec_slot(slot), slot % 8 != 0);
        }
        for wrong in [
            SchedulePolicy { max_reservation_changes: 600, ..s },
            SchedulePolicy { max_reservation_changes: 0, ..s },
            SchedulePolicy { credit_lifetime_daa: 719, ..s },
            SchedulePolicy { permit_lifetime_slots: 64, ..s },
            SchedulePolicy { publication_lead_slots: 1, ..s },
            SchedulePolicy { exec_slot_mask: s.exec_slot_mask | 1, ..s },
            SchedulePolicy { allocation_policy: tx_policy_id(600, false).unwrap(), ..s },
        ] {
            assert!(!tx.matches_schedule(&wrong));
        }
        let mut limits = tx.market;
        limits.max_replay_millis += 1;
        let mut recovery = tx.recovery;
        recovery.burst_limit = 5;
        for invalid in [
            TxProfile { market: limits, ..tx },
            TxProfile { recovery, ..tx },
            TxProfile { provisional: false, ..tx },
            TxProfile { permits: 100, ..tx },
            TxProfile { t13_market_1: Some(Hash64::default()), ..tx },
        ] {
            assert!(!invalid.valid());
        }
    }

    #[test]
    fn market_1_credit_lifetime_must_fit_at_the_cut() {
        let s = market(false).schedule;
        assert!(TxProfile::valid_market_1_calendar(&SchedulePolicy { activation_daa: u64::MAX - 720, ..s }));
        assert!(!TxProfile::valid_market_1_calendar(&SchedulePolicy { activation_daa: u64::MAX - 719, ..s }));
    }

    #[test]
    fn market_1_startup_distinguishes_a_pending_court_from_a_downgraded_tx() {
        let mut p = crate::config::params::MAINNET_PARAMS;
        let stage = market(false);
        p.palw_public_court = Some(stage);
        assert_eq!(p.check_t13_market_1_startup(), Ok(()));
        let (_, public, _) = market_exec_chain();
        p.palw_public_gc2 = Some(crate::palw_gc2::profile::Gc2Profile::from_public_activation(public).unwrap());
        assert!(p.check_t13_market_1_startup().is_err());
        p.palw_public_gc2 = None;
        let tx = stage.market.unwrap().tx;
        p.palw_tx_profile = Some(TxProfile { t13_market_1: None, ..tx });
        assert!(p.check_t13_market_1_startup().is_err());
        p.palw_public_court = None;
        assert_eq!(p.check_t13_market_1_startup(), Ok(()));
    }

    #[test]
    fn market_1_requires_the_same_clock_and_plan_capacity_before_adoption_on_all_networks() {
        use crate::config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS};
        for mut p in [DEVNET_PARAMS, TESTNET_PARAMS, MAINNET_PARAMS] {
            let stage = market(false);
            let mut profile = stage.profile;
            let mut s = stage.schedule;
            let mut m = stage.market.unwrap();
            profile.network = palw_network_domain_v2_for(p.net.to_string().as_bytes(), Some(p.genesis.hash));
            m.tx.t13_market_1 = Some(TxProfile::market_1_book_id(profile.network, p.genesis.hash, &m.book));
            s.purpose_domain = m.tx.id();
            s.history_blocks = 256;
            s.history_bytes_per_block = 1 << 20;
            s.schedule_partition.0 = [4_000_000_000, 4_000_000_000, 2, 2, 4_000_000_000, 2_000_000_000];
            profile.carrier_policy = Params::fast_final600_schedule_id(&s);
            p.palw_batch_auction = Some(m.book);
            p.palw_tx_profile = Some(m.tx);
            p.palw_exec_schedule = Some(s);
            p.palw_fast_final600 = Some(profile);
            let native = crate::palw_native_carriage_v22::NativeCarriageMassParamsV22::from_consensus_params(&p);
            s.check_minimum_plan_capacity(&native).unwrap();
            // Candidate terms alone still lack the selected predecessor.
            assert_eq!(
                p.check_t13_market_1_startup(),
                Err("T13-MARKET-1 requires an adopted market and funded service partition at H")
            );
            assert!(!p.t13_market_1_at(m.tx.activation_daa));
            p.palw_fast_final600.as_mut().unwrap().origin_ms ^= 1;
            assert_eq!(
                p.check_t13_market_1_startup(),
                Err("T13-MARKET-1 network, FastFinal600, clock or TX cut differs")
            );
            for bad in [
                SchedulePolicy { history_blocks: 13, ..s },
                SchedulePolicy { history_bytes_per_block: 8192, ..s },
                SchedulePolicy { max_schedule_slots: u64::MAX, ..s },
            ] {
                assert!(bad.check_minimum_plan_capacity(&native).is_err());
                // Re-pin the candidate clock so only capacity is wrong.
                profile.carrier_policy = Params::fast_final600_schedule_id(&bad);
                p.palw_fast_final600 = Some(profile);
                p.palw_exec_schedule = Some(bad);
                assert_eq!(
                    p.check_t13_market_1_startup(),
                    Err("T13-MARKET-1 cannot carry and retain one complete SCHEDULE round")
                );
            }
            for (axis, limit) in [(0, 1), (1, 1), (2, 1), (3, 1), (4, 1), (5, s.history_stock_bytes().unwrap())] {
                let mut short = s;
                short.schedule_partition.0[axis] = limit;
                assert!(short.check_minimum_plan_capacity(&native).is_err());
            }
        }
    }

    #[test]
    fn market_1_minimal_has_a_distinct_envelope_and_cannot_reopen_a_legacy_market() {
        let (old_stage, public, mut minimal) = market_exec_chain();
        let old = minimal.to_bytes().unwrap();
        let stage = market(false);
        minimal.common.schedule = stage.schedule;
        minimal.common.profile = stage.profile;
        assert!(minimal.check_exec_market(&public, Some(&stage)).is_err());
        minimal.common.version = T13_MARKET_1_VERSION;
        let mut bytes = minimal.to_bytes().unwrap();
        assert_eq!(PublicMinimalActivationV1::from_bytes(&bytes).unwrap(), minimal);
        assert!(minimal.check_exec_market(&public, Some(&old_stage)).is_err());
        let mut wallet = minimal;
        wallet.common.version = crate::palw_gc2::minimal_activation_v1::WALLET_POSITION_VERSION;
        // This fixture is the existing Mainnet contract, never an approved T13 genesis.
        assert!(!wallet.is_mainnet());
        assert!(wallet.to_bytes().is_err());
        assert!(wallet.id().is_err());
        bytes[..8].copy_from_slice(&old[..8]);
        assert!(PublicMinimalActivationV1::from_bytes(&bytes).is_err());
        assert!(!PublicMinimalActivationV1::from_bytes(&old).unwrap().is_t13_market_1());
    }

    #[test]
    fn market_1_recovery_uses_four_headers_and_an_exclusive_burst_gap() {
        let policy = RecoveryPolicy::T13_MARKET_1;
        for (history, wait) in [
            (vec![], 120_000),
            (vec![600_000, 480_000, 360_000], 120_000),
            (vec![600_000, 480_000, 360_000, 240_000, 120_000], 180_000),
            (vec![600_000, 420_000, 300_000, 180_000], 120_000),
        ] {
            let mut history = history.into_iter();
            let mut reads = 0;
            let at = policy.earliest(600_000, || {
                reads += 1;
                assert!(reads <= 4);
                Ok::<_, ()>(history.next())
            });
            assert_eq!(at, Ok(Some(600_000 + wait)));
        }
        assert_eq!(policy.earliest(0, || Err("missing")), Err("missing"));
        assert_eq!(policy.earliest(u64::MAX, || Ok::<_, ()>(None)), Ok(None));
    }
}
