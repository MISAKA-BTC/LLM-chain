//! A Minimal award has no deferred L row. At the committed award point its
//! own coinbase has not entered the UTXO set yet. The next selected block
//! applies the service debit before any reserve debit. A later retry also
//! spends on its child, whereas expiry spends in the expiry block itself.
use super::{
    *,
    market_expiry::{MarketBurn, ReserveDebit, ServiceDebit},
};
use crate::tx::{TransactionOutpoint, UtxoEntry};

type Output = (TransactionOutpoint, u64);

pub(super) struct ImmediateCustody {
    service: ServiceDebit,
    issued_at_tip: bool,
    reserve_pending: bool,
    live: Option<Output>,
    // Original, service change, and the mutually exclusive fill/burn changes.
    outputs: [Option<Output>; 4],
}

impl ImmediateCustody {
    fn project(
        award: &AwardReceipt,
        service: ServiceDebit,
        tip: Hash64,
        burn: Option<(Hash64, MarketBurn)>,
    ) -> Result<Self, &'static str> {
        award.check_conservation()?;
        let issued_at_tip = award.block == tip;
        let reserve_pending = award.gross_atoms != 0 && award.market_terminal == Some(tip);
        let original = (service.outpoint, service.input_sompi);
        let market = service.market_input().ok_or("missing Minimal market input")?;
        let amount = award.purchase.checked_add(award.lp_cash).ok_or("Minimal market sum overflow")?;
        if amount == 0 || amount > market.1 || (issued_at_tip && award.market_terminal.is_some_and(|block| block != tip)) {
            return Err("Minimal market disposition differs from original source");
        }
        let reserve = ReserveDebit {
            reference: service.reference, source_daa: service.source_daa, outpoint: market.0,
            input_sompi: market.1, reserve_sompi: amount,
        };
        let expiry = MarketBurn {
            claim: service.reference.claim, reference: service.reference, source_daa: service.source_daa,
            deadline: award.deadline, outpoint: market.0, input_sompi: market.1, burned_sompi: amount,
        };
        let expired = award.market_terminal.filter(|_| award.gross_atoms == 0);
        if expired.is_some_and(|block| block == award.block) || burn != expired.map(|block| (block, expiry)) {
            return Err("Minimal expiry differs from the selected market debit");
        }
        let fill_change = reserve.remainder_output();
        let burn_change = expiry.remainder_output();
        let live = if issued_at_tip {
            None
        } else if expired.is_some() {
            burn_change
        } else if award.market_terminal.is_none() || reserve_pending {
            Some(market)
        } else {
            fill_change
        };
        Ok(Self { service, issued_at_tip, reserve_pending, live, outputs: [Some(original), Some(market), fill_change, burn_change] })
    }

    pub(super) fn open(
        state: &PalwChainStateV2,
        claim: Hash64,
        award: &AwardReceipt,
    ) -> Result<(Self, u64, MinimalReviewAwardReceiptV2), &'static str> {
        let route = state.kernel_route.as_ref().ok_or("missing Minimal award ledger")?;
        let tip = state.last_point().ok_or("missing Minimal award point")?;
        let issued = minimal_review::credit_maturity(route, claim, award)?.ok_or("missing Minimal award commitment")?;
        let funding = state.moe3_issued_funding(claim).ok_or("missing Minimal award funding")?;
        let offer = state.minimal_review_original_offer(claim).map_err(|_| "invalid Minimal award Job")?
            .ok_or("missing Minimal award Job")?;
        award.check_minimal_window(&offer.offer.job.quote, issued)?;
        if award.market_terminal.is_none()
            && state.check_pending_clock(claim, award, &funding, Some(issued))?.offer != offer.offer.job.quote
        {
            return Err("Minimal retry differs from the original signed Job");
        }
        let retained = minimal_review::checked(route, claim, award)?.ok_or("missing Minimal issuance")?;
        if offer.id() != retained.quote.offer || offer.offer.job.class_id != award.model
            || issued > tip.daa_score || (tip.block == award.block && issued != tip.daa_score)
            || winner_permit::permit(route, award.reservation)?.map(|p| p.0) != Some(claim)
            || [row(b's', award.source.as_byte_slice()), row(b'w', award.work.as_byte_slice()), funding_owner_key(funding.outpoint)]
                .into_iter().any(|key| route.aux_row::<Hash64>(TABLE, &key) != Some(claim))
        {
            return Err("Minimal award differs from its Job, work, reservation or funding owner");
        }
        let custody = Self::open_debits(state, claim, award, &funding)?;
        Ok((custody, issued, retained))
    }

    // The v2 service-first debit chain predates Minimal. The retained
    // Minimal slot changes the actual issued amount and reimbursement.
    pub(super) fn open_debits(
        state: &PalwChainStateV2,
        claim: Hash64,
        award: &AwardReceipt,
        funding: &IssuedFunding,
    ) -> Result<Self, &'static str> {
        let route = state.kernel_route.as_ref().ok_or("missing immediate award ledger")?;
        let tip = state.last_point().ok_or("missing immediate award point")?;
        let service = ServiceDebit::from_native_award(route, claim, award, funding)?;
        let burn_key = [market_expiry::BURN, claim.as_byte_slice()].concat();
        let burn = route.aux.get(&(TABLE, burn_key)).map(|raw| borsh::from_slice(raw)).transpose()
            .map_err(|_| "invalid immediate expiry debit")?;
        let custody = Self::project(award, service, tip.block, burn)?;
        let due_service = state.moe3_due_service_debit()?.is_some_and(|d| d.reference.claim == claim);
        let due_reserve = state.moe3_due_reserve_debits()?.iter().any(|d| d.reference.claim == claim);
        if due_service != custody.service_pending() || due_reserve != custody.reserve_pending {
            return Err("immediate pending debit differs from selected award or retry");
        }
        Ok(custody)
    }

    fn service_pending(&self) -> bool {
        self.issued_at_tip && self.service.service_sompi != 0
    }

    pub(super) fn check_utxos(
        &self,
        genesis: Hash64,
        lookup: &mut impl FnMut(TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Result<(), &'static str> {
        for (i, output) in self.outputs.iter().enumerate() {
            let Some((point, _)) = *output else { continue };
            // With no service debit the original is also the market input.
            if self.outputs[..i].contains(output) {
                continue;
            }
            match (self.live.filter(|(id, _)| *id == point), lookup(point)) {
                (None, None) => {}
                (Some((_, amount)), Some(entry)) if entry.amount == amount && entry.is_coinbase
                    && entry.script_public_key == source_script(genesis, self.service.reference, true) => {}
                _ => return Err("immediate award UTXO differs from selected service and market debits"),
            }
        }
        Ok(())
    }

    pub(super) fn observation(
        &self,
        award: &AwardReceipt,
        issuance_daa: u64,
        issued_sompi: u64,
    ) -> serde_json::Value {
        let service = self.service.service_sompi;
        // project() checked this sum before constructing the view. The
        // pending amounts are separate from committed source debits.
        let reserve = (award.gross_atoms != 0).then(|| (award.purchase + award.lp_cash).to_string());
        serde_json::json!({
            "claim": self.service.reference.claim, "model": award.model, "awardBlock": award.block,
            "issuanceDaa": issuance_daa.to_string(), "actualIssuedSompi": issued_sompi.to_string(),
            "nominalSompi": award.coinbase.to_string(),
            "coinbasePending": self.issued_at_tip, "serviceDebitPending": self.service_pending(),
            "marketReserveDebitPending": self.reserve_pending, "marketTerminal": award.market_terminal,
            "serviceDebitSompi": (!self.service_pending() && service != 0).then(|| service.to_string()),
            "pendingServiceDebitSompi": self.service_pending().then(|| service.to_string()),
            "marketReserveDebitSompi": reserve.as_ref().filter(|_| !self.reserve_pending),
            "pendingMarketReserveDebitSompi": reserve.as_ref().filter(|_| self.reserve_pending),
            "expiryBurnSompi": (award.unallocated_cash != 0).then(|| award.unallocated_cash.to_string()),
            "expectedCustody": self.live.map(|(out, amount)| serde_json::json!({
                "transactionId": out.transaction_id, "index": out.index, "sompi": amount.to_string()
            }))
        })
    }
}

impl PalwChainStateV2 {
    /// Local receipt verification. An on-chain issuance is independent of
    /// whether the next selected block has staged its source debits yet.
    pub fn checked_minimal_award_issuance(&self, claim: Hash64) -> Result<MinimalReviewAwardReceiptV2, &'static str> {
        let award = self.moe3_award_receipt(claim).ok_or("missing selected Minimal award")?;
        let (_, _, retained) = ImmediateCustody::open(self, claim, &award)?;
        let route = self.kernel_route.as_ref().ok_or("missing Minimal award ledger")?;
        minimal_review::check_retained_confirmation(self, route, claim, award.source)?;
        Ok(retained)
    }
}

/// Stream only bound Minimal slots. Unawarded jobs have a separate prefix.
/// This is a same-point restore check, never an instruction to retry payout.
pub(super) fn check_restored(
    state: &PalwChainStateV2,
    genesis: Hash64,
    lookup: &mut impl FnMut(TransactionOutpoint) -> Option<UtxoEntry>,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let bad = PalwStateV2Error::DeltaMismatch;
    let prefix = [minimal_review::PREFIX, &[1]].concat();
    for ((_, key), _) in route.aux.range((TABLE, prefix.clone())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    {
        let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| bad("invalid Minimal award key"))?);
        let award = state.moe3_award_receipt(claim).ok_or(bad("missing Minimal award"))?;
        let (custody, _, _) = ImmediateCustody::open(state, claim, &award).map_err(bad)?;
        custody.check_utxos(genesis, lookup).map_err(bad)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    // Start at the native ServiceDebit boundary. Of 5 nominal Panel sompi
    // only 2 were reimbursed. The other 3 were never issued. The 5 BFT
    // sompi and 3 additional fees must stay in the original remainder.
    fn award(n: u64) -> (AwardReceipt, ServiceDebit) {
        let receipt = AwardReceipt {
            source: h(n + 1), block: h(n + 2), work: h(n + 3), model: h(n + 4), reservation: h(n + 5),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(44), 0)),
            coinbase: 100, purchase: 70, lp_cash: 20, panel: 5, bft: 5,
            bft_authority: h(45), bft_paid: false, deadline: 85, market_terminal: None, unallocated_cash: 0,
            gross_atoms: 0, lp_atoms: 0, miner_atoms: 0,
        };
        let debit = ServiceDebit {
            reference: Moe2AwardReference { claim: h(n), close: h(n + 6), slot: 1, attempt: [4; 32], reservation: receipt.reservation },
            outpoint: TransactionOutpoint::new(h(n + 7), 0), input_sompi: 100, service_sompi: 2, source_daa: 70,
        };
        (receipt, debit)
    }

    fn fill(award: &AwardReceipt, block: Hash64) -> AwardReceipt {
        AwardReceipt { market_terminal: Some(block), gross_atoms: 700, lp_atoms: 200, miner_atoms: 500, ..award.clone() }
    }

    fn entry(service: ServiceDebit, amount: u64) -> UtxoEntry {
        UtxoEntry::new(amount, source_script(h(100), service.reference, true), 75, true)
    }

    #[test]
    fn minimal_restore_visits_bound_slots_and_never_treats_a_reservation_as_paid() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let slot = |flag: u8| (TABLE, [minimal_review::PREFIX, &[flag], h(12).as_byte_slice()].concat());
        // The wire validator owns slot decoding. This tests the scope of
        // the same-point UTXO scan, including a missing award on restore.
        route.aux.insert(slot(0), Vec::new());
        state.kernel_route = Some(route);
        state.check_moe3_maturity_utxos(h(100), |_| panic!("unissued reservation has no funding")).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(slot(1), Vec::new());
        assert!(state.check_moe3_maturity_utxos(h(100), |_| panic!("missing award read a UTXO")).is_err());
    }

    #[test]
    fn minimal_two_models_restore_pending_retry_and_exact_change_after_reorg() {
        let (a, first) = award(10);
        let (b, second) = award(20);
        assert_ne!(a.model, b.model);
        let mut coins = HashMap::<TransactionOutpoint, UtxoEntry>::new();
        let check = |custody: &ImmediateCustody, coins: &HashMap<TransactionOutpoint, UtxoEntry>| {
            custody.check_utxos(h(100), &mut |key| coins.get(&key).cloned())
        };
        let issued = ImmediateCustody::project(&a, first, a.block, None).unwrap();
        assert!(issued.service_pending());
        check(&issued, &coins).unwrap();
        coins.insert(first.outpoint, entry(first, first.input_sompi));
        assert!(check(&issued, &coins).is_err());
        coins.clear();
        let (input, value) = first.market_input().unwrap();
        assert_eq!(value, 98);
        coins.insert(input, entry(first, value));
        let unfilled = ImmediateCustody::project(&a, first, h(19), None).unwrap();
        check(&unfilled, &coins).unwrap();

        // The old order retries as another model receives its own award.
        // Both reserve markers coexist, but only the older change exists.
        let retry = fill(&a, b.block);
        let direct = fill(&b, b.block);
        let left = ImmediateCustody::project(&retry, first, b.block, None).unwrap();
        let right = ImmediateCustody::project(&direct, second, b.block, None).unwrap();
        assert!(left.reserve_pending && !left.service_pending());
        assert!(right.reserve_pending && right.service_pending());
        let pending = right.observation(&direct, 72, 97);
        assert!(pending["serviceDebitSompi"].is_null() && pending["marketReserveDebitSompi"].is_null());
        assert_eq!(pending["pendingServiceDebitSompi"], "2");
        assert_eq!(pending["pendingMarketReserveDebitSompi"], "90");
        check(&left, &coins).unwrap();
        check(&right, &coins).unwrap();
        let settled_a = ImmediateCustody::project(&retry, first, h(30), None).unwrap();
        let settled_b = ImmediateCustody::project(&direct, second, h(30), None).unwrap();
        let applied = settled_b.observation(&direct, 72, 97);
        assert_eq!(applied["serviceDebitSompi"], "2");
        assert_eq!(applied["marketReserveDebitSompi"], "90");
        assert!(applied["pendingMarketReserveDebitSompi"].is_null());
        let (x, amount) = ReserveDebit::from_award(first, &retry).unwrap().remainder_output().unwrap();
        let (y, _) = ReserveDebit::from_award(second, &direct).unwrap().remainder_output().unwrap();
        assert_ne!(x, y);
        assert_eq!(amount, 8);
        coins.insert(x, entry(first, amount));
        coins.insert(y, entry(second, amount));
        assert!(check(&settled_a, &coins).is_err()); // both input and change
        coins.remove(&input);
        check(&settled_a, &coins).unwrap();
        check(&settled_b, &coins).unwrap();
        coins.insert(y, entry(first, amount));
        assert!(check(&settled_b, &coins).is_err()); // equal value, different owner
        coins.insert(y, entry(second, amount + 1));
        assert!(check(&settled_b, &coins).is_err());
        coins.insert(y, entry(second, amount));
        coins.get_mut(&y).unwrap().is_coinbase = false;
        assert!(check(&settled_b, &coins).is_err());
        assert!(check(&left, &coins).is_err());
        assert!(check(&right, &coins).is_err());
        coins.clear();
        coins.insert(input, entry(first, value));
        check(&left, &coins).unwrap();
        check(&right, &coins).unwrap();
    }

    #[test]
    fn minimal_expiry_and_fill_are_mutually_exclusive_even_without_a_service_debit() {
        let (mut a, mut service) = award(10);
        service.service_sompi = 0;
        service.input_sompi = 98;
        let pending = ImmediateCustody::project(&a, service, h(40), None).unwrap();
        assert!(!pending.service_pending());
        let mut reads = 0;
        pending.check_utxos(h(100), &mut |out| {
            if out != service.outpoint { return None; }
            reads += 1;
            Some(entry(service, 98))
        }).unwrap();
        assert_eq!(reads, 1);
        let filled = fill(&a, h(41));
        let reserve = ReserveDebit::from_award(service, &filled).unwrap().remainder_output().unwrap();
        let burn = MarketBurn {
            claim: service.reference.claim, reference: service.reference, outpoint: service.outpoint,
            input_sompi: 98, burned_sompi: 90, deadline: a.deadline, source_daa: service.source_daa,
        };
        let expired = burn.remainder_output().unwrap();
        assert_ne!(reserve.0, expired.0);
        assert_eq!(reserve.1, expired.1);
        a.market_terminal = Some(h(42));
        a.unallocated_cash = 90;
        assert!(ImmediateCustody::project(&a, service, h(42), None).is_err());
        assert!(ImmediateCustody::project(&a, service, h(42), Some((h(41), burn))).is_err());
        assert!(ImmediateCustody::project(&filled, service, h(42), Some((h(42), burn))).is_err());
        let at_expiry = ImmediateCustody::project(&a, service, h(42), Some((h(42), burn))).unwrap();
        let mut both = |out| (out == expired.0 || out == reserve.0).then(|| entry(service, 8));
        assert!(at_expiry.check_utxos(h(100), &mut both).is_err());
        let mut only_expiry = |out| (out == expired.0).then(|| entry(service, 8));
        at_expiry.check_utxos(h(100), &mut only_expiry).unwrap();
        let post_fill = ImmediateCustody::project(&filled, service, h(42), None).unwrap();
        assert!(post_fill.check_utxos(h(100), &mut only_expiry).is_err());
    }
}
