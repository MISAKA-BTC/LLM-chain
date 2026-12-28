//! Check market terms on a proposed network before attempting adoption.
//! This module has no installer, default policy, or height selection.
use crate::{
    Hash64, config::params::Params, palw_attempt_v2::palw_network_domain_v2_for, palw_tx_profile::TxProfile,
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
};

impl Params {
    /// Used by prospective schedules and the selected V2 payout reader.
    /// A matching purpose domain alone cannot bind the target chain.
    pub(crate) fn check_market_tx_binding(
        &self,
        tx: &TxProfile,
        schedule: &SchedulePolicy,
        network: Hash64,
    ) -> Result<(), &'static str> {
        if !tx.matches_schedule(schedule) {
            return Err("EXEC_TX limits, allocation, clock, activation or purpose differ from SCHEDULE");
        }
        if tx.external_lock.is_some_and(|p| p.genesis != self.genesis.hash || p.network != network)
            || tx.external_payout.is_some_and(|p| p.genesis != self.genesis.hash || p.network != network)
        {
            return Err("market exit terms differ from the candidate network or genesis");
        }
        Ok(())
    }

    /// Network-independent structural check, including candidates without
    /// an adopted GC2 descriptor. Success is NOT activation. Startup must
    /// separately check immutable predecessor pins, protected work, the
    /// permitted network and the active schedule at the market boundary.
    pub fn preflight_market_tx_terms(&self) -> Result<(), &'static str> {
        let tx = self.palw_tx_profile.as_ref().ok_or("market requires explicit EXEC_TX terms")?;
        let schedule = self.palw_exec_schedule.as_ref().ok_or("EXEC_TX requires an explicit SCHEDULE")?;
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        self.check_market_tx_binding(tx, schedule, network)?;
        if tx.t13_market_1.is_some() {
            let book = self.palw_batch_auction.as_ref().ok_or("T13-MARKET-1 requires the pinned listing profile")?;
            tx.check_market_1_book(network, self.genesis.hash, book)?;
            if !book.fits_listing_supply(tx.market) {
                return Err("T13-MARKET-1 simultaneous listing commitments exceed the market window");
            }
        }
        self.check_moe3_market_fences()?;
        let Some(book) = self.palw_batch_auction else { return Ok(()) };
        if !book.valid() || book.activation_daa < tx.activation_daa {
            return Err("invalid market profile or market starts before its EXEC_TX clock");
        }
        if !book.fits_selected(network, tx.market) {
            return Err("market clearing and migration do not fit the committed EXEC_TX resource limits");
        }
        if !self.palw_current_protocol_active_at(book.activation_daa) || !self.moe3_market_burn_active(book.activation_daa) {
            return Err("market requires the current protocol and funded V2 deposits at its activation");
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        config::params::{DEVNET_PARAMS, ForkActivation, MAINNET_PARAMS, TESTNET_PARAMS},
        market_external_v2::PayoutPolicy,
        palw_state_v2::moe3_order::{
            batch::{Profile, venue::Policy},
            provisional::MarketLimitsV1,
        },
        palw_tx_profile::RecoveryPolicy,
        palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id,
    };

    fn example_terms(network: Hash64, genesis: Hash64, at: u64) -> (TxProfile, Profile) {
        let h = Hash64::from_u64_word;
        let candidate = TxProfile {
            activation_daa: 0,
            permits: 100,
            provisional: true,
            t13_market_1: None, external_lock: None,
            recovery: RecoveryPolicy { idle_ms: 3000, interval_ms: 2000, burst_limit: 2, cooldown_ms: 7000, max_inactivity_ms: 9000 },
            market: MarketLimitsV1 {
                max_blocks: 100,
                max_orders: 32,
                max_cash_flows: 32,
                max_account_orders: 32,
                max_model_orders: 32,
                max_delta_bytes: 1 << 22,
                max_changed_keys: 4096,
                max_ram_bytes: 1 << 22,
                max_disk_bytes: 1 << 23,
                max_io_bytes: 1 << 24,
                max_replay_ops: 50000,
                max_replay_millis: 1000,
                reserve_bytes_per_order: 32768,
                reserve_keys_per_order: 64,
            },
            external_payout: Some(PayoutPolicy {
                network,
                genesis,
                tx_profile: Hash64::default(),
                activation_daa: 0,
                service: h(11),
                asset: h(12),
                destination: h(13),
                escrow: h(14),
                owner: h(15),
                max_amount: 100,
                max_lock_fee: 2,
                max_payout_fee: 3,
                max_pending: 4,
                max_rows: 8,
                max_bytes: 65536,
            }),
        };
        let book = Profile {
            activation_daa: at,
            max_step_ms: 100,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 100,
            mdc: None,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        };
        (candidate, book)
    }

    fn bind(p: &mut Params, mut tx: TxProfile) {
        let mut schedule = crate::palw_gc2::minimal_activation_v1::fixture().1.schedule;
        tx.activation_daa = schedule.activation_daa;
        if let Some(exit) = tx.external_payout.as_mut() {
            exit.activation_daa = tx.activation_daa;
        }
        let id = tx.base_id();
        if let Some(exit) = tx.external_payout.as_mut() {
            exit.tx_profile = id;
        }
        schedule.allocation_policy = tx_policy_id(tx.permits, tx.provisional).unwrap();
        schedule.purpose_domain = tx.id();
        p.palw_exec_schedule = Some(schedule);
        p.palw_tx_profile = Some(tx);
    }

    #[test]
    fn candidate_checks_match_across_networks_without_arming_any_preset() {
        let h = Hash64::from_u64_word;
        for mut p in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
            assert!(p.palw_tx_profile_at(u64::MAX).is_none());
            assert!(p.market_external_payout_policy(u64::MAX).is_none());
            let network = palw_network_domain_v2_for(p.net.to_string().as_bytes(), Some(p.genesis.hash));
            let (candidate, book) =
                example_terms(network, p.genesis.hash, crate::palw_gc2::minimal_activation_v1::fixture().1.schedule.activation_daa);
            bind(&mut p, candidate);
            let tx = p.palw_tx_profile.unwrap();
            let at = tx.activation_daa;
            p.palw_current_protocol_v1 = Some(ForkActivation::new(at - 1));
            p.palw_moe3_market_burn_v2 = Some(ForkActivation::new(at));
            p.palw_batch_auction = Some(book);
            p.preflight_market_tx_terms().unwrap();
            // A valid candidate is still missing the adopted GC2 descriptor.
            assert!(p.validate_palw_v2().is_err());
            assert!(p.palw_tx_profile_at(at).is_none());
            assert!(p.market_external_payout_policy(at).is_none());
            let mut changed = tx;
            changed.external_payout.as_mut().unwrap().network = h(90);
            bind(&mut p, changed);
            assert!(p.preflight_market_tx_terms().is_err());
            changed = tx;
            changed.external_payout.as_mut().unwrap().genesis = h(91);
            bind(&mut p, changed);
            assert!(p.preflight_market_tx_terms().is_err());
            changed = tx;
            changed.market.reserve_keys_per_order -= 1;
            bind(&mut p, changed);
            assert!(p.preflight_market_tx_terms().is_err());
            bind(&mut p, tx);
            p.palw_exec_schedule.as_mut().unwrap().purpose_domain = h(92);
            assert!(p.preflight_market_tx_terms().is_err());
            bind(&mut p, tx);
            p.palw_batch_auction.as_mut().unwrap().activation_daa = at - 1;
            assert!(p.preflight_market_tx_terms().is_err());
            p.palw_batch_auction.as_mut().unwrap().activation_daa = at;
            p.palw_moe3_market_burn_v2 = Some(ForkActivation::new(at + 1));
            assert!(p.preflight_market_tx_terms().is_err());
            p.palw_moe3_market_burn_v2 = Some(ForkActivation::new(at - 1));
            assert!(p.preflight_market_tx_terms().is_err());
            p.palw_moe3_market_burn_v2 = Some(ForkActivation::new(at));
            p.palw_moe3_burn_only = Some(ForkActivation::new(at + 1));
            assert!(p.preflight_market_tx_terms().is_err());
            p.palw_moe3_burn_only = Some(ForkActivation::new(at));
            p.preflight_market_tx_terms().unwrap();
        }
    }

    pub(crate) fn market_stage() -> crate::palw_gc2::public_court_activation_v1::PublicCourtActivationV1 {
        use crate::palw_gc2::{mainnet_market::MarketV1, public_court_activation_v1::MAINNET_MARKET_VERSION};
        let (mut stage, _, _) = crate::palw_gc2::mainnet_contract_tests::chain();
        let at = stage.schedule.activation_daa;
        let (mut tx, book) = example_terms(stage.network, stage.genesis, at);
        tx.activation_daa = at;
        let id = tx.base_id();
        let payout = tx.external_payout.as_mut().unwrap();
        payout.activation_daa = at;
        payout.tx_profile = id;
        stage.version = MAINNET_MARKET_VERSION;
        stage.schedule.allocation_policy = tx_policy_id(tx.permits, tx.provisional).unwrap();
        stage.schedule.purpose_domain = tx.id();
        stage.profile.carrier_policy = Params::fast_final600_schedule_id(&stage.schedule);
        stage.profile.review.as_mut().unwrap().clock_policy = stage.profile.carrier_policy;
        stage.profile.retarget.as_mut().unwrap().clock_policy = stage.profile.carrier_policy;
        stage.market = Some(MarketV1 { tx, book });
        stage.validate().unwrap();
        stage
    }

    #[test]
    fn mainnet_mdc_reserves_history_before_approval_but_cannot_activate_without_it() {
        use crate::palw_gc2::{public_activation as p2, public_court_activation_v1 as court};
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        use crate::palw_native_resource_v1::NativeHeapV1;
        let profile_entries = |value: &court::PublicCourtActivationV1| {
            value.native_components_v1().into_iter()
                .filter(|field| field.component == "PublicCourtActivationV1.responsibility_profile")
                .map(|field| field.entries).collect::<Vec<_>>()
        };
        let mut stage = market_stage();
        let old = stage.to_bytes().unwrap();
        assert_eq!(profile_entries(&stage), [0]);
        stage.version = court::MAINNET_MDC_VERSION;
        assert!(stage.validate().is_err());
        let trial = crate::palw_state_v2::moe3_order::batch::mdc::Trial::MAINNET_V4;
        assert_eq!(trial.supply_limit, 15_000_000_000 * 100_000_000);
        stage.market.as_mut().unwrap().book.mdc = Some(trial);
        assert!(stage.validate().is_err());
        stage.responsibility_profile = Some(Hash64::from_bytes([7; 64]));
        assert_eq!(profile_entries(&stage), [1]);
        for field in 0..3 {
            let mut wrong = stage;
            let terms = wrong.market.as_mut().unwrap().book.mdc.as_mut().unwrap();
            match field {
                0 => terms.base_30_days += 1,
                1 => terms.supply_limit += 1,
                _ => terms.maturity_daa += 1,
            }
            assert!(wrong.validate().is_err());
        }
        let mut bytes = stage.to_bytes().unwrap();
        let mut candidate = MAINNET_PARAMS.clone();
        candidate.genesis.hash = stage.genesis;
        candidate.palw_exec_schedule = Some(stage.schedule);
        assert!(stage.market.unwrap().install(&mut candidate, &stage).is_err());
        assert!(candidate.palw_batch_auction.is_none());
        assert_eq!(court::PublicCourtActivationV1::from_bytes(&bytes).unwrap(), stage);
        let mut frame = NativeWireReaderV1::new(&bytes[8..], (bytes.len() - 8) as u64);
        court::PublicCourtActivationV1::scan_native_wire_v1(&mut frame).unwrap();
        assert_eq!(frame.remaining(), 0);
        bytes[..8].copy_from_slice(&old[..8]);
        assert!(court::PublicCourtActivationV1::from_bytes(&bytes).is_err());
        let (_, mut public, _) = crate::palw_gc2::mainnet_contract_tests::chain();
        assert!(public.validate_court_stage(&stage).is_err());
        public.version = p2::MAINNET_MDC_VERSION;
        public.rules.version = public.version;
        assert!(public.validate_court_stage(&market_stage()).is_err());
        assert!(public.validate_court_stage(&stage).is_err());
        assert!(public.to_bytes().is_err());
        let mut downgraded = stage;
        downgraded.version = court::MAINNET_MARKET_VERSION;
        assert!(downgraded.validate().is_err());
        stage.market.as_mut().unwrap().book.mdc.as_mut().unwrap().max_events = 1;
        assert!(stage.validate().is_err());
    }

    #[test]
    fn mainnet_market_wire_rejects_downgrades_and_unbound_terms() {
        use crate::palw_gc2::public_court_activation_v1::{MAINNET_VERSION, PublicCourtActivationV1 as Court};
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        let stage = market_stage();
        let bytes = stage.to_bytes().unwrap();
        assert_eq!(Court::from_bytes(&bytes).unwrap(), stage);
        let raw = &bytes[8..];
        let mut frame = NativeWireReaderV1::new(raw, raw.len() as u64);
        Court::scan_native_wire_v1(&mut frame).unwrap();
        assert_eq!(frame.remaining(), 0);
        assert!(Court::from_native_bytes(&raw[..raw.len() - 1]).is_err());
        assert!(Court::from_native_bytes(&[raw, &[0]].concat()).is_err());
        let mut old = stage;
        old.version = MAINNET_VERSION;
        assert!(old.to_bytes().is_err());
        old.market = None;
        let mut swapped = bytes;
        swapped[..8].copy_from_slice(&old.to_bytes().unwrap()[..8]);
        assert!(Court::from_bytes(&swapped).is_err());
        let mut wrong = stage;
        wrong.market.as_mut().unwrap().tx.external_payout.as_mut().unwrap().owner = Hash64::from_u64_word(991);
        assert!(wrong.validate().is_err());
        wrong = stage;
        wrong.market.as_mut().unwrap().book.activation_daa += 1;
        assert!(wrong.validate().is_err());
        wrong = stage;
        wrong.market.as_mut().unwrap().book.max_step_ms += 1;
        assert_ne!(stage.id().unwrap(), wrong.id().unwrap());
        wrong.market.as_mut().unwrap().book.listing = None;
        assert!(wrong.validate().is_err());
    }

    #[test]
    fn mainnet_market_needs_the_adopted_parent_and_later_payment_cut() {
        use crate::palw_gc2::{mainnet_contract_tests::chain, profile::Gc2Profile};
        let stage = market_stage();
        let (prior, public, mut minimal) = chain();
        let mut params = MAINNET_PARAMS;
        params.genesis.hash = stage.genesis;
        let at = stage.schedule.activation_daa;
        params.palw_current_protocol_v1 = Some(ForkActivation::new(at - 1));
        params.palw_public_court = Some(stage);
        params.palw_exec_schedule = Some(stage.schedule);
        params.palw_fast_final600 = Some(stage.profile);
        params.palw_resident_service_v3 = Some(at);
        let market = stage.market.unwrap();
        market.install(&mut params, &stage).unwrap();
        assert!(params.palw_market_book_at(at).is_none());
        assert!(params.palw_tx_profile_at(at).is_none());
        assert!(params.market_external_payout_policy(u64::MAX).is_none());
        assert!(market.install(&mut params, &prior).is_err());
        params.palw_batch_auction.as_mut().unwrap().max_step_ms += 1;
        assert!(market.install(&mut params, &stage).is_err());

        minimal.common.schedule = stage.schedule;
        minimal.common.profile = stage.profile;
        let p2 = Gc2Profile::from_public_activation(public).unwrap();
        assert!(p2.market_payment_contract_at(u64::MAX).is_none());
        let active = p2.with_public_minimal_activation(minimal).unwrap();
        assert!(active.market_payment_contract_at(minimal.activation_daa - 1).is_none());
        assert_eq!(active.market_payment_contract_at(minimal.activation_daa).unwrap().schedule, stage.schedule);
        assert!(active.market_payment_contract_at(at).is_none());
        let (legacy, old) = crate::palw_gc2::public_minimal_activation_v1::fixture();
        let other = Gc2Profile::from_public_activation(legacy).unwrap().with_public_minimal_activation(old).unwrap();
        assert!(other.market_payment_contract_at(u64::MAX).is_none());
    }
}
