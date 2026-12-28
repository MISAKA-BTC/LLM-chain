//! One atomic POSITION purchase, permanent LP return and miner credit for
//! issuance, retry and deferred maturity. All arithmetic is in native units.
use super::*;
use crate::palw_model_market_v1::moe3::MarketQuote;
use kaspa_math::Uint256;

pub(crate) mod permanent;

impl AwardReceipt {
    /// The original nominal amount sets both market legs. The actual
    /// issuance includes only the effective Panel amount, plus the full
    /// BFT allocation whether assigned to seats or retained at source.
    pub(super) fn check_issued_legs(&self, issued: u64, allocated_service: u64, bft_planned: bool) -> Result<(), &'static str> {
        self.check_conservation()?;
        let paid_bft = if bft_planned { self.bft } else { 0 };
        let effective_panel = allocated_service.checked_sub(paid_bft).ok_or("MOE3 funded BFT service missing")?;
        if effective_panel > self.panel
            || self
                .purchase
                .checked_add(self.lp_cash)
                .and_then(|market| market.checked_add(self.bft))
                .and_then(|cash| cash.checked_add(effective_panel))
                != Some(issued)
        {
            return Err("MOE3 market and service legs do not equal actual issuance");
        }
        Ok(())
    }

    /// Reopen the exact live market at commit, after any preceding trades in
    /// this same candidate. Verify floor(B*U/(X+B)) without another division.
    fn checked_fill(&self, block: Hash64, live: MarketAmounts, held: u128, quote: &MarketQuote) -> Result<(Self, u128), &'static str> {
        self.check_conservation()?;
        if self.market_terminal.is_some() || held > live.holders || quote.gross_atoms >= live.inventory {
            return Err("MOE3 market is closed or has inconsistent POSITION balances");
        }
        let filled = Self {
            market_terminal: Some(block),
            gross_atoms: quote.gross_atoms,
            lp_atoms: quote.lp_atoms,
            miner_atoms: quote.miner_atoms,
            ..self.clone()
        };
        filled.check_conservation()?;
        let purchase = u128::from(self.purchase);
        let reserve = live.effective_reserve().map_err(|_| "MOE3 invalid live reserve")?;
        let buy_reserve = reserve.checked_add(purchase).ok_or("MOE3 purchase reserve overflow")?;
        let wide = Uint256::from_u128;
        let numerator = wide(purchase) * wide(live.inventory);
        // gross < inventory, so the upper endpoint fits u128 as well.
        if wide(quote.gross_atoms) * wide(buy_reserve) > numerator || wide(quote.gross_atoms + 1) * wide(buy_reserve) <= numerator {
            return Err("MOE3 purchase no longer matches the live curve");
        }
        // Return the LP atoms to inventory. Only miner atoms become a
        // spendable balance. Neither service allocation enters the reserve.
        let after = MarketAmounts {
            real_cash: live
                .real_cash
                .checked_add(purchase)
                .and_then(|cash| cash.checked_add(self.lp_cash.into()))
                .ok_or("MOE3 LP reserve overflow")?,
            inventory: live.inventory - quote.miner_atoms,
            holders: live.holders.checked_add(quote.miner_atoms).ok_or("MOE3 holder overflow")?,
            ..live
        };
        if quote.after != after || after.effective_reserve().is_err() {
            return Err("MOE3 market does not conserve the purchased and returned POSITION");
        }
        let credited = held.checked_add(quote.miner_atoms).ok_or("MOE3 miner POSITION overflow")?;
        Ok((filled, credited))
    }
}

pub(super) fn install_market(
    builder: &mut TransitionBuilder<'_>,
    block: Hash64,
    receipt: &mut AwardReceipt,
    quote: MarketQuote,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let account = position(receipt.model, receipt.miner);
    let held = builder.state.position_value::<u128>(&account)?;
    let live = builder.state.read_moe3_market(receipt.model)?.ok_or(bad("MOE3 missing market at settlement"))?;
    let (filled, atoms) = receipt.checked_fill(block, live, held, &quote).map_err(bad)?;
    if builder.extras.record_permanent_lp {
        permanent::record(builder, &filled, live, quote.after)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &receipt.model.as_bytes()), Some(&quote.after))?;
    builder.write_kernel_row_encoded_v1(TABLE, &account, Some(&atoms))?;
    *receipt = filled;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_model_market_v1::moe3::{QuoteLimits, allocate_coinbase, auction::PERIOD_MS},
        palw_state_v2::moe3_order::batch::{Profile, mdc},
        tx::TransactionOutpoint,
    };

    fn opening() -> (AwardReceipt, MarketAmounts) {
        let h = Hash64::from_u64_word;
        let receipt = AwardReceipt {
            source: h(3),
            block: h(4),
            work: h(5),
            model: h(6),
            reservation: h(7),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(8), 1)),
            coinbase: 103,
            purchase: 73,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: h(9),
            bft_paid: false,
            deadline: 55,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        let live = MarketAmounts {
            virtual_cash: 9990,
            real_cash: 10,
            seed_floor: 3,
            inventory: 100_000,
            holders: 7,
            retired: 3,
            issued: 100_010,
        };
        (receipt, live)
    }

    fn price(receipt: &AwardReceipt, market: MarketAmounts) -> MarketQuote {
        let nominal = u128::from(receipt.coinbase);
        let budget = allocate_coinbase(nominal, nominal, &[(receipt.model, 1)]).unwrap().models[&receipt.model];
        let limits = QuoteLimits {
            max_purchase: receipt.purchase.into(),
            max_lp_cash: receipt.lp_cash.into(),
            min_miner_atoms: 1,
            max_gross_atoms: u128::MAX,
            max_lp_atoms: u128::MAX,
            expected_gross_atoms: None,
        };
        market.quote(budget, limits).unwrap().unwrap()
    }

    #[test]
    fn minimal_actual_issuance_keeps_the_nominal_market_and_unassigned_bft() {
        let (r, live) = opening();
        for assigned in [false, true] {
            for reimbursed in 0..=r.panel {
                let actual = r.coinbase - r.panel + reimbursed;
                let services = reimbursed + if assigned { r.bft } else { 0 };
                r.check_issued_legs(actual, services, assigned).unwrap();
                assert!(r.check_issued_legs(actual - 1, services, assigned).is_err());
                assert!(r.check_issued_legs(actual, services + 1, assigned).is_err());
            }
        }
        assert!(r.check_issued_legs(104, 6, false).is_err());
        let quote = price(&r, live);
        let (filled, _) = r.checked_fill(r.block, live, 7, &quote).unwrap();
        filled.check_issued_legs(100, 2, false).unwrap();
        assert_eq!((filled.gross_atoms, filled.lp_atoms, filled.miner_atoms), (724, 198, 526));
        assert!(filled.checked_fill(r.block, live, 7, &quote).is_err());
        assert!(r.checked_fill(r.block, live, 8, &quote).is_err());
        // A stale quote with a locally balanced after-state still cannot
        // price against the reserve before another order.
        let later = MarketAmounts { real_cash: live.real_cash + 1000, ..live };
        let mut stale = price(&r, live);
        stale.after.real_cash += 1000;
        assert!(r.checked_fill(r.block, later, 7, &stale).is_err());
        let mut wrong = price(&r, live);
        wrong.after.real_cash += r.bft as u128;
        assert!(r.checked_fill(r.block, live, 7, &wrong).is_err());
        let mut shifted = price(&r, live);
        shifted.after.inventory -= 1;
        shifted.after.holders += 1;
        assert!(r.checked_fill(r.block, live, 7, &shifted).is_err());
    }

    #[test]
    fn permanent_lp_reopens_original_curve_without_turning_receipt_into_balance() {
        let h = Hash64::from_u64_word;
        let claim = h(10);
        let (mut award, live) = opening();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(b'n', award.model.as_byte_slice())), borsh::to_vec(&live).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { record_permanent_lp: true, ..Default::default() };
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let quote = price(&award, live);
        let after = quote.after;
        install_market(&mut builder, h(15), &mut award, quote).unwrap();
        let len = builder.entries.len();
        assert!(permanent::record(&mut builder, &award, live, after).is_err());
        assert_eq!(builder.entries.len(), len);
        assert_eq!(after.seed_floor, live.seed_floor);
        assert_eq!(after.inventory + award.miner_atoms, live.inventory);
        let route = builder.state.kernel_route.as_mut().unwrap();
        let receipt = (TABLE, row(b'r', claim.as_byte_slice()));
        let source = (TABLE, row(b's', award.source.as_byte_slice()));
        let lp = (TABLE, row(b'I', award.source.as_byte_slice()));
        route.aux.insert(receipt.clone(), borsh::to_vec(&award).unwrap());
        route.aux.insert(source.clone(), borsh::to_vec(&claim).unwrap());
        permanent::check_history(route, true).unwrap();
        let opening = route.aux.remove(&lp).unwrap();
        assert!(permanent::check_history(route, true).is_err());
        permanent::check_history(route, false).unwrap();
        let (_, digest) = borsh::from_slice::<(MarketAmounts, Hash64)>(&opening).unwrap();
        let shifted = MarketAmounts { real_cash: live.real_cash + 1, ..live };
        route.aux.insert(lp.clone(), borsh::to_vec(&(shifted, digest)).unwrap());
        assert!(permanent::snapshot(route).is_err());
        route.aux.insert(lp, opening);
        route.aux.insert(source.clone(), borsh::to_vec(&h(11)).unwrap());
        assert!(permanent::snapshot(route).is_err());
        route.aux.insert(source, borsh::to_vec(&claim).unwrap());
        // A later service payment is independent of the original fill.
        award.bft_paid = true;
        route.aux.insert(receipt.clone(), borsh::to_vec(&award).unwrap());
        permanent::check_history(route, true).unwrap();
        award.miner.0.index += 1;
        route.aux.insert(receipt, borsh::to_vec(&award).unwrap());
        assert!(permanent::snapshot(route).is_err());
    }

    #[test]
    fn mdc24_issue_position_and_permanent_lp_share_one_reversible_journal() {
        let (mut r, live) = opening();
        let h = Hash64::from_u64_word;
        let claim = h(10);
        let profile = Profile {
            activation_daa: 10,
            max_step_ms: PERIOD_MS,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            listing: None,
            mdc: Some(mdc::Trial { base_30_days: 30_000_000 * 100_000_000, supply_limit: u64::MAX, max_events: 0, maturity_daa: 2 }),
        };
        assert!(profile.valid());
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        // Start from a selected market with a prior, unspent miner balance.
        route.aux.insert((TABLE, b"MOE3/batch/v1/clock".to_vec()), borsh::to_vec(&(1u64, 1u64, profile)).unwrap());
        route.aux.insert((TABLE, key(b'n', r.model.as_byte_slice())), borsh::to_vec(&live).unwrap());
        route.aux.insert((TABLE, position(r.model, r.miner)), borsh::to_vec(&7u128).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { batch_auction: Some(profile), record_permanent_lp: true, ..Default::default() };
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let mut bad_quote = price(&r, live);
        bad_quote.lp_atoms += 1;
        bad_quote.miner_atoms -= 1;
        assert!(install_market(&mut b, r.block, &mut r, bad_quote).is_err());
        assert!(b.entries.is_empty() && r.market_terminal.is_none());
        let quote = price(&r, live);
        let after = quote.after;
        install_market(&mut b, r.block, &mut r, quote).unwrap();
        r.check_issued_legs(103, 5, false).unwrap();
        mdc::issue(&mut b, claim, &r, 103, 103).unwrap();
        b.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&r)).unwrap();
        for k in [row(b's', r.source.as_byte_slice()), row(b'w', r.work.as_byte_slice()), row(b'a', &[11; 32])] {
            b.write_kernel_row_encoded_v1(TABLE, &k, Some(&claim)).unwrap();
        }
        assert!(mdc::issue(&mut b, claim, &r, 103, 103).is_err());
        assert_eq!((after.inventory, after.holders, after.real_cash), (99_474, 533, 103));
        let root = b.state.state_root();
        let check = |state: &PalwChainStateV2| {
            assert_eq!(state.state_root(), root);
            assert_eq!(state.mdc_trial().unwrap().unwrap().balances(), (0, 103));
            state.check_position_supply().unwrap();
            let mut selected = state.clone();
            let mut previous = parent.clone();
            let point = PalwBlockContextV2 { block: h(22), daa_score: 12, blue_score: 12, subsidy: 103 };
            selected.last_point = Some(point);
            previous.last_point = Some(PalwBlockContextV2 { block: h(21), daa_score: 11, ..point });
            let difference = |child: &PalwChainStateV2, prior: &PalwChainStateV2| child.mdc24_new_issuance(prior, Some(profile), h(1));
            assert_eq!(difference(&selected, &previous).unwrap(), Some(103));
            assert_eq!(difference(&selected, &selected).unwrap(), Some(0));
            previous.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, b"MOE3/batch/v1/clock".to_vec()));
            assert!(difference(&selected, &previous).is_err());
            previous.last_point.as_mut().unwrap().daa_score = 9;
            assert_eq!(difference(&selected, &previous).unwrap(), Some(103));
            assert_eq!(state.moe3_market(r.model), Some(after));
            assert_eq!(state.moe3_position_atoms(r.model, r.miner), 533);
            assert_eq!(state.moe3_award_receipt(claim).as_ref(), Some(&r));
            let selected = state.kernel_route.as_ref().unwrap();
            let restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(selected).unwrap()).unwrap();
            assert_eq!(&restored, selected);
            permanent::check_history(&restored, true).unwrap();
            assert!(permanent::check_history(&restored, false).is_err());
        };
        check(&b.state);
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
        let at = PalwBlockContextV2 { block: r.block, daa_score: 12, blue_score: 12, subsidy: 103 };
        permanent::check_replay(&b.state, at, &delta).unwrap();
        assert!(permanent::check_replay(&b.state, PalwBlockContextV2 { block: h(55), ..at }, &delta).is_err());
        let mut bad = delta.clone();
        let i = bad.iter().position(|entry|
            matches!(entry, PalwDeltaEntryV2::KernelRouteRow { key, .. } if key.starts_with(b"MOE3I"))
        ).unwrap();
        let mut missing = bad.clone();
        missing.remove(i);
        assert!(permanent::check_replay(&b.state, at, &missing).is_err());
        bad.swap(i + 1, i + 2);
        assert!(permanent::check_replay(&b.state, at, &bad).is_err());
        for e in delta.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), parent.state_root());
        assert_eq!(b.state.mdc_trial().unwrap().unwrap().balances(), (0, 0));
        assert_eq!(b.state.moe3_position_atoms(r.model, r.miner), 7);
        assert_eq!(b.state.moe3_market(r.model), Some(live));
        assert!(b.state.moe3_award_receipt(claim).is_none());
        assert!(!b.state.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, row(b'I', r.source.as_byte_slice()))));
        for e in &delta {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        check(&b.state);
    }
}
