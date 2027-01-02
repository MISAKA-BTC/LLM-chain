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

#[test]
fn minimal_issuance_and_deferred_award_keep_the_original_inclusive_quote_end() {
    use super::maturity_receipt::restore_tests::fixture;
    let (route, claim, mut locked, mut receipt, funding, _) = fixture(true);
    let mut quote = locked.market.offer.clone();
    quote.deadline = locked.award_daa;
    receipt.deadline = quote.deadline;
    locked.market.offer = quote.clone();
    locked.check(&route, claim, &receipt, &funding).unwrap();
    for daa in [quote.deadline - 1, quote.deadline] {
        receipt.check_minimal_window(&quote, daa).unwrap();
    }
    assert!(receipt.check_minimal_window(&quote, quote.deadline + 1).is_err());
    locked.award_daa += 1;
    assert!(locked.check(&route, claim, &receipt, &funding).is_err());
    let extended = AwardReceipt { deadline: quote.deadline + 1, ..receipt.clone() };
    assert!(extended.check_minimal_window(&quote, quote.deadline).is_err());
    let filled = AwardReceipt {
        gross_atoms: 700, lp_atoms: 200, miner_atoms: 500, market_terminal: Some(receipt.block), ..receipt
    };
    assert!(filled.check_minimal_window(&quote, quote.valid_from - 1).is_err());
    filled.check_minimal_window(&quote, quote.valid_from).unwrap();
}

#[test]
fn expiry_reopens_selected_owners_and_cannot_consume_deferred_or_burnt_cash() {
    use super::{TABLE, funding_owner_key, market_expiry, maturity_receipt::restore_tests::fixture, row};
    use crate::palw_state_v2::{PalwBlockContextV2, PalwChainStateV2};
    let h = Hash64::from_u64_word;
    let (mut route, claim, locked, receipt, funding, _) = fixture(true);
    let pending = (TABLE, [market_expiry::PENDING, claim.as_byte_slice()].concat());
    let deadline = (TABLE, market_expiry::deadline_key(receipt.deadline, claim));
    let lock = (TABLE, row(b'L', claim.as_byte_slice()));
    let lock_bytes = route.aux.remove(&lock).unwrap();
    route.aux.insert(deadline.clone(), Vec::new());
    route.aux.insert(pending.clone(), borsh::to_vec(&(locked.award_daa, &locked.market)).unwrap());
    let permit = row(b'G', receipt.reservation.as_byte_slice());
    route.aux.insert((TABLE, permit.clone()), borsh::to_vec(&(claim, 300u64)).unwrap());
    let owners = [row(b's', receipt.source.as_byte_slice()), row(b'w', receipt.work.as_byte_slice()),
        row(b'a', &funding.attempt), funding_owner_key(funding.outpoint)];
    for k in &owners {
        route.aux.insert((TABLE, k.clone()), borsh::to_vec(&claim).unwrap());
    }
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    let due = receipt.deadline + 1;
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(401), daa_score: receipt.deadline, blue_score: 45, subsidy: 0 }));
    assert!(state.moe3_due_market_burn(receipt.deadline).unwrap().is_none());
    let first = state.moe3_due_market_burn(due).unwrap().unwrap();
    assert_eq!((first.input_sompi, first.burned_sompi, first.remainder_output().unwrap().1), (102, 90, 12));
    for k in owners.into_iter().chain([permit]) {
        let key = (TABLE, k);
        let original = state.kernel_route.as_mut().unwrap().aux.remove(&key).unwrap();
        assert!(state.moe3_due_market_burn(due).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(key, original);
        assert_eq!(state.moe3_due_market_burn(due).unwrap(), Some(first));
    }
    let burn = (TABLE, [market_expiry::BURN, claim.as_byte_slice()].concat());
    for (k, value) in [(lock, lock_bytes), (burn, borsh::to_vec(&(h(402), first)).unwrap())] {
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), value);
        assert!(state.moe3_due_market_burn(due).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&k);
        assert_eq!(state.moe3_due_market_burn(due).unwrap(), Some(first));
    }
    for (last, ok) in [(funding.source_daa, false), (locked.award_daa, true), (receipt.deadline, true), (due, false)] {
        let bytes = borsh::to_vec(&(last, &locked.market)).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(pending.clone(), bytes);
        assert_eq!(state.check_pending_clock(claim, &receipt, &funding, Some(locked.award_daa)).is_ok(), ok);
    }
    state.kernel_route.as_mut().unwrap().aux.insert(pending, borsh::to_vec(&(locked.award_daa, &locked.market)).unwrap());
    state.kernel_route.as_mut().unwrap().aux.remove(&deadline);
    assert!(state.check_pending_clock(claim, &receipt, &funding, None).is_err());
}
