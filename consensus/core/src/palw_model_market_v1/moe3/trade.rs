//! RFC-0016 §6. All user quantities are atoms. An internal reward purchase
//! takes the fee-free quote in the parent module.
use super::{MarketAmounts, Refusal, share};
use crate::palw_model_market_v1::{PalwModelFeeSplitV1, PalwModelFeesV1, palw_model_fee_split_with};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trade {
    pub atoms: u128,
    pub cash: PalwModelFeeSplitV1,
    pub after: MarketAmounts,
}

/// Origin comes from the admission ledger. Only the legacy contract adds a surcharge.
/// The approved HF recipient shares the ordinary fee. Never take that choice from an order or a caller flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Creator {
    Genesis,
    Registered,
    LegacyRegistered,
    Developer,
}

impl Creator {
    pub(crate) fn for_contract(self, burn_only: bool) -> Self {
        match self {
            Self::Genesis | Self::Developer => self,
            _ if burn_only => Self::Registered,
            _ => Self::LegacyRegistered,
        }
    }

    /// The existing book encodes the fee leg, not the model's identity.
    pub(crate) fn book_rate(self) -> Self {
        if matches!(self, Self::LegacyRegistered | Self::Developer) { self } else { Self::Genesis }
    }

    pub fn fees(self, gross: u64) -> PalwModelFeeSplitV1 {
        let fees = PalwModelFeesV1 {
            leg_permille: match self {
                Self::LegacyRegistered => PalwModelFeesV1::V1.leg_permille,
                _ => 0,
            },
            ..PalwModelFeesV1::V1
        };
        let mut split = palw_model_fee_split_with(gross, fees);
        if self == Self::Developer {
            split.registrant = gross / 100;
            split.burn -= split.registrant;
        }
        split
    }

    /// Bounds when a mirror receipt lacks the other order's prior gross.
    /// The original order is always checked against the exact cumulative split.
    pub fn valid_increment(self, gross: u64, burn: u64, leg: u64) -> bool {
        let total = if self == Self::Developer { burn.checked_add(leg) } else { Some(burn) };
        total.is_some_and(|v| (gross / 20..=gross.div_ceil(20)).contains(&v))
            && match self {
                Self::LegacyRegistered | Self::Developer => (gross / 100..=gross.div_ceil(100)).contains(&leg),
                _ => leg == 0,
            }
    }
}

impl MarketAmounts {
    pub fn buy_atoms(self, gross: u64, creator: Creator) -> Result<Trade, Refusal> {
        let x = self.effective_reserve()?;
        let cash = creator.fees(gross);
        let net = u128::from(cash.net);
        let atoms = share(self.inventory, net, x.checked_add(net).ok_or(Refusal::Overflow)?).0;
        if atoms == 0 {
            return Err(Refusal::LiquidityDust);
        }
        let after = Self {
            real_cash: self.real_cash.checked_add(net).ok_or(Refusal::Overflow)?,
            inventory: self.inventory - atoms,
            holders: self.holders.checked_add(atoms).ok_or(Refusal::Overflow)?,
            ..self
        };
        after.effective_reserve()?;
        Ok(Trade { atoms, cash, after })
    }

    pub fn sell_atoms(self, atoms: u128, creator: Creator) -> Result<Trade, Refusal> {
        let x = self.effective_reserve()?;
        if atoms == 0 || atoms > self.holders {
            return Err(Refusal::OutsideQuote);
        }
        let inventory = self.inventory.checked_add(atoms).ok_or(Refusal::Overflow)?;
        let gross = share(x, atoms, inventory).0;
        if gross == 0 {
            return Err(Refusal::LiquidityDust);
        }
        if gross > self.real_cash - self.seed_floor {
            return Err(Refusal::OutsideQuote);
        }
        let cash = creator.fees(u64::try_from(gross).map_err(|_| Refusal::Overflow)?);
        let after = Self { real_cash: self.real_cash - gross, inventory, holders: self.holders - atoms, ..self };
        after.effective_reserve()?;
        Ok(Trade { atoms, cash, after })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_developer_shares_only_the_existing_user_fee() {
        for gross in [0, 1, 19, 20, 95, 99, 100, 101, 190, u64::MAX] {
            let s = Creator::Developer.fees(gross);
            assert_eq!(s.net, Creator::Genesis.fees(gross).net);
            assert_eq!(s.registrant, gross / 100);
            assert_eq!(s.burn + s.registrant, gross / 20);
            assert_eq!(s.burn + s.registrant + s.net, gross);
            assert!(Creator::Developer.valid_increment(gross, s.burn, s.registrant));
        }
        let (a, b) = (Creator::Developer.fees(95), Creator::Developer.fees(190));
        assert_eq!((b.burn - a.burn, b.registrant - a.registrant), (4, 1));
        assert!(!Creator::Developer.valid_increment(100, 5, 1));
        assert_eq!(Creator::LegacyRegistered.fees(100).net, 94);
    }

    #[test]
    fn registered_fee_follows_acceptance_and_reorg_without_changing_origin() {
        use crate::config::params::{ForkActivation, palw_t12_shipped_params};
        let mut p = palw_t12_shipped_params();
        let ids = (p.consensus_params_id(), p.consensus_schedule_id());
        assert!(!p.moe3_burn_only_at(u64::MAX));
        p.palw_moe3_burn_only = Some(ForkActivation::never());
        assert_eq!(ids, (p.consensus_params_id(), p.consensus_schedule_id()));
        p.palw_moe3_burn_only = Some(ForkActivation::new(200));
        assert_ne!(ids.0, p.consensus_params_id());
        assert_ne!(ids.1, p.consensus_schedule_id());
        for (daa, leg) in [(199, 1), (200, 0), (201, 0), (199, 1)] {
            let rate = Creator::Registered.for_contract(p.moe3_burn_only_at(daa));
            let fee = rate.fees(101);
            assert_eq!((fee.burn, fee.registrant, fee.net), (5, leg, 96 - leg));
            assert_eq!(rate.book_rate().fees(101), fee);
            assert_eq!(Creator::Genesis.for_contract(p.moe3_burn_only_at(daa)).fees(101).net, 96);
        }
    }

    #[test]
    fn atom_trades_burn_only_for_both_origins_and_replay_the_old_leg() {
        for (creator, creator_fee, net) in
            [(Creator::Genesis, 0, 95_001), (Creator::Registered, 0, 95_001), (Creator::LegacyRegistered, 1_000, 94_001)]
        {
            let market = MarketAmounts::at_registration();
            let buy = market.buy_atoms(100_001, creator).unwrap();
            assert_eq!((buy.cash.burn, buy.cash.registrant, buy.cash.net), (5_000, creator_fee, net));
            assert_eq!(buy.atoms, buy.after.holders);
            assert_eq!(buy.after.inventory + buy.after.holders, market.issued);
            let sell = buy.after.sell_atoms(buy.atoms, creator).unwrap();
            assert_eq!(sell.cash.burn + sell.cash.registrant + sell.cash.net, sell.cash.gross);
            assert!(u128::from(sell.cash.gross) <= buy.after.real_cash);
            assert_eq!((sell.after.inventory, sell.after.holders), (market.inventory, 0));
            assert_eq!(sell.after.virtual_cash, market.virtual_cash);
            assert_eq!(
                MarketAmounts { seed_floor: buy.after.real_cash, ..buy.after }.sell_atoms(buy.atoms, creator),
                Err(Refusal::OutsideQuote)
            );
        }
    }
}
