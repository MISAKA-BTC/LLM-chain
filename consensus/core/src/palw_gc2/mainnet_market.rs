//! RFC-0014 / RFC-0016. A reviewed Court commits the entire market,
//! including the book (which is not part of the EXEC_TX purpose digest).
//! P2 installs the clock and TX together. Payout also needs selected Minimal.
use super::public_court_activation_v1::PublicCourtActivationV1 as Court;
use crate::{
    Hash64,
    config::params::{ForkActivation, Params},
    market_external_v2::PayoutPolicy,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, native_struct, wire::wire_struct},
    palw_state_v2::moe3_order::{batch::Profile, provisional::MarketLimitsV1},
    palw_tx_profile::{RecoveryPolicy, TxProfile},
};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketV1 {
    pub tx: TxProfile,
    pub book: Profile,
}

impl MarketV1 {
    // The Court identity commits the exact TX/book and BMR1 policy before
    // the P2 parent exists. Actual use also requires the pinned opening.
    fn check_release(&self, stage: &Court, params: &Params) -> Result<(), &'static str> {
        if stage.version == super::public_court_activation_v1::MAINNET_MDC_VERSION
            && (stage.market.as_ref() != Some(self)
                || !stage.is_mainnet()
                || self.book.mdc != Some(crate::palw_state_v2::moe3_order::batch::mdc::Trial::MAINNET_V4)
                || params.palw_bmr1_policy.is_none_or(|policy|
                    policy.from_daa > stage.profile.activation_daa || Some(policy.id()) != stage.responsibility_profile))
        {
            return Err("Mainnet v4 market or responsibility policy differs from the Court contract");
        }
        Ok(())
    }

    pub(super) fn check(&self, stage: &Court) -> Result<(), &'static str> {
        let tx = self.tx;
        // Court precedes the selected migration parent. Reserve the full cost
        // here, then require the exact authenticated history at P2.
        let fits = match stage.version {
            super::public_court_activation_v1::MAINNET_MARKET_VERSION =>
                self.book.mdc.is_none() && self.book.fits_selected(stage.network, tx.market),
            super::public_court_activation_v1::MAINNET_MDC_VERSION =>
                self.book.mdc == Some(crate::palw_state_v2::moe3_order::batch::mdc::Trial::MAINNET_V4)
                    && tx.activation_daa == stage.profile.activation_daa
                    && self.book.fits_with_history(tx.market, true),
            _ => false,
        };
        if tx.t13_market_1.is_some() {
            if stage.version != super::public_court_activation_v1::MAINNET_MDC_VERSION {
                return Err("T13-MARKET-1 requires the MDC and responsibility contract");
            }
            tx.check_market_1_book(stage.network, stage.genesis, &self.book)?;
        }
        if !stage.is_mainnet()
            || !tx.provisional
            || tx.external_lock.is_some()
            || !tx.matches_schedule(&stage.schedule)
            || tx.external_payout.is_some_and(|p| p.genesis != stage.genesis || p.network != stage.network)
            || !self.book.valid()
            || self.book.activation_daa != tx.activation_daa
            || self.book.listing.is_none()
            || !fits
        {
            return Err("Mainnet market differs from its network, listing, clock, capacity or EXEC_TX contract");
        }
        Ok(())
    }

    pub(super) fn matches(&self, p: &Params) -> bool {
        let at = Some(ForkActivation::new(self.tx.activation_daa));
        p.palw_tx_profile == Some(self.tx)
            && p.palw_batch_auction == Some(self.book)
            && p.palw_moe3_burn_only == at
            && p.palw_moe3_market_burn_v2 == at
    }

    pub(crate) fn install(&self, p: &mut Params, stage: &Court) -> Result<(), &'static str> {
        self.check(stage)?;
        self.check_release(stage, p)?;
        let at = Some(ForkActivation::new(self.tx.activation_daa));
        if !p.uses_genesis_contract()
            || p.genesis.hash != stage.genesis
            || stage.market.as_ref() != Some(self)
            || p.palw_exec_schedule != Some(stage.schedule)
            || p.palw_tx_profile.is_some_and(|v| v != self.tx)
            || p.palw_batch_auction.is_some_and(|v| v != self.book)
            || p.palw_moe3_burn_only.is_some() && p.palw_moe3_burn_only != at
            || p.palw_moe3_market_burn_v2.is_some() && p.palw_moe3_market_burn_v2 != at
        {
            return Err("Mainnet market cannot replace existing TX, book or fee terms");
        }
        // Called only on a prospective copy. The caller commits after all
        // predecessor, protected work and schedule checks have passed.
        p.palw_tx_profile = Some(self.tx);
        p.palw_batch_auction = Some(self.book);
        p.palw_moe3_burn_only = at;
        p.palw_moe3_market_burn_v2 = at;
        p.preflight_market_tx_terms()
    }
}

impl Params {
    /// Params are validated before startup. A schedule candidate, Court
    /// alone or a user-supplied TxProfile must never create market rights.
    pub(crate) fn mainnet_market_at(&self, daa: u64) -> Option<MarketV1> {
        let stage = self.palw_public_court.as_ref()?;
        let market = stage.market?;
        let at = market.tx.activation_daa;
        if daa < at
            || !self.uses_genesis_contract()
            || self.genesis.hash != stage.genesis
            || !stage.is_mainnet()
            || (market.tx.t13_market_1.is_some() && market.check(stage).is_err())
            || market.check_release(stage, self).is_err()
            || !market.matches(self)
            || self.palw_exec_schedule != Some(stage.schedule)
            || self.palw_fast_final600 != Some(stage.profile)
            || self.palw_resident_service_v3 != Some(at)
        {
            return None;
        }
        let profile = self.palw_public_gc2?;
        let public = profile.public_activation()?;
        (public.is_mainnet()
            && public.matches_mdc_stage(stage)
            && public.manifest.activation_daa == at
            && public.manifest.genesis == stage.genesis
            && public.manifest.network == stage.network
            && self.mainnet_tb1_generation_profile_at(public.manifest.bootstrap.daa_score).is_some()
            && profile.active_at(daa))
        .then_some(market)
    }

    /// The selected book is never inferred from the presence of a TX permit.
    pub fn palw_market_book_at(&self, daa: u64) -> Option<Profile> {
        let book = self.palw_batch_auction.filter(|book| daa >= book.activation_daa)?;
        if self.is_paid_devnet() {
            self.palw_tx_profile_at(daa)?;
            return Some(book);
        }
        self.mainnet_market_at(daa).map(|m| m.book)
    }
}

native_struct!(MarketV1; tx,book);
native_struct!(TxProfile; activation_daa, permits,provisional,market,recovery,t13_market_1,external_lock,external_payout);
native_struct!(MarketLimitsV1;max_blocks,max_orders,max_cash_flows,max_account_orders,max_model_orders,max_delta_bytes,
    max_changed_keys,max_ram_bytes,max_disk_bytes,max_io_bytes,max_replay_ops,max_replay_millis,reserve_bytes_per_order,reserve_keys_per_order);
native_struct!(RecoveryPolicy;idle_ms,interval_ms,burst_limit,cooldown_ms,max_inactivity_ms);
wire_struct!(PayoutPolicy; Hash64,Hash64,Hash64,u64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,u64,u64,u32,u32,u64);
wire_struct!(MarketLimitsV1; u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64);
wire_struct!(RecoveryPolicy;u64,u64,u16,u64,u64);
impl NativeWireScanV1 for MarketV1 {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        r.step()?;
        let mut shape = <(u64, u16, bool, MarketLimitsV1, RecoveryPolicy)>::scan_native_wire_v1(r)?;
        r.step()?;
        match r.byte()? {
            0 => (),
            2 => shape = shape.merge(PayoutPolicy::scan_native_wire_v1(r)?)?,
            3 => shape = shape.merge(Hash64::scan_native_wire_v1(r)?)?,
            4 => {
                shape = shape.merge(Hash64::scan_native_wire_v1(r)?)?;
                shape = shape.merge(PayoutPolicy::scan_native_wire_v1(r)?)?;
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        shape.merge(Profile::scan_native_wire_v1(r)?)
    }
}

impl super::profile::Gc2Profile {
    /// A configured P2 profile alone is insufficient for an external payment.
    /// Keep the original isolated cut and require the *later* public cut as
    /// well as its exact P2 parent on Mainnet.
    pub(crate) fn market_payment_contract_at(self, daa: u64) -> Option<crate::palw_state_v2::gc2_protocol_profile::MinimalContract> {
        use crate::palw_state_v2::gc2_protocol_profile::MinimalContract;
        match MinimalContract::at(self, daa)? {
            v @ MinimalContract::Isolated(_) if self.public_activation_id().is_none() => Some(v),
            v @ MinimalContract::Public(m)
                if m.is_mainnet()
                    && self.public_activation_id() == Some(m.prior_public_activation_id)
                    && self.public_activation().is_some_and(|public| {
                        public.is_mainnet()
                            && public.manifest.genesis == m.genesis
                            && public.manifest.network == m.network
                            && public.manifest.activation_daa == m.schedule.activation_daa
                    })
                    && m.base_profile_id == self.id()
                    && self.active_at(daa) =>
            {
                Some(v)
            }
            _ => None,
        }
    }
}
