//! Exact CCU reward disposition after native dual review and public completion.
//! A quote is sealed by selected native readers. It grants no UTXO, credit or
//! maturity by itself. The zero disposition consumes the same once-only right
//! without inventing a positive award or a currency source.
use super::*;
use crate::palw_minimal_economics_v1::{FrozenJobEconomicsV1, JobRewardUseV1};
use crate::palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot};
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;
const TABLE: u8 = super::qf1_terminal_court::TABLE;
pub const PREFIX: &[u8] = b"MinimalReward/v1/";
const RECEIPT: &[u8] = b"MinimalReward/v1/receipt/";
const SLOT: &[u8] = b"MinimalReward/v1/slot/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("minimal CCU settlement differs from native work or exact budget");
fn invalid(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn key(p: &[u8], id: Hash64) -> Vec<u8> { [p, id.as_byte_slice()].concat() }

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalRewardQuoteV1 {
    pub claim: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub profile: Hash64,
    pub reference: Moe2AwardReference,
    pub work: Hash64,
    pub approval: Hash64,
    pub final_subject: Hash64,
    pub economics: FrozenJobEconomicsV1,
    pub actual_ccu: u128,
    pub reward: JobRewardUseV1,
}
#[derive(Clone)]
pub struct VerifiedMinimalRewardV1 {
    quote: MinimalRewardQuoteV1,
    completion: super::minimal_review::VerifiedMinimalPublicCompletionV1,
}
impl VerifiedMinimalRewardV1 {
    pub fn quote(&self) -> &MinimalRewardQuoteV1 { &self.quote }
    pub fn completion(&self) -> &super::minimal_review::VerifiedMinimalPublicCompletionV1 { &self.completion }
    pub fn check_slot(&self, slot: &Moe2ExecSlot) -> Result<(), &'static str> {
        self.quote.reference.check_execution_slot(self.quote.claim, self.quote.reference.attempt, slot)?;
        if self.quote.economics.model != slot.quote.model
            || self.quote.reward.reserved != slot.quote.limits.max_reward
            || self.quote.economics.descriptor == Hash64::default()
        { return Err("minimal reward changes its frozen model, slot or maximum"); }
        Ok(())
    }
}

/// A compact accounting receipt. None is a real zero disposition; it neither
/// names a fake outpoint nor creates an AwardReceipt with a made-up one sompi.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalRewardReceiptV1 {
    pub version: u16,
    pub quote: MinimalRewardQuoteV1,
    pub accepted: PalwBlockContextV2,
    pub funding_source: Option<Hash64>,
}
impl MinimalRewardReceiptV1 {
    fn validate(&self) -> io::Result<()> {
        self.quote.economics.validate().map_err(invalid)?;
        if self.version != 1 || self.accepted.block == Hash64::default()
            || self.quote.claim != self.quote.reference.claim
            || [self.quote.claim, self.quote.offer, self.quote.lease, self.quote.work,
                self.quote.approval, self.quote.final_subject, self.quote.profile].contains(&Hash64::default())
            || self.quote.profile != self.quote.economics.profile
            || self.quote.reward != self.quote.economics.actual_reward(self.quote.actual_ccu).map_err(invalid)?
            || self.quote.reward.reserved == 0
            || (self.quote.reward.reward == 0) != self.funding_source.is_none()
            || self.funding_source == Some(Hash64::default())
        { return Err(invalid("invalid zero/positive minimal reward disposition")); }
        Ok(())
    }
}
fn raw_receipt(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<MinimalRewardReceiptV1>> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(RECEIPT, claim))))
        .map(|raw| borsh::from_slice(raw).map_err(Into::into)).transpose()
}
impl PalwChainStateV2 {
    /// The same sealed approval/CCU and original economic snapshot are used by
    /// validation and the normal resident worker. Public completion is required.
    pub fn verified_minimal_reward(&self, claim: Hash64) -> io::Result<Option<VerifiedMinimalRewardV1>> {
        let Some((terms, registration)) = self.fast_final_cycle_terms(claim)? else { return Ok(None) };
        let offer = self.fast_cycle_offer_for_terms(&terms)?.ok_or_else(|| invalid("missing original native job offer"))?;
        let Some(economics) = offer.offer.job.economics else { return Ok(None) };
        let Some(completion) = self.verified_minimal_public_completion(claim)? else { return Ok(None) };
        let approval = completion.approval().receipt();
        let final_receipt = completion.final_receipt();
        let subject = final_receipt.subject();
        let reference = subject.source;
        let lease = self.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("missing original funded cycle"))?;
        let policy = lease.profile.economics.ok_or_else(|| invalid("missing accepted economic policy"))?;
        economics.check_policy(&policy).map_err(invalid)?;
        if self.last_point() != Some(completion.checked_at())
            || approval.claim != claim || approval.registration_id != registration
            || approval.work_key != subject.work || approval.model != economics.model
            || approval.profile != economics.profile || approval.network != economics.network
            || approval.work.work_profile != economics.model_work_profile || approval.work.meter != economics.meter
            || approval.work.job_max != economics.w_job_max
            || reference.claim != claim || completion.source().execution_contract != approval.execution_contract
            || completion.accounting() != approval.work
            || !matches!(offer.phase, super::fast_jobs::JobPhaseV1::ExecBound { close, slot, reservation }
                if close == reference.close && slot == reference.slot && reservation == reference.reservation)
        { return Err(invalid("native review/Final/CCU differs from original economic snapshot")); }
        let reward = economics.actual_reward(approval.work.ccu).map_err(invalid)?;
        let quote = MinimalRewardQuoteV1 { claim, offer: offer.id(), lease: offer.offer.lease,
            profile: approval.profile, reference, work: approval.work_key, approval: approval.id(),
            final_subject: Hash64::from_bytes(*subject.id()), economics, actual_ccu: approval.work.ccu, reward };
        Ok(Some(VerifiedMinimalRewardV1 { quote, completion }))
    }

    pub fn minimal_reward_receipt(&self, claim: Hash64) -> io::Result<Option<MinimalRewardReceiptV1>> {
        let Some(receipt) = raw_receipt(self, claim)? else { return Ok(None) };
        check_receipt(self, &receipt)?;
        Ok(Some(receipt))
    }
    pub fn minimal_reward_consumed_slot(&self, reservation: Hash64) -> io::Result<Option<Hash64>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(SLOT, reservation)))) else { return Ok(None) };
        let claim: Hash64 = borsh::from_slice(raw)?;
        let receipt = raw_receipt(self, claim)?.ok_or_else(|| invalid("minimal slot has no disposition"))?;
        if receipt.quote.reference.reservation != reservation || receipt.quote.claim != claim {
            return Err(invalid("minimal slot ownership differs from disposition"));
        }
        receipt.validate()?;
        Ok(Some(claim))
    }
}

/// Static issued-history verification deliberately does not run today's model
/// admission or today's spending gate: later stops cannot erase issued rights.
fn check_receipt(state: &PalwChainStateV2, receipt: &MinimalRewardReceiptV1) -> io::Result<()> {
    receipt.validate()?;
    let q = &receipt.quote;
    let offer = state.fast_cycle_offer(q.offer)?.ok_or_else(|| invalid("minimal settlement lost original offer"))?;
    if offer.offer.lease != q.lease || offer.offer.profile != q.profile || offer.offer.job.economics != Some(q.economics)
        || state.minimal_reward_consumed_slot(q.reference.reservation)? != Some(q.claim)
        || !matches!(offer.phase, super::fast_jobs::JobPhaseV1::ExecBound { close, slot, reservation }
            if (close,slot,reservation) == (q.reference.close,q.reference.slot,q.reference.reservation))
    { return Err(invalid("settlement no longer opens its original offer and single slot")); }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("settlement missing native ledger"))?;
    let source = super::gc2_original_receipt::read_source(route, q.claim)?.ok_or_else(|| invalid("settlement missing canonical Original"))?;
    let approved = state.verified_minimal_approval(q.claim)?.ok_or_else(|| invalid("settlement lost native dual approval"))?;
    let approved = approved.receipt();
    if approved.id() != q.approval || approved.work_key != q.work || approved.work.ccu != q.actual_ccu
        || approved.work.job_max != q.economics.w_job_max || approved.work.meter != q.economics.meter
        || approved.work.work_profile != q.economics.model_work_profile
        || approved.model != q.economics.model || approved.profile != q.profile
        || approved.accepted.blue_score > receipt.accepted.blue_score
        || approved.accepted.daa_score > receipt.accepted.daa_score
    { return Err(invalid("settlement CCU differs from immutable native dual approval")); }
    if source.subject.work_key != q.work
        || state.gc2_consumed_attempt_work(source.subject.attempt)? != Some(q.work)
        || state.qf1_final_work_owner(q.work) != Some(q.final_subject)
        || state.qf1_final_attempt_owner_for(q.reference)? != Some(q.final_subject)
    { return Err(invalid("settlement lost original Final or once-only work ownership")); }
    match receipt.funding_source {
        Some(source) => {
            let award = state.moe3_award_receipt(q.claim).ok_or_else(|| invalid("positive settlement lost native award"))?;
            if award.source != source || award.block != receipt.accepted.block || award.work != q.work
                || award.reservation != q.reference.reservation || award.coinbase != q.reward.reward
            { return Err(invalid("CCU disposition differs from actual native award")); }
            award.check_conservation().map_err(invalid)?;
        }
        None => {
            if state.moe3_award_receipt(q.claim).is_some() || state.moe3_issued_funding(q.claim).is_some() {
                return Err(invalid("zero disposition cannot issue a currency source"));
            }
        }
    }
    Ok(())
}

fn write_receipt(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2,
    verified: &VerifiedMinimalRewardV1, funding_source: Option<Hash64>,
) -> Result<(), PalwStateV2Error> {
    let q = verified.quote;
    if raw_receipt(&builder.state, q.claim).map_err(|_| INVALID)?.is_some()
        || builder.state.minimal_reward_consumed_slot(q.reference.reservation).map_err(|_| INVALID)?.is_some()
    { return Err(INVALID); }
    let receipt = MinimalRewardReceiptV1 { version: 1, quote: q, accepted: *point, funding_source };
    receipt.validate().map_err(|_| INVALID)?;
    let rows = [
        (key(RECEIPT, q.claim), borsh::to_vec(&receipt).map_err(|_| INVALID)?),
        (key(SLOT, q.reference.reservation), borsh::to_vec(&q.claim).map_err(|_| INVALID)?),
    ];
    // A signed lease funds both the new receipt and its durable once index.
    let bytes = rows.iter().try_fold(0u64, |n,(k,v)| n.checked_add(9 + k.len() as u64 + v.len() as u64)).ok_or(INVALID)?;
    super::fast_cycle::charge_retained_stock(builder, q.lease, i64::try_from(bytes).map_err(|_| INVALID)?)?;
    for (k, bytes) in rows { builder.write_kernel_row(TABLE, k, Some(bytes))?; }
    Ok(())
}

pub(super) fn record_positive(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2,
    verified: &VerifiedMinimalRewardV1, source: Hash64,
) -> Result<(), PalwStateV2Error> {
    if verified.quote.reward.reward == 0 { return Err(INVALID); }
    write_receipt(builder, point, verified, Some(source))
}

pub(super) fn apply_zero(
    builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, point: &PalwBlockContextV2,
    verified: VerifiedMinimalRewardV1, slot: Moe2ExecSlot,
) -> Result<(), PalwStateV2Error> {
    use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
    let q = verified.quote;
    verified.check_slot(&slot).map_err(|_| INVALID)?;
    let current = builder.state.verified_minimal_reward(q.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if q != current.quote || q.reward.reward != 0 || verified.completion.checked_at() != parent.last_point().ok_or(INVALID)?
        || !builder.extras.private_common_admission
    { return Err(INVALID); }
    q.reference.check_parent_unspent(parent).map_err(|_| INVALID)?;
    q.reference.check_parent_unspent(&builder.state).map_err(|_| INVALID)?;
    let before = q.reference.parent_reservation(parent, point.daa_score).map_err(|_| INVALID)?;
    let live = q.reference.parent_reservation(&builder.state, point.daa_score).map_err(|_| INVALID)?;
    if !super::private_moe2_settlement::same_exec_reservation(before, live) { return Err(INVALID); }
    let subject = current.completion.final_receipt().subject();
    let payment = subject.certified_payment(parent, builder.params, point.daa_score).ok_or(INVALID)?;
    if subject.certified_payment(&builder.state, builder.params, point.daa_score) != Some(payment)
        || !builder.state.paid_work_authorized(subject, point.daa_score, builder.extras.current_protocol_cut)
        || !builder.state.qf1_award_court_ready(q.claim, point.daa_score)
    { return Err(INVALID); }
    for state in [parent, &builder.state] {
        payment.check_anchor_maturity(state, point.daa_score, builder.params.window_court(),
            super::palw_settled_anchor_depth_v1(builder.extras)).map_err(|_| INVALID)?;
    }
    let released = builder.bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal|
        budget.settle_minimal_exec_reward_v1(&slot, q.reward.reserved, 0, journal))?
        .ok_or(INVALID)?.map_err(|_| INVALID)?;
    if released != q.reward.unconsumed { return Err(INVALID); }
    if !super::gc2_original_receipt::retain_attempt_consumption(builder, q.reference, q.work)? { return Err(INVALID); }
    if parent.qf1_has_deferred_award(q.claim) {
        super::qf1_terminal_court::consume_deferred_award_window(builder, q.claim, q.reference.reservation, point.daa_score)?;
    }
    write_receipt(builder, point, &current, None)
}

pub(super) fn retained_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut total = 0u64;
    for ((_, k), raw) in route.aux.range((TABLE, RECEIPT.to_vec())..)
        .take_while(|((t,k),_)| *t == TABLE && k.starts_with(RECEIPT))
    {
        let r: MinimalRewardReceiptV1 = borsh::from_slice(raw)?;
        if r.quote.lease == lease {
            let slot_key = key(SLOT, r.quote.reference.reservation);
            let slot = route.aux.get(&(TABLE, slot_key.clone())).ok_or_else(|| invalid("missing minimal retained slot"))?;
            total = total.checked_add(18 + k.len() as u64 + raw.len() as u64 + slot_key.len() as u64 + slot.len() as u64)
                .ok_or_else(|| invalid("minimal retained stock overflow"))?;
        }
    }
    Ok(total)
}
pub(super) fn scan<R: io::Read>(key: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if !key.starts_with(PREFIX) { return None; }
    Some(if key.strip_prefix(RECEIPT).is_some_and(|id| id.len() == 64) {
        MinimalRewardReceiptV1::scan_native_wire_v1(r)
    } else if key.strip_prefix(SLOT).is_some_and(|id| id.len() == 64) {
        Hash64::scan_native_wire_v1(r)
    } else { Err(invalid("unknown minimal settlement key")) })
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    use crate::palw_bond_budget_v1::{PalwBudgetClaimRowV1, PALW_BUDGET_TABLE_CLAIMS_V1};
    for (position, entry) in delta.entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = entry else { continue };
        if !k.starts_with(PREFIX) { continue; }
        if *table != TABLE || old.is_some() || new.is_none() { return Err(INVALID); }
        if let Some(id) = k.strip_prefix(RECEIPT) {
            let r: MinimalRewardReceiptV1 = borsh::from_slice(new.as_ref().unwrap()).map_err(|_| INVALID)?;
            r.validate().map_err(|_| INVALID)?;
            if r.accepted != delta.point || id != r.quote.claim.as_byte_slice() { return Err(INVALID); }
            let (debit_position, before, after) = delta.entries[..position].iter().enumerate().rev().find_map(|(i,e)| match e {
                PalwDeltaEntryV2::BondBudgetRow { table, key, old: Some(before), new: Some(after) }
                    if *table == PALW_BUDGET_TABLE_CLAIMS_V1 && key.as_slice() == r.quote.reference.reservation.as_byte_slice() => Some((i,before,after)),
                _ => None,
            }).ok_or(INVALID)?;
            let before: PalwBudgetClaimRowV1 = borsh::from_slice(before).map_err(|_| INVALID)?;
            let after: PalwBudgetClaimRowV1 = borsh::from_slice(after).map_err(|_| INVALID)?;
            let mut expected = before.after_exec_slot_reward(r.quote.reward.reward).map_err(|_| INVALID)?;
            expected.reserved.reward_sompi = r.quote.reward.reward;
            if before.reserved.reward_sompi != r.quote.reward.reserved || after != expected
                || !matches!(before.origin, crate::palw_bond_budget_v1::PalwBudgetOriginV1::Moe2ExecBound { expires_at,close,slot }
                    if close == r.quote.reference.close && slot == r.quote.reference.slot && expires_at > delta.point.daa_score)
                || !super::private_moe2_settlement::exec_reservation_from_parent(&delta.entries[..debit_position],
                    r.quote.reference.reservation, &before)
                || delta.entries[position+1..].iter().any(|e| matches!(e,
                    PalwDeltaEntryV2::BondBudgetRow {table,key,..}
                    if *table == PALW_BUDGET_TABLE_CLAIMS_V1 && key.as_slice() == r.quote.reference.reservation.as_byte_slice()))
            { return Err(INVALID); }
        } else if let Some(id) = k.strip_prefix(SLOT) {
            let claim: Hash64 = borsh::from_slice(new.as_ref().unwrap()).map_err(|_| INVALID)?;
            if !delta.entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::KernelRouteRow { table, key: k, old: None, new: Some(raw) }
                if *table == TABLE && *k == key(RECEIPT, claim)
                    && borsh::from_slice::<MinimalRewardReceiptV1>(raw).is_ok_and(|r| r.quote.reference.reservation.as_byte_slice() == id)))
            { return Err(INVALID); }
        } else { return Err(INVALID); }
    }
    Ok(())
}
pub(super) fn validate_restored_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in route.aux.iter().filter(|((_,k),_)| k.starts_with(PREFIX)) {
        if *table != TABLE { return Err(INVALID); }
        if let Some(id) = k.strip_prefix(RECEIPT) {
            let r: MinimalRewardReceiptV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if r.quote.claim.as_byte_slice() != id { return Err(INVALID); }
            check_receipt(state, &r).map_err(|_| INVALID)?;
        } else if let Some(id) = k.strip_prefix(SLOT) {
            let reservation = Hash64::from_bytes(id.try_into().map_err(|_| INVALID)?);
            if state.minimal_reward_consumed_slot(reservation).map_err(|_| INVALID)?.is_none() { return Err(INVALID); }
        } else { return Err(INVALID); }
    }
    Ok(())
}
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if delta.entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::KernelRouteRow {key,..} if key.starts_with(PREFIX))) {
        validate_restored_state(state)?;
    }
    Ok(())
}

crate::palw_native_resource_v1::native_struct!(MinimalRewardQuoteV1;claim,offer,lease,profile,reference,work,approval,final_subject,economics,actual_ccu,reward);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalRewardQuoteV1;Hash64,Hash64,Hash64,Hash64,Moe2AwardReference,Hash64,Hash64,Hash64,FrozenJobEconomicsV1,u128,JobRewardUseV1);
crate::palw_native_resource_v1::native_struct!(MinimalRewardReceiptV1;version,quote,accepted,funding_source);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalRewardReceiptV1;u16,MinimalRewardQuoteV1,PalwBlockContextV2,Option<Hash64>);
