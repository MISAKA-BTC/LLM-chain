//! Prospective source contract. Only the unused purchase and LP cash can be retired.
use super::*;
use crate::tx::TransactionOutpoint;
use std::ops::Bound::{Excluded, Unbounded};

pub(crate) const PENDING: &[u8] = b"MOE3/v2/pending/";
pub(crate) const DEADLINE: &[u8] = b"MOE3/v2/deadline/";
pub(crate) const CURSOR: &[u8] = b"MOE3/v2/retry-cursor";
pub(crate) const BURN: &[u8] = b"MOE3/v2/burn/";
pub(crate) const SERVICE: &[u8] = b"MOE3/v2/service-debit";
pub(crate) const AWARD_RESERVE: &[u8] = b"MOE3/v2/award-reserve";
pub(crate) const RETRY_RESERVE: &[u8] = b"MOE3/v2/retry-reserve";
pub(crate) const TOTAL: &[u8] = b"MOE3/v2/burned-sompi";

fn index(prefix: &[u8], claim: Hash64) -> Vec<u8> {
    [prefix, claim.as_byte_slice()].concat()
}
pub(crate) fn deadline_key(daa: u64, claim: Hash64) -> Vec<u8> {
    [DEADLINE, &daa.to_be_bytes(), claim.as_byte_slice()].concat()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct MarketBurn {
    pub claim: Hash64,
    pub outpoint: TransactionOutpoint,
    pub reference: Moe2AwardReference,
    pub input_sompi: u64,
    pub burned_sompi: u64,
    pub deadline: u64,
    pub source_daa: u64,
}

pub(super) fn remainder(domain: &[u8], source: TransactionOutpoint, claim: Hash64, input: u64, debit: u64) -> Option<(TransactionOutpoint, u64)> {
    use sha3::{Digest, Sha3_512};
    let amount = input.checked_sub(debit)?;
    if amount == 0 { return None; }
    let id = Sha3_512::new().chain_update(domain).chain_update(source.transaction_id.as_byte_slice())
        .chain_update(source.index.to_be_bytes()).chain_update(claim.as_byte_slice()).finalize();
    Some((TransactionOutpoint::new(Hash64::from_bytes(id.into()), 0), amount))
}

impl MarketBurn {
    pub fn remainder_output(&self) -> Option<(TransactionOutpoint, u64)> {
        remainder(b"MISAKA/MOE3/expiry-remainder/v2", self.outpoint, self.claim, self.input_sompi, self.burned_sompi)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ServiceDebit {
    pub reference: Moe2AwardReference,
    pub outpoint: TransactionOutpoint,
    pub source_daa: u64,
    pub input_sompi: u64,
    pub service_sompi: u64,
}

impl ServiceDebit {
    pub(crate) fn from_award(claim: Hash64, receipt: &AwardReceipt, funding: &IssuedFunding) -> Result<Self, &'static str> {
        let (close, slot) = funding.expiry_close_slot.ok_or("legacy source has no service debit authority")?;
        if funding.output_value < receipt.coinbase { return Err("service source below award amount"); }
        let service_sompi = receipt.panel.checked_add(if receipt.bft_paid { receipt.bft } else { 0 })
            .ok_or("MOE3 service total overflow")?;
        receipt.check_issued_legs(receipt.coinbase, service_sompi, receipt.bft_paid)?;
        let reference = Moe2AwardReference { claim, close, slot, attempt: funding.attempt, reservation: receipt.reservation };
        Ok(Self { reference, outpoint: funding.outpoint, input_sompi: funding.output_value, source_daa: funding.source_daa, service_sompi })
    }

    /// New minimal contracts keep nominal allocation in AwardReceipt and
    /// authenticate the actual issued amount and payer reimbursement separately.
    pub(crate) fn from_native_award(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        claim:Hash64,receipt:&AwardReceipt,funding:&IssuedFunding)->Result<Self,&'static str>{
        let Some(bound)=super::minimal_review::checked(route,claim,receipt)? else{
            return Self::from_award(claim,receipt,funding)
        };
        let (close,slot)=funding.expiry_close_slot.ok_or("minimal reward lacks versioned source debit authority")?;
        if funding.output_value<bound.quote.issued_sompi{return Err("source below actual minimal issuance")}
        let service_sompi=bound.quote.reimbursement_sompi.checked_add(if receipt.bft_paid{receipt.bft}else{0})
            .ok_or("minimal service sum overflows")?;
        receipt.check_issued_legs(bound.quote.issued_sompi, service_sompi, receipt.bft_paid)?;
        let reference=Moe2AwardReference{claim,close,slot,attempt:funding.attempt,reservation:receipt.reservation};
        Ok(Self{reference,outpoint:funding.outpoint,input_sompi:funding.output_value,source_daa:funding.source_daa,service_sompi})
    }

    pub fn market_input(&self) -> Option<(TransactionOutpoint, u64)> {
        if self.service_sompi == 0 { return Some((self.outpoint, self.input_sompi)); }
        remainder(b"MISAKA/MOE3/service-remainder/v2", self.outpoint, self.reference.claim, self.input_sompi, self.service_sompi)
    }
}

/// Cash converted into the native reserve by one authenticated market fill.
#[derive(Clone, Copy, Debug)]
pub struct ReserveDebit {
    pub reference: Moe2AwardReference,
    pub source_daa: u64,
    pub outpoint: TransactionOutpoint,
    pub input_sompi: u64,
    pub reserve_sompi: u64,
}

impl ReserveDebit {
    pub(crate) fn from_award(service: ServiceDebit, receipt: &AwardReceipt) -> Result<Self, &'static str> {
        if receipt.gross_atoms == 0 || receipt.market_terminal.is_none() {
            return Err("reserve debit without a completed purchase");
        }
        let (outpoint, input_sompi) = service.market_input().ok_or("missing market funding")?;
        let reserve_sompi = receipt.purchase.checked_add(receipt.lp_cash).ok_or("market purchase overflow")?;
        if reserve_sompi == 0 || reserve_sompi > input_sompi { return Err("invalid market purchase amount"); }
        Ok(Self { reference: service.reference, source_daa: service.source_daa, outpoint, input_sompi, reserve_sompi })
    }

    pub fn remainder_output(&self) -> Option<(TransactionOutpoint, u64)> {
        remainder(b"MISAKA/MOE3/reserve-remainder/v2", self.outpoint, self.reference.claim, self.input_sompi, self.reserve_sompi)
    }
}

impl PalwChainStateV2 {
    /// A funded v2 marker is authority for this exact immediate award only.
    /// A deferred award has an independent maturity gate even after expiry.
    fn check_immediate_owners(
        &self, claim: Hash64, receipt: &AwardReceipt, funding: &IssuedFunding,
    ) -> Result<(), &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing MOE3 immediate ledger")?;
        if funding.expiry_close_slot.is_none()
            || route.aux.contains_key(&(TABLE, row(b'L', claim.as_byte_slice())))
            || route.aux.contains_key(&(TABLE, index(BURN, claim)))
            || winner_permit::permit(route, receipt.reservation)?.map(|v| v.0) != Some(claim)
            || !self.confirmation_owners_match(claim, receipt, funding).map_err(|_| "invalid MOE3 consumption owners")?
        {
            return Err("MOE3 immediate debit conflicts with selected custody or consumption");
        }
        Ok(())
    }

    /// The pending row starts at inclusion, even when the quote opens later.
    /// A subsequent pricing attempt must use a strictly newer eligible DAA.
    /// Never infer an exact inclusion clock from a pruned header.
    pub(super) fn check_pending_clock(
        &self, claim: Hash64, receipt: &AwardReceipt, funding: &IssuedFunding, included: Option<u64>,
    ) -> Result<PendingMarket, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing MOE3 retry state")?;
        let (last, pending): (u64, PendingMarket) = route.aux_row(TABLE, &index(PENDING, claim))
            .ok_or("missing MOE3 pending price clock")?;
        let tip = self.last_point().ok_or("missing MOE3 retry point")?;
        if pending.claim != claim || receipt.market_terminal.is_some()
            || !matches!(route.aux.get(&(TABLE, deadline_key(receipt.deadline, claim))), Some(value) if value.is_empty())
            || last < funding.source_daa || last > receipt.deadline || last > tip.daa_score
            || included.is_some_and(|first| last < first || (last > first && last < pending.offer.valid_from))
            || (tip.block == receipt.block && last != tip.daa_score)
        {
            return Err("MOE3 retry clock differs from the signed award window");
        }
        Ok(pending)
    }

    pub fn moe3_due_reserve_debits(&self) -> Result<Vec<ReserveDebit>, &'static str> {
        let mut debits = Vec::new();
        let Some(route) = &self.kernel_route else { return Ok(debits) };
        for key in [AWARD_RESERVE, RETRY_RESERVE] {
            let Some(raw) = route.aux.get(&(TABLE, key.to_vec())) else { continue };
            let claim = borsh::from_slice(raw).map_err(|_| "invalid MOE3 reserve owner")?;
            let receipt = self.moe3_award_receipt(claim).ok_or("missing market receipt")?;
            let funding = self.moe3_issued_funding(claim).ok_or("missing market funding")?;
            if receipt.market_terminal != self.last_point().map(|p| p.block)
                || (key == AWARD_RESERVE) != (receipt.market_terminal == Some(receipt.block)) {
                return Err("reserve debit does not belong to selected market fill");
            }
            self.check_immediate_owners(claim, &receipt, &funding)?;
            receipt.check_market_terminal_daa(self.last_point().ok_or("missing MOE3 fill clock")?.daa_score)?;
            debits.push(ReserveDebit::from_award(ServiceDebit::from_native_award(route,claim, &receipt, &funding)?, &receipt)?);
        }
        Ok(debits)
    }

    pub fn moe3_due_service_debit(&self) -> Result<Option<ServiceDebit>, &'static str> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, SERVICE.to_vec())) else { return Ok(None) };
        let claim = borsh::from_slice(raw).map_err(|_| "invalid MOE3 service debit owner")?;
        let receipt = self.moe3_award_receipt(claim).ok_or("missing MOE3 service award")?;
        let funding = self.moe3_issued_funding(claim).ok_or("missing MOE3 service funding")?;
        self.check_immediate_owners(claim, &receipt, &funding)?;
        if self.last_point().is_none_or(|p| p.block != receipt.block || !(funding.source_daa..=receipt.deadline).contains(&p.daa_score)) {
            return Err("service debit does not belong to selected award");
        }
        let debit = ServiceDebit::from_native_award(route,claim, &receipt, &funding)?;
        if debit.service_sompi == 0 { return Err("empty MOE3 service debit"); }
        Ok(Some(debit))
    }

    pub fn moe3_market_burn(&self, claim: Hash64) -> Option<(Hash64, MarketBurn)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &index(BURN, claim))
    }

    pub fn moe3_total_market_burn(&self) -> Result<u128, PalwStateV2Error> {
        self.position_value(TOTAL)
    }

    /// Both the UTXO transition and the award journal select from the same parent before any current-block action.
    pub fn moe3_due_market_burn(&self, daa: u64) -> Result<Option<MarketBurn>, &'static str> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(((_, k), value)) = route.aux.range((TABLE, DEADLINE.to_vec())..)
            .next().filter(|((table, k), _)| *table == TABLE && k.starts_with(DEADLINE)) else { return Ok(None) };
        let suffix = &k[DEADLINE.len()..];
        if suffix.len() != 72 || !value.is_empty() { return Err("invalid MOE3 expiry index"); }
        let deadline = u64::from_be_bytes(suffix[..8].try_into().expect("checked expiry key"));
        if daa <= deadline { return Ok(None); }
        let claim = Hash64::from_bytes(suffix[8..].try_into().expect("checked expiry claim"));
        let (last, pending): (u64, PendingMarket) = route.aux_row(TABLE, &index(PENDING, claim)).ok_or("missing MOE3 expiry reservation")?;
        let receipt = self.moe3_award_receipt(claim).ok_or("missing MOE3 expiry award")?;
        let funding = self.moe3_issued_funding(claim).ok_or("missing MOE3 issued funding")?;
        self.check_immediate_owners(claim, &receipt, &funding)?;
        if pending.claim != claim || receipt.deadline != deadline || last < funding.source_daa || last > deadline
            || self.last_point().is_none_or(|p| last > p.daa_score) {
            return Err("MOE3 expiry ownership mismatch");
        }
        pending.checked_source(&receipt)?;
        let burned_sompi = receipt.purchase.checked_add(receipt.lp_cash).ok_or("MOE3 expiry overflow")?;
        if burned_sompi == 0 || burned_sompi > funding.output_value { return Err("invalid MOE3 burn amount"); }
        let debit = ServiceDebit::from_native_award(route,claim, &receipt, &funding)?;
        let (outpoint, input_sompi) = debit.market_input().ok_or("no MOE3 market remainder")?;
        if burned_sompi > input_sompi { return Err("MOE3 burn exceeds market remainder"); }
        Ok(Some(MarketBurn { claim, deadline, source_daa: funding.source_daa, burned_sompi, outpoint, input_sompi,
            reference: debit.reference }))
    }
}

pub(super) fn enqueue(builder: &mut TransitionBuilder<'_>, pending: &PendingMarket, daa: u64) -> Result<(), PalwStateV2Error> {
    builder.write_kernel_row_encoded_v1(TABLE, &index(PENDING, pending.claim), Some(&(daa, pending)))?;
    builder.write_kernel_row_encoded_v1(TABLE, &deadline_key(pending.offer.deadline, pending.claim), Some(&()))
}

fn close(builder: &mut TransitionBuilder<'_>, claim: Hash64, deadline: u64) -> Result<(), PalwStateV2Error> {
    builder.write_kernel_row(TABLE, index(PENDING, claim), None)?;
    builder.write_kernel_row(TABLE, deadline_key(deadline, claim), None)
}

pub(in crate::palw_state_v2) fn advance(builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2,
    point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    for key in [AWARD_RESERVE, RETRY_RESERVE] {
        if parent.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, key.to_vec()))) {
            builder.write_kernel_row(TABLE, key.to_vec(), None)?;
        }
    }
    if parent.moe3_due_service_debit().map_err(bad)?.is_some() {
        builder.write_kernel_row(TABLE, SERVICE.to_vec(), None)?;
        service_replay::check_parent_debit(parent, &builder.entries)?;
    }
    if let Some(effect) = parent.moe3_due_market_burn(point.daa_score).map_err(bad)? {
        let mut receipt = builder.state.moe3_award_receipt(effect.claim).ok_or(bad("missing terminal MOE3 award"))?;
        receipt.market_terminal = Some(point.block);
        receipt.unallocated_cash = effect.burned_sompi;
        receipt.check_conservation().map_err(bad)?;
        let total = builder.state.moe3_total_market_burn()?.checked_add(u128::from(effect.burned_sompi))
            .ok_or(bad("MOE3 cumulative burn overflow"))?;
        builder.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&total))?;
        builder.write_kernel_row_encoded_v1(TABLE, &index(BURN, effect.claim), Some(&(point.block, effect)))?;
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', effect.claim.as_byte_slice()), Some(&receipt))?;
        close(builder, effect.claim, effect.deadline)?;
    }
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    let cursor = route.aux.get(&(TABLE, CURSOR.to_vec())).map(|b| borsh::from_slice::<Hash64>(b)).transpose()
        .map_err(|_| bad("invalid MOE3 market retry cursor"))?;
    let within = |((t, k), _): &(&(u8, Vec<u8>), &Vec<u8>)| *t == TABLE && k.starts_with(PENDING);
    let first = || route.aux.range((TABLE, PENDING.to_vec())..).next().filter(within);
    let next = cursor.and_then(|c| route.aux.range((Excluded((TABLE, index(PENDING, c))), Unbounded)).next().filter(within)).or_else(first);
    let Some(((_, key), raw)) = next else {
        if cursor.is_some() { builder.write_kernel_row(TABLE, CURSOR.to_vec(), None)?; }
        return Ok(());
    };
    let (last_attempt, pending): (u64, PendingMarket) = borsh::from_slice(raw).map_err(|_| bad("corrupt MOE3 retry order"))?;
    let claim = pending.claim;
    if *key != index(PENDING, claim) { return Err(bad("invalid MOE3 retry owner")); }
    let mut receipt = builder.state.moe3_award_receipt(claim).ok_or(bad("missing MOE3 retry receipt"))?;
    let funding = parent.moe3_issued_funding(claim).ok_or(bad("missing MOE3 retry funding"))?;
    parent.check_immediate_owners(claim, &receipt, &funding).map_err(bad)?;
    if last_attempt > receipt.deadline || last_attempt < funding.source_daa
        || parent.last_point().is_none_or(|p| last_attempt > p.daa_score)
        || !matches!(route.aux.get(&(TABLE, deadline_key(receipt.deadline, claim))), Some(value) if value.is_empty())
    {
        return Err(bad("invalid MOE3 retry clock or expiry index"));
    }
    let book = pending.checked_source(&receipt).map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&claim))?;
    if point.daa_score <= last_attempt || !(pending.offer.valid_from..=receipt.deadline).contains(&point.daa_score)
        || !builder.state.market_retry_authorized(claim, &receipt, point.daa_score, builder.extras.current_protocol_cut)?
        || !builder.state.qf1_award_court_ready(claim, point.daa_score) {
        return Ok(());
    }
    let live = builder.state.read_moe3_market(receipt.model)?.ok_or(bad("missing MOE3 retry market"))?;
    let reservation = book.get(receipt.source).ok_or(bad("missing retry allocation"))?;
    if let Some(quote) = market_quote(reservation, &pending.offer, &pending.anchor, &live, true)? {
        install_market(builder, claim, point.block, &mut receipt, quote)?;
        receipt.check_conservation().map_err(bad)?;
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&receipt))?;
        builder.write_kernel_row_encoded_v1(TABLE, RETRY_RESERVE, Some(&claim))?;
        close(builder, claim, receipt.deadline)?;
    } else {
        builder.write_kernel_row_encoded_v1(TABLE, &index(PENDING, claim), Some(&(point.daa_score, &pending)))?;
    }
    Ok(())
}
