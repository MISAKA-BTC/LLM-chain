//! One atomic POSITION purchase, permanent LP return and miner credit for
//! issuance, retry and deferred maturity. All arithmetic is in native units.
use super::*;
use crate::palw_model_market_v1::moe3::MarketQuote;
use kaspa_math::Uint256;

pub(crate) mod permanent;

// A pre-existing account must fit the holder total at this exact fill.
// Use the same check before funding, when writing, and at the replay edge.
fn miner_balance_after(held: u128, holders: u128, atoms: u128) -> Result<u128, &'static str> {
    if held > holders {
        return Err("MOE3 miner POSITION exceeds market holders");
    }
    held.checked_add(atoms).ok_or("MOE3 miner POSITION overflow")
}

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
        if self.market_terminal.is_some() || quote.gross_atoms >= live.inventory {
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
        let credited = miner_balance_after(held, live.holders, quote.miner_atoms)?;
        Ok((filled, credited))
    }
}

// Only the LP digest commits these fields. No additional ledger or nonce.
// The original Bond is still in AwardReceipt and remains liable as before.
#[derive(Clone, Copy, borsh::BorshSerialize)]
pub(super) struct WalletCredit {
    contract: Hash64,
    offer: Hash64,
    claim: Hash64,
    ticket: [u8; 32],
    recipient: Hash64,
}

fn account(award: &AwardReceipt, wallet: Option<WalletCredit>) -> Vec<u8> {
    match wallet {
        Some(w) => crate::palw_state_v2::moe3_order::wallet_position(award.model, w.recipient),
        None => position(award.model, award.miner),
    }
}

/// Resolve the acceptance-time Job, never the current Bond, operator or
/// maturity DAA. Final authenticated the Bond's original payout against
/// the registered beneficiary. Recheck that same commitment on replay.
pub(super) fn destination(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    award: &AwardReceipt,
) -> Result<Option<WalletCredit>, &'static str> {
    resolve(route, claim, award, minimal_review::position_origin(route, claim, award)?)
}

pub(super) fn resolve(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    award: &AwardReceipt,
    issuance: Option<minimal_review::PositionOrigin>,
) -> Result<Option<WalletCredit>, &'static str> {
    resolve_at_fill(route, claim, award, issuance, None)
}

// Only the original purchase position can supply this clock. Later
// service payments and a current snapshot are not purchase events.
fn check_wallet_fill_clock(
    award: &AwardReceipt, issued: u64, valid_from: u64, daa: u64,
) -> Result<(), &'static str> {
    let terminal = award.market_terminal.ok_or("missing Wallet purchase block")?;
    let immediate = terminal == award.block;
    // Minimal retries are enqueued at issuance and advance strictly
    // past the previous attempt. The signed upper bound is inclusive.
    if award.gross_atoms == 0 || !(valid_from..=award.deadline).contains(&daa)
        || (immediate && daa != issued) || (!immediate && daa <= issued)
    {
        return Err("Wallet POSITION purchase differs from issuance or signed purchase window");
    }
    Ok(())
}

pub(super) fn resolve_at_fill(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    award: &AwardReceipt,
    issuance: Option<minimal_review::PositionOrigin>,
    fill_daa: Option<u64>,
) -> Result<Option<WalletCredit>, &'static str> {
    use crate::palw_state_v2::{fast_jobs, gc2_original_receipt as original, gc2_protocol_profile, qf1_terminal_court as court};
    const BAD: &str = "MOE3 award differs from original Job or Final beneficiary";
    if issuance.is_none() && !route.aux.contains_key(&(TABLE, [original::SOURCE_PREFIX, claim.as_byte_slice()].concat())) {
        if route.aux.contains_key(&(TABLE, [original::PREFIX, claim.as_byte_slice()].concat())) { return Err(BAD); }
        return Ok(None);
    }
    let descriptor = gc2_protocol_profile::read_minimal_contract(route).map_err(|_| BAD)?;
    let Some(contract) = descriptor.filter(|v| v.credits_miner_wallet()) else {
        // Losing an accepted pin or changing a v8 descriptor cannot
        // silently convert a delayed Wallet payment into a Bond credit.
        if let Some(id) = issuance.map(|s| s.offer) {
            let pin = (TABLE, [fast_jobs::PUBLIC_CONTRACT, id.as_byte_slice()].concat());
            if let Some(raw) = route.aux.get(&pin) {
                let expected = descriptor.ok_or(BAD)?.id().map_err(|_| BAD)?;
                if borsh::from_slice::<Hash64>(raw).map_err(|_| BAD)? != expected { return Err(BAD); }
            }
        }
        return Ok(None);
    };
    let source = original::read_source(route, claim).map_err(|_| BAD)?.ok_or(BAD)?;
    if source.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
        return if issuance.is_none() { Ok(None) } else { Err(BAD) };
    }
    let offer = fast_jobs::execution::original_source_offer(route, &source).map_err(|_| BAD)?;
    let id = offer.id();
    let issued = issuance.filter(|s| s.offer == id).ok_or(BAD)?;
    if !contract.wallet_at_acceptance(offer.accepted.daa_score) { return Ok(None); }
    let job = &offer.offer.job;
    // The LP and Wallet readers can run before a full snapshot walk.
    // Reuse the issuance slot and original quote, never the retry clock.
    award.check_minimal_window(&job.quote, issued.issuance_daa)?;
    if let Some(daa) = fill_daa {
        check_wallet_fill_clock(award, issued.issuance_daa, job.quote.valid_from, daa)?;
    }
    if source.reservation != award.reservation || source.subject.work_key != award.work
        || source.work.network_id != contract.network || source.work.genesis_hash != contract.genesis
        || offer.offer.review.as_ref().is_none_or(|r| r.miner_bond != award.miner)
        || job.class_id != award.model
        || route.aux_row::<PalwBondKeyV2>(TABLE, &key(b'b', &claim.as_bytes())) != Some(award.miner)
    {
        return Err(BAD);
    }
    let subject = original::selected_final_owner(route, &source).map_err(|_| BAD)?;
    // A valid recipient on a different Final is not this payment. Check
    // the retained issuance, the Court pair and the work/attempt owner.
    let position = issued.final_position.ok_or(BAD)?;
    if position.1 != subject || crate::palw_state_v2::court6h::retained_final_position(route, claim).map_err(|_| BAD)? != Some(position) {
        return Err(BAD);
    }
    let final_key = [court::PUBLIC_FINAL.as_slice(), subject.as_byte_slice()].concat();
    let receipt: court::PublicFinalReceipt = route.aux_row(TABLE, &final_key).ok_or(BAD)?;
    if receipt.final_daa > issued.issuance_daa { return Err(BAD); }
    let recipient = registered_recipient(award, claim, source.open_daa, job.beneficiary, &receipt).ok_or(BAD)?;
    Ok(Some(WalletCredit {
        contract: contract.id().map_err(|_| BAD)?, offer: id, claim, ticket: source.subject.ticket, recipient,
    }))
}

fn registered_recipient(
    award: &AwardReceipt, claim: Hash64, open: u64, beneficiary: Hash64,
    receipt: &crate::palw_state_v2::qf1_terminal_court::PublicFinalReceipt,
) -> Option<Hash64> {
    (receipt.claim == claim && receipt.miner == award.miner && receipt.payout != Hash64::default()
        && (open..=award.deadline).contains(&receipt.final_daa)
        && crate::palw_tb1::exec_registration::bonded_beneficiary(&receipt.miner, receipt.payout) == beneficiary)
        .then_some(receipt.payout)
}

impl PalwChainStateV2 {
    /// Historical destination only. A filled award is not a second
    /// balance; sales, transfers or reservations may already have spent it.
    pub fn moe3_award_position_destination(&self, claim: Hash64) -> Result<Option<Hash64>, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing POSITION ledger")?;
        let award = self.confirmation_award(claim).map_err(|_| "invalid award receipt")?.ok_or("missing award receipt")?;
        let wallet = destination(route, claim, &award)?;
        let _ = permanent::check_destination(route, claim, &award, wallet).map_err(|_| "inconsistent POSITION award LP history")?;
        if wallet.is_some() {
            let funding = self.moe3_issued_funding(claim).ok_or("missing Wallet award funding")?;
            if !self.confirmation_owners_match(claim, &award, &funding).map_err(|_| "invalid Wallet award owners")? {
                return Err("Wallet award source is not consumed by this claim");
            }
        }
        Ok(wallet.map(|w| w.recipient))
    }
}

fn payment_target(
    state: &PalwChainStateV2, claim: Hash64, receipt: &AwardReceipt,
) -> Result<Option<WalletCredit>, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing POSITION ledger"))?;
    destination(route, claim, receipt).map_err(PalwStateV2Error::DeltaMismatch)
}

// A prior sale can still be on the book when the next Bond matures.
// Include its reservation in the backing check, never in the balance
// written by this fill. Use the market at this exact transition.
fn fill_account(
    state: &PalwChainStateV2, receipt: &AwardReceipt, wallet: Option<WalletCredit>, live: &MarketAmounts,
) -> Result<(Vec<u8>, u128), PalwStateV2Error> {
    let key = account(receipt, wallet);
    let held = match wallet {
        Some(w) => state.checked_holdings(receipt.model, &key, Some(w.recipient), Some(live))?,
        None => state.position_value(&key)?,
    };
    Ok((key, held))
}

pub(super) fn check_capacity(
    state: &PalwChainStateV2, claim: Hash64, receipt: &AwardReceipt, live: &MarketAmounts, atoms: u128,
) -> Result<(), PalwStateV2Error> {
    let target = payment_target(state, claim, receipt)?;
    let (_, held) = fill_account(state, receipt, target, live)?;
    miner_balance_after(held, live.holders, atoms).map_err(PalwStateV2Error::DeltaMismatch)?;
    Ok(())
}

pub(super) fn install_market(
    builder: &mut TransitionBuilder<'_>,
    claim: Hash64,
    block: Hash64,
    receipt: &mut AwardReceipt,
    quote: MarketQuote,
) -> Result<(), PalwStateV2Error> {
    let wallet = payment_target(&builder.state, claim, receipt)?;
    commit_fill(builder, block, receipt, quote, wallet)
}

fn commit_fill(
    builder: &mut TransitionBuilder<'_>, block: Hash64, receipt: &mut AwardReceipt,
    quote: MarketQuote, wallet: Option<WalletCredit>,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    if wallet.is_some() && !builder.extras.record_permanent_lp {
        return Err(bad("direct Wallet credit requires permanent LP history"));
    }
    let live = builder.state.read_moe3_market(receipt.model)?.ok_or(bad("MOE3 missing market at settlement"))?;
    let (account, held) = fill_account(&builder.state, receipt, wallet, &live)?;
    let (filled, atoms) = receipt.checked_fill(block, live, held, &quote).map_err(bad)?;
    if builder.extras.record_permanent_lp {
        permanent::record(builder, &filled, live, quote.after, wallet)?;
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
    fn maturity_capacity_rejects_a_destination_above_live_holders_before_debit() {
        let h = Hash64::from_u64_word;
        let (award, live) = opening();
        let quote = price(&award, live);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let check = |state: &PalwChainStateV2| check_capacity(state, h(90), &award, &live, quote.miner_atoms);
        check(&state).unwrap();
        for held in [live.holders, live.holders + 1, u128::MAX] {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, account(&award, None)), borsh::to_vec(&held).unwrap());
            let before = state.state_root();
            assert_eq!(check(&state).is_ok(), held == live.holders);
            assert_eq!(award.checked_fill(h(91), live, held, &quote).is_ok(), held == live.holders);
            assert_eq!(state.state_root(), before);
        }
        assert_eq!(miner_balance_after(10, 17, 3), Ok(13));
        assert!(miner_balance_after(u128::MAX, u128::MAX, 1).is_err());
    }

    #[test]
    fn direct_wallet_lp_replay_requires_the_issuance_clock_or_a_later_in_window_retry() {
        let (opening, live) = opening();
        let fill = |block| opening.checked_fill(block, live, 0, &price(&opening, live)).unwrap().0;
        let immediate = fill(opening.block);
        let delayed = fill(Hash64::from_u64_word(98));
        let check = |a: &AwardReceipt, issued, at| check_wallet_fill_clock(a, issued, 12, at);
        assert!(check(&opening, 12, 12).is_err());
        assert!(check(&immediate, 11, 11).is_err());
        assert!(check(&immediate, 12, 13).is_err());
        check(&immediate, 12, 12).unwrap();
        assert!(check(&delayed, 9, 11).is_err());
        assert!(check(&delayed, 12, 12).is_err());
        assert!(check(&delayed, 14, 13).is_err());
        check(&delayed, 9, 12).unwrap();
        check(&delayed, 12, opening.deadline).unwrap();
        assert!(check(&delayed, 12, opening.deadline + 1).is_err());
    }

    #[test]
    fn wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart() {
        use crate::palw_state_v2::{fast_jobs, gc2_original_receipt, qf1_terminal_court as court};
        let h = Hash64::from_u64_word;
        let payout = h(850);
        let (state, claim, offer, public_original) = court::wallet_award_source(payout);
        assert_eq!(state.fast_job_public_contract(offer).unwrap(), None);
        let original = state.gc2_original_source(claim).unwrap().unwrap();
        let job = state.fast_cycle_offer(offer).unwrap().unwrap().offer.job;
        let (mut award, _) = opening();
        award.model = job.quote.model;
        award.deadline = job.quote.deadline;
        award.miner = job.quote.funding_bond;
        award.reservation = original.reservation;
        award.work = original.subject.work_key;
        let subject = h(851);
        let mut route = state.kernel_route.unwrap();
        let mut receipt = court::PublicFinalReceipt {
            claim, approval: h(852), actor: h(853), duty: [4; 64], miner: award.miner, payout, final_daa: original.open_daa + 1,
        };
        let final_key = (TABLE, [court::PUBLIC_FINAL.as_slice(), subject.as_byte_slice()].concat());
        let pin = (TABLE, [fast_jobs::PUBLIC_CONTRACT, offer.as_byte_slice()].concat());
        let attempt = (TABLE, gc2_original_receipt::final_attempt_key(original.subject.attempt));
        route.aux.insert(attempt.clone(), borsh::to_vec(&(claim, subject)).unwrap());
        route.aux.insert((TABLE, key(b'W', &award.work.as_bytes())), borsh::to_vec(&(subject, receipt.final_daa)).unwrap());
        route.aux.insert((TABLE, key(b'b', &claim.as_bytes())), borsh::to_vec(&award.miner).unwrap());
        // Only test the recipient resolver. No approval, confirmation or
        // entitlement to issue is constructed by this component fixture.
        let block = h(856);
        let origin = minimal_review::PositionOrigin { offer, issuance_daa: receipt.final_daa, final_position: Some((block, subject)) };
        let read = |r: &PalwKernelRouteStateV1| resolve(r, claim, &award, Some(origin));
        assert!(read(&route).is_err());
        route.aux.insert(final_key.clone(), borsh::to_vec(&receipt).unwrap());
        // A public receipt alone is not the native Court pair, even after
        // reloading the original contract and full-width attempt indexes.
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        assert!(read(&restored).is_err());
        let index = (TABLE, public_original);
        let saved = restored.aux.remove(&index).unwrap();
        assert_eq!(borsh::from_slice::<Hash64>(&saved).unwrap(), original.original_block);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&restored).unwrap()).is_err());
        restored.aux.insert(index, saved);
        let marker = (TABLE, [court::POST_FINAL_SUBJECT.as_slice(), claim.as_byte_slice()].concat());
        let native = (TABLE, [b"fast600/native-final/v1/".as_slice(), claim.as_byte_slice()].concat());
        for r in [&mut route, &mut restored] {
            r.aux.insert(marker.clone(), borsh::to_vec(&subject).unwrap());
            assert!(read(r).is_err());
            r.aux.insert(native.clone(), borsh::to_vec(&(block, subject, 1u64)).unwrap());
        }
        assert!(destination(&route, claim, &award).is_err()); // no issuance sidecar
        for wrong in [
            minimal_review::PositionOrigin { offer: h(854), ..origin },
            minimal_review::PositionOrigin { issuance_daa: receipt.final_daa - 1, ..origin },
            minimal_review::PositionOrigin { issuance_daa: award.deadline + 1, ..origin },
            minimal_review::PositionOrigin { final_position: None, ..origin },
            minimal_review::PositionOrigin { final_position: Some((h(857), subject)), ..origin },
            minimal_review::PositionOrigin { final_position: Some((block, h(858))), ..origin },
        ] {
            assert!(resolve(&route, claim, &award, Some(wrong)).is_err());
        }
        let at_deadline = minimal_review::PositionOrigin { issuance_daa: award.deadline, ..origin };
        assert_eq!(resolve(&restored, claim, &award, Some(at_deadline)).unwrap().unwrap().recipient, payout);
        let live = opening().1;
        let retry = award.checked_fill(h(860), live, 0, &price(&award, live)).unwrap().0;
        let inspect = |at| resolve_at_fill(&restored, claim, &retry, Some(origin), Some(at));
        assert!(inspect(origin.issuance_daa).is_err());
        assert_eq!(inspect(award.deadline).unwrap().unwrap().recipient, payout);
        assert!(inspect(award.deadline + 1).is_err());
        let credit = read(&route).unwrap().unwrap();
        assert_eq!(credit.recipient, payout);
        assert_eq!(credit.ticket, original.subject.ticket);
        assert_eq!(read(&restored).unwrap().unwrap().recipient, payout);
        restored.aux.insert(marker.clone(), borsh::to_vec(&h(859)).unwrap());
        assert!(read(&restored).is_err());
        restored.aux.insert(marker.clone(), borsh::to_vec(&subject).unwrap());
        for k in [pin.clone(), attempt, final_key.clone(), marker, native,
            (TABLE, [gc2_original_receipt::SOURCE_PREFIX, claim.as_byte_slice()].concat())] {
            let saved = restored.aux.remove(&k).unwrap();
            assert!(read(&restored).is_err());
            restored.aux.insert(k, saved);
        }
        restored.aux.insert(pin, borsh::to_vec(&h(855)).unwrap());
        assert!(read(&restored).is_err());
        receipt.payout = receipt.actor;
        route.aux.insert(final_key, borsh::to_vec(&receipt).unwrap());
        assert!(read(&route).is_err());
    }

    #[test]
    fn wallet_award_requires_the_original_registered_final_beneficiary() {
        let h = Hash64::from_u64_word;
        let (a, _) = opening();
        let mut receipt = crate::palw_state_v2::qf1_terminal_court::PublicFinalReceipt {
            claim: h(12), approval: h(13), actor: h(14), duty: [15; 64], miner: a.miner, payout: h(16), final_daa: 50,
        };
        let registered = crate::palw_tb1::exec_registration::bonded_beneficiary(&a.miner, receipt.payout);
        let read = |r: &crate::palw_state_v2::qf1_terminal_court::PublicFinalReceipt| {
            registered_recipient(&a, h(12), 42, registered, r)
        };
        assert_eq!(read(&receipt), Some(h(16)));
        receipt.payout = h(14);
        assert_eq!(read(&receipt), None);
        receipt.payout = h(16);
        receipt.claim = h(13);
        assert_eq!(read(&receipt), None);
        receipt.claim = h(12);
        receipt.final_daa = 41;
        assert_eq!(read(&receipt), None);
        receipt.final_daa = 56;
        assert_eq!(read(&receipt), None);
        receipt.final_daa = 55;
        receipt.miner.0.index += 1;
        assert_eq!(read(&receipt), None);
    }

    #[test]
    fn wallet_status_distinguishes_missing_positions_from_damaged_replayed_balances() {
        use crate::{
            palw_state_v2::moe3_order::wallet_position,
            palw_user_status_v1::{PalwStatusViewV1 as View, palw_status_view_checked_with_cut_v1},
            palw_user_views_v1::PalwUserViewClockV1,
        };
        let h = Hash64::from_u64_word;
        let (base, live) = opening();
        let model = base.model;
        let owner = h(800);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let clock = PalwUserViewClockV1 { next_daa: 1, raw_depth: None, objective_offence: false };
        let read = |state: &PalwChainStateV2, view| palw_status_view_checked_with_cut_v1(state, &params, view, &clock, None);
        let wallet = View::Moe3Wallet(model, owner);
        let bond = View::Moe3Bond(model, base.miner);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = None;
        assert!(read(&state, wallet.clone()).is_err());
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let empty = read(&state, wallet.clone()).unwrap().unwrap();
        assert_eq!(empty["marketExists"], false);
        assert_eq!(empty["atoms"], "0");
        let market = (TABLE, key(b'n', model.as_byte_slice()));
        let wallet_key = (TABLE, wallet_position(model, owner));
        let old = (TABLE, position(model, base.miner));
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert(market.clone(), borsh::to_vec(&live).unwrap());
        route.aux.insert(wallet_key.clone(), borsh::to_vec(&3u128).unwrap());
        route.aux.insert(old.clone(), borsh::to_vec(&4u128).unwrap());
        assert_eq!(read(&state, wallet.clone()).unwrap().unwrap()["atoms"], "3");
        assert_eq!(read(&state, bond.clone()).unwrap().unwrap()["atoms"], "4");
        assert_eq!(state.moe3_position_view(model, owner, owner, None).unwrap().balance, 3);
        for bad in [vec![3], borsh::to_vec(&(live.holders + 1)).unwrap()] {
            state.kernel_route.as_mut().unwrap().aux.insert(wallet_key.clone(), bad);
            assert!(read(&state, wallet.clone()).is_err());
            assert!(state.moe3_position_view(model, owner, owner, None).is_err());
        }
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert(old, vec![4]);
        route.aux.remove(&wallet_key);
        assert!(read(&state, bond).is_err());
        assert_eq!(read(&state, wallet.clone()).unwrap().unwrap()["atoms"], "0");
        let claim = h(801);
        assert!(state.moe3_gc2_award_observation(claim).unwrap().is_none());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, row(b'r', claim.as_byte_slice())), vec![1]);
        assert!(read(&state, View::Moe3Award(claim)).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(market, vec![]);
        assert!(read(&state, wallet).is_err());
    }

    #[test]
    fn direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas() {
        use crate::palw_state_v2::moe3_order::wallet_position;
        let h = Hash64::from_u64_word;
        let (base, live) = opening();
        let model = base.model;
        let live = MarketAmounts { inventory: 600, holders: 17, issued: 620, ..live };
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&live).unwrap());
        route.aux.insert((TABLE, position(model, base.miner)), borsh::to_vec(&7u128).unwrap());
        route.aux.insert((TABLE, wallet_position(model, h(9))), borsh::to_vec(&10u128).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { record_permanent_lp: true, ..Default::default() };
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let seller_key = libcrux_ml_dsa::ml_dsa_87::portable::generate_key_pair([91; 32]);
        let seller = kaspa_hashes::blake2b_512_address_payload(seller_key.verification_key.as_ref());
        let mut sold_credit = None;
        for (i, recipient) in [h(9), h(9), seller].into_iter().enumerate() {
            let n = i as u64;
            let mut a = AwardReceipt { source: h(30 + n), work: h(40 + n), reservation: h(50 + n), ..base.clone() };
            a.miner.0.index += i as u32;
            let original = a.clone();
            let credit = WalletCredit { contract: h(11), offer: h(60 + n), claim: h(70 + n), ticket: [i as u8 + 1; 32], recipient };
            let before = b.state.moe3_market(model).unwrap();
            let q = price(&a, before);
            let after = q.after;
            let start = b.entries.len();
            let before_fill = b.state.clone();
            commit_fill(&mut b, h(22), &mut a, q, Some(credit)).unwrap();
            // No award/issuance sidecar has been posted by this component
            // fixture. None of its LP, pool or Wallet cuts is publishable.
            let incomplete = PalwStateDeltaV2 {
                point: PalwBlockContextV2 { block: h(22), daa_score: 22, blue_score: 22, subsidy: 0 },
                entries: b.entries[start..].to_vec(),
            };
            for cut in 1..=incomplete.entries.len() {
                assert!(crate::palw_state_v2::apply_delta_prefix_v2(&before_fill, &incomplete, cut, &params).is_err());
            }
            assert_eq!((a.gross_atoms, a.lp_atoms, a.miner_atoms), (4, 1, 3));
            assert_eq!(b.entries.len(), start + 3);
            let check = |entries: &[PalwDeltaEntryV2], target| permanent::check_credit(entries, start, &a, before, after, target);
            check(&b.entries, Some(credit)).unwrap();
            assert!(check(&b.entries, None).is_err());
            assert!(check(&b.entries, Some(WalletCredit { recipient: h(12), ..credit })).is_err());
            let mut wrong = b.entries.clone();
            if let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut wrong[start + 2] {
                *new = Some(borsh::to_vec(&99u128).unwrap());
            }
            assert!(check(&wrong, Some(credit)).is_err());
            // Equal deltas cannot justify a starting balance above all holders.
            if let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut wrong[start + 2] {
                *old = Some(borsh::to_vec(&(before.holders + 1)).unwrap());
                *new = Some(borsh::to_vec(&(after.holders + 1)).unwrap());
            }
            assert!(check(&wrong, Some(credit)).is_err());
            b.write_kernel_row_encoded_v1(TABLE, &row(b'r', credit.claim.as_byte_slice()), Some(&a)).unwrap();
            b.write_kernel_row_encoded_v1(TABLE, &row(b's', a.source.as_byte_slice()), Some(&credit.claim)).unwrap();
            let route = b.state.kernel_route.as_ref().unwrap();
            permanent::check_wallet_award(route, &a, credit).unwrap();
            for changed in [
                WalletCredit { recipient: h(12), ..credit }, WalletCredit { ticket: [99; 32], ..credit },
                WalletCredit { contract: h(13), ..credit }, WalletCredit { offer: h(14), ..credit },
            ] {
                assert!(permanent::check_destination(route, credit.claim, &a, Some(changed)).is_err());
            }
            // Re-quote an unfilled copy against the new price. The source is spent.
            if recipient == seller {
                sold_credit = Some((credit, a.clone(), original.clone()));
            }
            let mut retry = original.clone();
            let count = b.entries.len();
            assert!(commit_fill(&mut b, h(23), &mut retry, price(&original, after), Some(credit)).is_err());
            assert_eq!(count, b.entries.len());
            assert_eq!(b.state.moe3_wallet_atoms(model, recipient), [13, 16, 3][i]);
            assert_eq!(b.state.moe3_next_nonce(model, recipient).unwrap(), 0);
            assert_eq!(b.state.moe3_position_atoms(model, a.miner), if i == 0 { 7 } else { 0 });
            b.state.check_position_supply().unwrap();
        }
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
        let selected = b.state.state_root();
        for e in delta.iter().rev() { apply_delta_entry(&mut b.state, e, true).unwrap(); }
        assert_eq!(b.state.state_root(), parent.state_root());
        assert_eq!(b.state.moe3_wallet_atoms(model, h(9)), 10);
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 0);
        assert_eq!(b.state.moe3_position_atoms(model, base.miner), 7);
        b.state.check_position_supply().unwrap();
        // Restore the complete pre-fill route and replay the serialized fills
        // before passing the seller's actual Wallet balance to the signed book.
        let bytes = borsh::to_vec(b.state.kernel_route.as_ref().unwrap()).unwrap();
        b.state.kernel_route = Some(borsh::from_slice(&bytes).unwrap());
        assert_eq!(b.state.state_root(), parent.state_root());
        for e in &delta { apply_delta_entry(&mut b.state, e, false).unwrap(); }
        assert_eq!(b.state.state_root(), selected);
        assert_eq!(b.state.moe3_wallet_atoms(model, h(9)), 16);
        assert_eq!(b.state.moe3_wallet_atoms(model, seller), 3);
        assert_eq!(b.state.moe3_position_atoms(model, base.miner), 7);
        b.state.check_position_supply().unwrap();
        // Reuse the replayed Wallet row with no transfer or synthetic balance.
        let sold = b.state.check_direct_award_sale_fixture(model, seller, |open, reserved| {
            use crate::palw_state_v2::moe3_order::batch::reserved_wallet_atoms;
            let market = open.read_moe3_market(model).unwrap().unwrap();
            let next = WalletCredit { contract: h(11), offer: h(63), claim: h(73), ticket: [4; 32], recipient: seller };
            let mut other = AwardReceipt { source: h(33), work: h(43), reservation: h(53), ..base.clone() };
            other.miner.0.index += 3;
            let mut unpaid = other.clone();
            let (key, released) = fill_account(open, &other, Some(next), &market).unwrap();
            assert_eq!(released, 1);
            let mut fork = TransitionBuilder::new(open, &params, false, false, false, false, &extras);
            let quote = price(&other, market);
            let increment = quote.miner_atoms;
            commit_fill(&mut fork, h(99), &mut other, quote, Some(next)).unwrap();
            assert_eq!(fork.state.moe3_wallet_atoms(model, seller), released + increment);
            assert_eq!(reserved_wallet_atoms(&fork.state, model, seller).unwrap(), reserved);
            assert_eq!(fork.state.moe3_next_nonce(model, seller).unwrap(), 1);
            fork.state.check_position_supply().unwrap();
            let paid = fork.state.state_root();
            assert_eq!(fork.entries.len(), 3);
            for (i, e) in fork.entries.iter().enumerate().rev() {
                permanent::check_fill_backing(&fork.state, &fork.entries[i..]).unwrap();
                apply_delta_entry(&mut fork.state, e, true).unwrap();
            }
            assert_eq!(fork.state.state_root(), open.state_root());
            for (i, e) in fork.entries.iter().enumerate() {
                permanent::check_fill_backing(&fork.state, &fork.entries[i..]).unwrap();
                apply_delta_entry(&mut fork.state, e, false).unwrap();
            }
            assert_eq!(fork.state.state_root(), paid);
            assert_eq!(reserved_wallet_atoms(&fork.state, model, seller).unwrap(), reserved);

            // Free units alone fit, but together with the live ask exceed
            // the holder supply. Refuse before recording any permanent LP.
            let mut damaged = open.clone();
            damaged.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), borsh::to_vec(&market.holders).unwrap());
            // Equal credit differences can still hide a pre-purchase
            // overcommitment. A prefix must not look ahead to a later row.
            let mut excessive = fork.entries.clone();
            let after = fork.state.moe3_market(model).unwrap();
            if let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut excessive[2] {
                *old = Some(borsh::to_vec(&market.holders).unwrap());
                *new = Some(borsh::to_vec(&after.holders).unwrap());
            }
            permanent::check_credit(&excessive, 0, &other, market, after, Some(next)).unwrap();
            permanent::check_fill_backing(&damaged, &excessive[..2]).unwrap();
            assert!(permanent::check_fill_backing(&damaged, &excessive).is_err());
            let mut fork = TransitionBuilder::new(&damaged, &params, false, false, false, false, &extras);
            let quote = price(&unpaid, market);
            assert!(fill_account(&damaged, &unpaid, Some(next), &market).is_err());
            assert!(commit_fill(&mut fork, h(99), &mut unpaid, quote, Some(next)).is_err());
            assert!(fork.entries.is_empty());
            assert_eq!(fork.state.state_root(), damaged.state_root());
        });
        let (credit, filled, mut retry) = sold_credit.unwrap();
        let route = sold.kernel_route.as_ref().unwrap();
        permanent::check_wallet_award(route, &filled, credit).unwrap();
        // The component supplied WalletCredit directly. With no Original or
        // issuance sidecar a cold reader must refuse this partial ledger.
        assert!(destination(route, credit.claim, &filled).unwrap().is_none());
        assert_eq!(permanent::snapshot(route).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        let reload = borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(route).unwrap());
        assert_eq!(reload.err().unwrap().kind(), std::io::ErrorKind::InvalidData);
        // The sale changed the current balance, never the paid quantity.
        // Repricing an unfilled copy cannot grant a second credit.
        let mut again = TransitionBuilder::new(&sold, &params, false, false, false, false, &extras);
        let q = price(&retry, sold.moe3_market(model).unwrap());
        let count = again.entries.len();
        assert!(commit_fill(&mut again, h(25), &mut retry, q, Some(credit)).is_err());
        assert_eq!(again.entries.len(), count);
        assert_eq!(again.state.moe3_wallet_atoms(model, seller), 2);
        assert_eq!(again.state.moe3_wallet_atoms(model, h(9)), 16);
        assert_eq!(again.state.moe3_position_atoms(model, base.miner), 7);
        assert_eq!(again.state.moe3_next_nonce(model, seller).unwrap(), 2);
        assert_eq!(again.state.moe3_position_atoms(model, filled.miner), 0);
        assert_eq!(filled.miner_atoms, 3);
        again.state.check_position_supply().unwrap();

        // A later service release may change only its custody bit. Replay
        // sees the child state both before undo and after redo.
        let mut released = sold.clone();
        let paid = AwardReceipt { bft_paid: true, ..filled.clone() };
        let receipt = row(b'r', credit.claim.as_byte_slice());
        released.kernel_route.as_mut().unwrap().aux.insert((TABLE, receipt.clone()), borsh::to_vec(&paid).unwrap());
        let point = PalwBlockContextV2 { block: h(25), daa_score: 18, blue_score: 18, subsidy: 0 };
        let check = |old: &AwardReceipt, new: Option<&AwardReceipt>| {
            let change = PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE, key: receipt.clone(), old: Some(borsh::to_vec(old).unwrap()),
                new: new.map(|a| borsh::to_vec(a).unwrap()),
            };
            permanent::check_replay(&released, point, &[change])
        };
        // This component fixture built a Wallet LP with an explicit
        // recipient. The stored binding still opens with that recipient.
        // With no retained Job or Original the public reader and replay
        // must not reinterpret it as a payment to the historical Bond.
        let selected = permanent::check_destination(released.kernel_route.as_ref().unwrap(), credit.claim, &filled, Some(credit)).unwrap();
        assert_eq!(selected, Some(paid.clone()));
        assert!(released.moe3_award_position_destination(credit.claim).is_err());
        assert!(check(&filled, Some(&paid)).is_err());
        assert!(check(&paid, Some(&filled)).is_err());
        assert!(check(&filled, None).is_err());
        assert!(check(&filled, Some(&retry)).is_err());
        assert!(check(&AwardReceipt { work: h(999), ..filled.clone() }, Some(&paid)).is_err());
        assert!(check(&filled, Some(&AwardReceipt { miner: base.miner, ..paid.clone() })).is_err());
    }

    #[test]
    fn later_service_release_reopens_the_payment_even_without_a_new_market_delta() {
        let h = Hash64::from_u64_word;
        let claim = h(600);
        let (base, live) = opening();
        let q = price(&base, live);
        let (filled, _) = base.checked_fill(h(601), live, 0, &q).unwrap();
        let paid = AwardReceipt { bft_paid: true, ..filled.clone() };
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { record_permanent_lp: true, ..Default::default() };
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        permanent::record(&mut builder, &filled, live, q.after, None).unwrap();
        let receipt = row(b'r', claim.as_byte_slice());
        let route = builder.state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, receipt.clone()), borsh::to_vec(&paid).unwrap());
        route.aux.insert((TABLE, row(b's', filled.source.as_byte_slice())), borsh::to_vec(&claim).unwrap());
        let point = PalwBlockContextV2 { block: h(602), daa_score: 19, blue_score: 19, subsidy: 0 };
        let check = |s: &PalwChainStateV2, old: &AwardReceipt, new: Option<&AwardReceipt>| {
            let change = PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE, key: receipt.clone(), old: Some(borsh::to_vec(old).unwrap()),
                new: new.map(|a| borsh::to_vec(a).unwrap()),
            };
            permanent::check_replay(s, point, &[change])
        };
        assert_eq!(builder.state.moe3_award_position_destination(claim).unwrap(), None);
        check(&builder.state, &filled, Some(&paid)).unwrap();
        assert!(check(&builder.state, &paid, Some(&filled)).is_err());
        assert!(check(&builder.state, &filled, None).is_err());
        assert!(check(&builder.state, &filled, Some(&base)).is_err());
        assert!(check(&builder.state, &AwardReceipt { work: h(999), ..filled.clone() }, Some(&paid)).is_err());
        let lp = (TABLE, row(b'I', filled.source.as_byte_slice()));
        builder.state.kernel_route.as_mut().unwrap().aux.insert(lp.clone(), borsh::to_vec(&(live, h(603))).unwrap());
        assert!(builder.state.moe3_award_position_destination(claim).is_err());
        assert!(check(&builder.state, &filled, Some(&paid)).is_err());
        // Historical profiles without a permanent row remain readable.
        builder.state.kernel_route.as_mut().unwrap().aux.remove(&lp);
        assert_eq!(builder.state.moe3_award_position_destination(claim).unwrap(), None);
        check(&builder.state, &filled, Some(&paid)).unwrap();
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
        install_market(&mut builder, claim, h(15), &mut award, quote).unwrap();
        let len = builder.entries.len();
        assert!(permanent::record(&mut builder, &award, live, after, None).is_err());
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
    fn delayed_lp_fill_restores_the_pending_award_and_cannot_replay_as_first_issuance() {
        let h = Hash64::from_u64_word;
        let claim = h(10);
        let (pending, live) = opening();
        let receipt = row(b'r', claim.as_byte_slice());
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(b'n', pending.model.as_byte_slice())), borsh::to_vec(&live).unwrap());
        route.aux.insert((TABLE, receipt.clone()), borsh::to_vec(&pending).unwrap());
        route.aux.insert((TABLE, row(b's', pending.source.as_byte_slice())), borsh::to_vec(&claim).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { record_permanent_lp: true, ..Default::default() };
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let at = PalwBlockContextV2 { block: h(15), daa_score: 15, blue_score: 15, subsidy: 0 };
        let mut paid = pending.clone();
        install_market(&mut b, claim, at.block, &mut paid, price(&pending, live)).unwrap();
        b.write_kernel_row_encoded_v1(TABLE, &receipt, Some(&paid)).unwrap();
        permanent::check_replay(&b.state, at, &b.entries).unwrap();
        // The restored prefix must be before the LP or after the
        // matching purchase receipt. An unapplied suffix cannot repair
        // a partial credit, nor invalidate a complete earlier purchase.
        let mut delta = PalwStateDeltaV2 { point: at, entries: b.entries.clone() };
        let end = delta.entries.len();
        delta.entries.push(delta.entries[0].clone());
        let prefix = |n| crate::palw_state_v2::apply_delta_prefix_v2(&parent, &delta, n, &params);
        assert_eq!(prefix(0).unwrap().state_root(), parent.state_root());
        for cut in 1..end {
            assert!(prefix(cut).is_err(), "split LP and purchase receipt at {cut}");
        }
        assert_eq!(prefix(end).unwrap().state_root(), b.state.state_root());
        assert!(prefix(end + 1).is_err());
        // The same two row sets in the wrong order cannot restore the
        // release. A second complete pair must not reset the source either.
        let mut early = b.entries.clone();
        early.rotate_right(1);
        assert!(permanent::check_replay(&b.state, at, &early).is_err());
        let mut twice = b.entries.clone();
        twice.extend_from_slice(&b.entries);
        assert!(permanent::check_replay(&b.state, at, &twice).is_err());
        let mut bad = b.entries.clone();
        let i = bad.len() - 1;
        let mut other = pending.clone();
        other.miner.0.index += 1;
        for prior in [None, Some(other), Some(paid.clone())] {
            let PalwDeltaEntryV2::KernelRouteRow { key, old, .. } = &mut bad[i] else { panic!() };
            assert_eq!(*key, receipt);
            *old = prior.as_ref().map(|r| borsh::to_vec(r).unwrap());
            assert!(permanent::check_replay(&b.state, at, &bad).is_err());
        }
        let root = b.state.state_root();
        for entry in b.entries.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), parent.state_root());
        assert_eq!(b.state.moe3_award_receipt(claim), Some(pending));
        for entry in &b.entries {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        permanent::check_replay(&b.state, at, &b.entries).unwrap();
        assert_eq!(b.state.state_root(), root);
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
            mdc: Some(mdc::Trial { base_7_days: 7_000_000 * 100_000_000, supply_limit: u64::MAX, max_events: 0, maturity_daa: 2 }),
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
        assert!(install_market(&mut b, claim, r.block, &mut r, bad_quote).is_err());
        assert!(b.entries.is_empty() && r.market_terminal.is_none());
        let quote = price(&r, live);
        let after = quote.after;
        install_market(&mut b, claim, r.block, &mut r, quote).unwrap();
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
