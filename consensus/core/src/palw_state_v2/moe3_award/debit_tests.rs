use super::market_expiry::{MarketBurn, ReserveDebit, ServiceDebit};
use super::{AwardReceipt, Hash64, IssuedFunding, PalwBondKeyV2};
use crate::tx::TransactionOutpoint;

#[test]
fn issued_funding_preserves_fees_and_unpaid_bft_after_market_resolution() {
    let claim = Hash64::from_bytes([1; 64]);
    let id = Hash64::from_u64_word;
    let funding = IssuedFunding {
        outpoint: TransactionOutpoint::new(Hash64::from_bytes([4; 64]), 1),
        output_value: 103,
        attempt: [4; 32],
        source_daa: 50,
        expiry_close_slot: Some((id(8), 3)),
    };
    let mut receipt = AwardReceipt {
        source: id(2),
        block: id(3),
        work: id(4),
        model: id(5),
        reservation: id(6),
        miner: PalwBondKeyV2(TransactionOutpoint::new(id(7), 0)),
        coinbase: 100,
        purchase: 70,
        lp_cash: 20,
        panel: 5,
        bft: 5,
        bft_authority: id(10),
        bft_paid: false,
        deadline: 55,
        market_terminal: None,
        unallocated_cash: 0,
        gross_atoms: 0,
        lp_atoms: 0,
        miner_atoms: 0,
    };
    let legacy = IssuedFunding { expiry_close_slot: None, ..funding };
    assert!(ServiceDebit::from_award(claim, &receipt, &legacy).is_err());

    for (bft_paid, expected_service, expected_remainder) in [(false, 5, 8), (true, 10, 3)] {
        receipt.bft_paid = bft_paid;
        let service = ServiceDebit::from_award(claim, &receipt, &funding).unwrap();
        assert_eq!((service.outpoint, service.service_sompi), (funding.outpoint, expected_service));
        let (market_input, amount) = service.market_input().unwrap();
        let point = |hash: &str| TransactionOutpoint::new(hash.parse().unwrap(), 0);
        assert_eq!(
            market_input,
            point(
                "ab4b413b145bdefcbc279a65754954063ae3379f93981f6090285af3cc7b7c943e62db79ebbce3e9fcacc5e23786d4a21ca30ce1f4e63862056335e7e73e4a3e"
            )
        );
        assert_eq!(amount, 103 - expected_service);
        assert!(ReserveDebit::from_award(service, &receipt).is_err());

        let filled =
            AwardReceipt { market_terminal: Some(id(11)), gross_atoms: 700, lp_atoms: 200, miner_atoms: 500, ..receipt.clone() };
        filled.check_conservation().unwrap();
        assert!(filled.check_market_terminal_daa(receipt.deadline).is_ok());
        assert!(filled.check_market_terminal_daa(receipt.deadline + 1).is_err());
        let reserve = ReserveDebit::from_award(service, &filled).unwrap();
        assert_eq!((reserve.outpoint, reserve.input_sompi, reserve.reserve_sompi), (market_input, amount, 90));
        assert_eq!(
            reserve.remainder_output(),
            Some((
                point(
                    "602dff5e25944c19b986aa85738ec2023bb8bfbec233be6abd2948986eccd62bff532adb62a4ee7585b27d681f4a52b71570000ed51fbd5a0786574e90a63310"
                ),
                expected_remainder
            ))
        );

        let expired = AwardReceipt { market_terminal: Some(id(12)), unallocated_cash: 90, ..receipt.clone() };
        expired.check_conservation().unwrap();
        assert!(expired.check_market_terminal_daa(receipt.deadline).is_err());
        assert!(expired.check_market_terminal_daa(receipt.deadline + 1).is_ok());
        assert!(ReserveDebit::from_award(service, &expired).is_err());
        let burn = MarketBurn {
            claim,
            reference: service.reference,
            outpoint: market_input,
            input_sompi: amount,
            burned_sompi: expired.unallocated_cash,
            deadline: receipt.deadline,
            source_daa: funding.source_daa,
        };
        assert_eq!(
            burn.remainder_output(),
            Some((
                point(
                    "0ebf35ed52d3119562853b03a7ae992ba40c2a5104d0c63e91e589e1114310a8d4d73c88e3dd0acde1fed95f4d970139a9153b26cd7d7ff423411d52c0c4b2e0"
                ),
                expected_remainder
            ))
        );
    }
}
