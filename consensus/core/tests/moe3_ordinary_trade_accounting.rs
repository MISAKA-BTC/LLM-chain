//! RFC-0016 ordinary-trade accounting control for the RFC-0020 G14 acceptance test.
//! All values are local fixtures. The escrow, payment recipients and ledger burn
//! counter require selected-chain evidence for the same trade.

use kaspa_consensus_core::palw_model_lines_v1::split_owner_leg_v1;
use kaspa_consensus_core::palw_model_market_v1::{
    PalwModelFeeSplitV1,
    moe3::{MarketAmounts, Refusal, trade::Creator},
};

fn market() -> MarketAmounts {
    MarketAmounts {
        virtual_cash: 900,
        real_cash: 100,
        seed_floor: 100,
        inventory: 1_000_000,
        holders: 0,
        retired: 0,
        issued: 1_000_000,
    }
}

fn assert_fees(cash: PalwModelFeeSplitV1, creator: Creator) {
    assert_eq!(cash.burn, cash.gross / 20);
    assert_eq!(cash.registrant, if creator == Creator::LegacyRegistered { cash.gross / 100 } else { 0 });
    assert_eq!(cash.gross, cash.burn + cash.registrant + cash.net);
}

#[test]
fn ordinary_trade_rounding_and_reserve_match_the_position_and_cash_ledger() {
    for creator in [Creator::Genesis, Creator::Registered, Creator::LegacyRegistered] {
        for gross in [19, 20, 21, 99, 100, 101, 10_001] {
            let before = market();
            let buy = before.buy_atoms(gross, creator).unwrap();
            assert_eq!(buy.cash.gross, gross);
            assert_fees(buy.cash, creator);
            let reserve_in = u128::from(buy.cash.net);
            let atoms = before.inventory * reserve_in / (1_000 + reserve_in);
            assert_eq!(buy.atoms, atoms);
            assert_eq!(
                buy.after,
                MarketAmounts {
                    real_cash: before.real_cash + reserve_in,
                    inventory: before.inventory - atoms,
                    holders: atoms,
                    ..before
                }
            );

            let sell = buy.after.sell_atoms(atoms, creator).unwrap();
            let released = (1_000 + reserve_in) * atoms / before.inventory;
            assert_eq!(u128::from(sell.cash.gross), released);
            assert_eq!(sell.atoms, atoms);
            assert_fees(sell.cash, creator);
            assert_eq!(sell.after, MarketAmounts { real_cash: before.real_cash + reserve_in - released, ..before });
            assert!(sell.after.real_cash >= before.seed_floor);

            // No concurrent awards, subsidies or third-party moves in this control.
            // Attribute each fee leg only to the recipient in the respective fixture.
            let owner_and_contributor = |fee| {
                let split = split_owner_leg_v1(fee, 333, true);
                let contributor = fee * 333 / 1_000;
                assert_eq!(split, (contributor, fee - contributor));
                split
            };
            let (buy_contributor, buy_owner) = owner_and_contributor(buy.cash.registrant);
            let (sell_contributor, sell_owner) = owner_and_contributor(sell.cash.registrant);
            let owner = buy_owner + sell_owner;
            let contributor = buy_contributor + sell_contributor;
            let registrant = buy.cash.registrant + sell.cash.registrant;
            assert_eq!(owner + contributor, registrant);
            let burned = buy.cash.burn + sell.cash.burn;
            for returned in [0, owner, contributor, owner + contributor] {
                let retained_reserve = sell.after.real_cash - before.real_cash;
                let cash_out = u128::from(sell.cash.net + returned);
                assert!(cash_out <= u128::from(gross - burned));
                assert_eq!(cash_out + retained_reserve + u128::from(burned + registrant - returned), u128::from(gross));
            }
        }
    }
}

#[test]
fn sell_requires_withdrawable_real_cash_even_with_nonzero_virtual_liquidity() {
    let base = MarketAmounts { inventory: 999_000, holders: 1_000, ..market() };
    for before in [base, MarketAmounts { real_cash: 0, seed_floor: 0, virtual_cash: 1_000, ..base }] {
        // The curve quotes one sompi. Both initial states have zero spendable reserve.
        assert_eq!(before.sell_atoms(1_000, Creator::Genesis), Err(Refusal::OutsideQuote));
    }
    let available = MarketAmounts { seed_floor: 99, ..base };
    let sell = available.sell_atoms(1_000, Creator::Genesis).unwrap();
    assert_eq!((sell.cash.gross, sell.cash.net, sell.after.real_cash), (1, 1, available.seed_floor));
}
