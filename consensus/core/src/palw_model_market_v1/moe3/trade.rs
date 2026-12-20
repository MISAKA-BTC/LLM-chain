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

/// The admission ledger authenticates the original creator entitlement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Creator {
    Genesis,
    Registered,
}

impl Creator {
    pub(crate) fn fees(self, gross: u64) -> PalwModelFeeSplitV1 {
        let fees = PalwModelFeesV1 {
            leg_permille: match self { Self::Genesis => 0, Self::Registered => PalwModelFeesV1::V1.leg_permille },
            ..PalwModelFeesV1::V1
        };
        palw_model_fee_split_with(gross, fees)
    }
}

impl MarketAmounts {
    pub fn buy_atoms(self, gross: u64, creator: Creator) -> Result<Trade, Refusal> {
        let x = self.effective_reserve()?;
        let cash = creator.fees(gross);
        let net = u128::from(cash.net);
        let atoms = share(self.inventory, net, x.checked_add(net).ok_or(Refusal::Overflow)?).0;
        if atoms == 0 { return Err(Refusal::LiquidityDust); }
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
        if atoms == 0 || atoms > self.holders { return Err(Refusal::OutsideQuote); }
        let inventory = self.inventory.checked_add(atoms).ok_or(Refusal::Overflow)?;
        let gross = share(x, atoms, inventory).0;
        if gross == 0 { return Err(Refusal::LiquidityDust); }
        if gross > self.real_cash - self.seed_floor { return Err(Refusal::OutsideQuote); }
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
    fn atom_trades_preserve_supply_and_charge_the_original_creator_schedule() {
        for (creator, creator_fee, net) in [(Creator::Genesis, 0, 95_001), (Creator::Registered, 1_000, 94_001)] {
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
            assert_eq!(MarketAmounts { seed_floor: buy.after.real_cash, ..buy.after }.sell_atoms(buy.atoms, creator),
                Err(Refusal::OutsideQuote));
        }
    }
}
