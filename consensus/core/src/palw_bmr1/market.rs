//! Terminal accounting for an authenticated retirement case. The settlement
//! owner supplies only mining escrow that is still unvested at the case cut.
//! Read the live market and its escrows once in the same native transaction.
use crate::palw_model_market_v1::moe3::{MarketAmounts, Refusal};
use borsh::{BorshDeserialize, BorshSerialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingMining {
    pub unissued_sompi: u128,
    pub escrow_sompi: u128,
    /// Escrowed atoms already included in the market's holder-side total.
    pub escrow_atoms: u128,
}

/// The terminal row has no spendable reserve or swap operation. Frozen
/// inventory and vested balances remain part of total POSITION issuance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ClosedMarket {
    pub original_virtual_cash: u128,
    pub original_seed_floor: u128,
    pub frozen_inventory: u128,
    pub vested_holder_atoms: u128,
    pub retired_atoms: u128,
    pub issued_atoms: u128,
    pub pool_burn_sompi: u128,
    pub mining_escrow_burn_sompi: u128,
    pub canceled_unissued_sompi: u128,
    pub mining_escrow_retired_atoms: u128,
}

impl ClosedMarket {
    pub fn from_live(market: MarketAmounts, mining: PendingMining) -> Result<Self, Refusal> {
        market.effective_reserve()?;
        let vested_holder_atoms = market.holders.checked_sub(mining.escrow_atoms).ok_or(Refusal::InvalidMarket)?;
        let retired_atoms = market.retired.checked_add(mining.escrow_atoms).ok_or(Refusal::Overflow)?;
        market.real_cash.checked_add(mining.escrow_sompi).ok_or(Refusal::Overflow)?;
        Ok(Self {
            original_virtual_cash: market.virtual_cash,
            original_seed_floor: market.seed_floor,
            frozen_inventory: market.inventory,
            vested_holder_atoms,
            retired_atoms,
            issued_atoms: market.issued,
            pool_burn_sompi: market.real_cash,
            mining_escrow_burn_sompi: mining.escrow_sompi,
            canceled_unissued_sompi: mining.unissued_sompi,
            mining_escrow_retired_atoms: mining.escrow_atoms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closes_real_reserve_preserving_vested_assets() {
        let market = MarketAmounts {
            virtual_cash: 10_000_000,
            real_cash: 103,
            seed_floor: 21,
            inventory: 800,
            holders: 170,
            retired: 30,
            issued: 1000,
        };
        let mining = PendingMining { unissued_sompi: 900, escrow_sompi: 13, escrow_atoms: 23 };
        let closed = ClosedMarket::from_live(market, mining).unwrap();
        assert_eq!((closed.pool_burn_sompi, closed.mining_escrow_burn_sompi, closed.canceled_unissued_sompi), (103, 13, 900));
        assert_eq!((closed.frozen_inventory, closed.vested_holder_atoms, closed.retired_atoms), (800, 147, 53));
        assert_eq!(closed.frozen_inventory + closed.vested_holder_atoms + closed.retired_atoms, closed.issued_atoms);
        assert_eq!(closed.original_seed_floor, 21);
        assert!(ClosedMarket::from_live(market, PendingMining { escrow_atoms: 171, ..mining }).is_err());
        assert!(ClosedMarket::from_live(market, PendingMining { escrow_sompi: u128::MAX, ..mining }).is_err());
    }
}
