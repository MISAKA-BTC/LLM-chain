//! RFC-0014, RFC-0016 §11.7 and RFC-0018 §11.1. Explicit opt-in;
//! neither an old 600-permit profile nor a v4 opening selects this contract.
use super::*;
use crate::{
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::moe3_order::batch::{Profile, mdc::Trial},
};

impl RecoveryPolicy {
    pub const T13_MARKET_1: Self =
        Self { idle_ms: 120_000, interval_ms: 120_000, burst_limit: 4, cooldown_ms: 180_000, max_inactivity_ms: 240_000 };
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

    pub(crate) fn check_market_1_book(&self, network: Hash64, genesis: Hash64, book: &Profile) -> Result<(), &'static str> {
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

impl Params {
    /// The reader never projects the new rules onto earlier market windows.
    /// A proposed or detached descriptor does not constitute an adoption.
    pub fn t13_market_1_at(&self, daa: u64) -> bool {
        let Some(tx) = self.palw_tx_profile_at(daa).filter(|tx| tx.t13_market_1.is_some()) else { return false };
        let Some(book) = self.palw_batch_auction.as_ref() else { return false };
        let Some(schedule) = self.palw_exec_schedule.as_ref() else { return false };
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        if !tx.matches_schedule(schedule) || tx.check_market_1_book(network, self.genesis.hash, book).is_err() {
            return false;
        }
        if !self.is_paid_devnet() {
            // palw_tx_profile_at already checked the Court and its public P2.
            return self.uses_genesis_contract();
        }
        self.isolated_gc2_profile_at(daa).is_some_and(|gc2| {
            gc2.exec_annex_at(daa)
                && gc2.minimal_activation().is_some_and(|m| {
                    m.is_t13_market_1() && m.genesis == self.genesis.hash && m.network == network && m.schedule == *schedule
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
