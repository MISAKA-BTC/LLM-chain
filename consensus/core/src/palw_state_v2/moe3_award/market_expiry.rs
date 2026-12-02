//! Prospective source contract. Only the unused purchase and LP cash can be retired.
use super::*;
use crate::tx::TransactionOutpoint;
use std::ops::Bound::{Excluded, Unbounded};

pub(crate) const PENDING: &[u8] = b"MOE3/v2/pending/";
pub(crate) const DEADLINE: &[u8] = b"MOE3/v2/deadline/";
pub(crate) const CURSOR: &[u8] = b"MOE3/v2/retry-cursor";
pub(crate) const BURN: &[u8] = b"MOE3/v2/burn/";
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

impl MarketBurn {
    pub fn remainder_output(&self) -> Option<(TransactionOutpoint, u64)> {
        use sha3::{Digest, Sha3_512};
        let remainder = self.input_sompi.checked_sub(self.burned_sompi)?;
        if remainder == 0 { return None; }
        let id = Sha3_512::new().chain_update(b"MISAKA/MOE3/expiry-remainder/v2")
            .chain_update(self.outpoint.transaction_id.as_byte_slice())
            .chain_update(self.outpoint.index.to_be_bytes()).chain_update(self.claim.as_byte_slice()).finalize();
        Some((TransactionOutpoint::new(Hash64::from_bytes(id.into()), 0), remainder))
    }
}

impl PalwChainStateV2 {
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
        let (_, pending): (u64, PendingMarket) = route.aux_row(TABLE, &index(PENDING, claim)).ok_or("missing MOE3 expiry reservation")?;
        let receipt = self.moe3_award_receipt(claim).ok_or("missing MOE3 expiry award")?;
        let funding = self.moe3_issued_funding(claim).ok_or("missing MOE3 issued funding")?;
        if pending.claim != claim || receipt.deadline != deadline || route.aux.contains_key(&(TABLE, index(BURN, claim)))
            || route.aux_row::<Hash64>(TABLE, &funding_owner_key(funding.outpoint)) != Some(claim) {
            return Err("MOE3 expiry ownership mismatch");
        }
        pending.checked_source(&receipt)?;
        let burned_sompi = receipt.purchase.checked_add(receipt.lp_cash).ok_or("MOE3 expiry overflow")?;
        if burned_sompi == 0 || burned_sompi > funding.output_value { return Err("invalid MOE3 burn amount"); }
        let (close, slot) = funding.expiry_close_slot.ok_or("legacy MOE3 source lacks burn authority")?;
        let reference = Moe2AwardReference { claim, close, slot, attempt: funding.attempt, reservation: receipt.reservation };
        Ok(Some(MarketBurn { claim, deadline, source_daa: funding.source_daa, burned_sompi, outpoint: funding.outpoint, input_sompi: funding.output_value,
            reference }))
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
    let book = pending.checked_source(&receipt).map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&claim))?;
    if point.daa_score <= last_attempt || !(pending.offer.valid_from..=receipt.deadline).contains(&point.daa_score)
        || !builder.state.model_mining_authorized_at_cut(receipt.model, point.daa_score, builder.extras.current_protocol_cut)
        || builder.state.qf1_terminal_blocks_award(claim)
        || builder.state.qf1_court_outcome_at(claim, point.daa_score) != Some(Qf1CourtOutcome::ReplayVerified) {
        return Ok(());
    }
    let live = builder.state.read_moe3_market(receipt.model)?.ok_or(bad("missing MOE3 retry market"))?;
    let reservation = book.get(receipt.source).ok_or(bad("missing retry allocation"))?;
    if let Some(quote) = market_quote(reservation, &pending.offer, &pending.anchor, &live, true)? {
        install_market(builder, point.block, &mut receipt, quote)?;
        receipt.check_conservation().map_err(bad)?;
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&receipt))?;
        close(builder, claim, receipt.deadline)?;
    } else {
        builder.write_kernel_row_encoded_v1(TABLE, &index(PENDING, claim), Some(&(point.daa_score, &pending)))?;
    }
    Ok(())
}
