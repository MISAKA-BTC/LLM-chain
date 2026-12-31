//! Dedicated ordinary UTXOs for actual earned minimal-review service fees.
//! Offer consent locks money; only ordinary script-validated acceptance debits
//! it. Liability Bonds, Original postage and reward reserves remain separate.
use super::{
    PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error, TransitionBuilder,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    hashing::tx::hash,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_fast_final600::offer::JobOfferV1,
    palw_minimal_review_v1::{
        ReplayVerdictV1, ReviewRoleV1, digest,
        fees::{MinimalReviewFeeInstructionV1, MinimalReviewFeeQuoteV1},
        invalid, verify_approval,
    },
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    tx::{Transaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeMap, io};
mod intake;
pub(super) mod ownership;
mod payment;
mod validation;
pub(super) use intake::{bound_review_claim, check_review_slots};
mod finalization;
mod slots;
pub use finalization::{MinimalReviewFeeFinalizationV1, MinimalReviewRewardQuoteV1};
pub(super) use payment::fold_debit;
pub use payment::{
    MinimalReviewFeeDebitV1, MinimalReviewFeePaymentV1, VerifiedReviewFeeTransferV1, verify_debit, verify_live_payment,
    verify_transfer,
};
use slots::{ClaimSlot, PaidIndex, PaymentSlot, ReleaseSlot, payment_key};
pub use validation::retained_bytes;
pub(crate) use validation::scan_row;
pub(super) use validation::{check_delta, finish_delta, validate_state};

pub const PREFIX: &[u8] = b"MinimalReviewFee/v2/";
const ACCOUNT: &[u8] = b"MinimalReviewFee/v2/account/";
const ACTIVE: &[u8] = b"MinimalReviewFee/v2/active/";
const LOCK: &[u8] = b"MinimalReviewFee/v2/lock/";
const PAID: &[u8] = b"MinimalReviewFee/v2/paid/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid ordinary minimal-review fee accounting");
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
pub(in crate::palw_state_v2) fn frame_bytes<T: BorshSerialize>(key: &[u8], value: &T) -> io::Result<u64> {
    let bytes = borsh::to_vec(value)?;
    u64::try_from(key.len())
        .ok()
        .and_then(|n| n.checked_add(u64::try_from(bytes.len()).ok()?))
        .and_then(|n| n.checked_add(9))
        .ok_or_else(|| invalid("initial fee frame extent overflows"))
}
fn lock_key(input: TransactionOutpoint) -> Vec<u8> {
    [LOCK, &borsh::to_vec(&input).expect("fixed outpoint")].concat()
}
fn read<T: BorshDeserialize>(state: &PalwChainStateV2, k: Vec<u8>) -> io::Result<Option<T>> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|raw| borsh::from_slice(raw)).transpose()
}
fn write<T: BorshSerialize>(
    b: &mut TransitionBuilder<'_>,
    lease: Hash64,
    k: Vec<u8>,
    value: Option<&T>,
) -> Result<(), PalwStateV2Error> {
    let raw = value.map(borsh::to_vec).transpose().map_err(|_| INVALID)?;
    let prior = b.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k.clone()))).map(Vec::len);
    let size = |n: Option<usize>| n.map_or(Ok(0i64), |n| i64::try_from(9 + k.len() + n).map_err(|_| INVALID));
    super::fast_cycle::charge_retained_stock(b, lease, size(raw.as_ref().map(Vec::len))?.checked_sub(size(prior)?).ok_or(INVALID)?)?;
    b.write_kernel_row(TABLE, k, raw)
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct FeeAccount {
    offer: Hash64,
    lease: Hash64,
    accepted: PalwBlockContextV2,
    payer: Hash64,
    original_input: TransactionOutpoint,
    initial_amount: u64,
    head: TransactionOutpoint,
    remaining: u64,
    service_paid: u64,
    transaction_fees: u64,
    sequence: u32,
    claim: ClaimSlot,
    paid: PaidIndex,
    released: ReleaseSlot,
}
#[derive(Clone)]
pub(super) struct VerifiedFeeReserveV1 {
    account: FeeAccount,
    fee_finalization_daa: u64,
}
impl VerifiedFeeReserveV1 {
    /// The exact frames later written by bind_reserve, using the same empty
    /// constructors and the original manifest's explicit confirmation capacity.
    pub(in crate::palw_state_v2) fn initial_retained_bytes(&self, state: &PalwChainStateV2) -> io::Result<u64> {
        let a = &self.account;
        let mut total = 0u64;
        let mut add = |n: u64| -> io::Result<()> {
            total = total.checked_add(n).ok_or_else(|| invalid("initial fee stock overflows"))?;
            Ok(())
        };
        add(frame_bytes(&key(ACCOUNT, a.offer), a)?)?;
        add(frame_bytes(&key(ACTIVE, a.offer), &a.lease)?)?;
        add(frame_bytes(&lock_key(a.head), &a.offer)?)?;
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            add(frame_bytes(&payment_key(a.offer, role), &PaymentSlot::new(a.offer, a.lease, role))?)?;
        }
        add(finalization::initial_retained_bytes(a, self.fee_finalization_daa)?)?;
        add(super::moe3_award::minimal_review::initial_retained_bytes(state, a.offer, a.lease)?)?;
        Ok(total)
    }
}

pub(super) fn prepare_reserve(
    params: &Params,
    state: &PalwChainStateV2,
    offer: &JobOfferV1,
    point: PalwBlockContextV2,
    candidate_spends: impl Fn(&TransactionOutpoint) -> bool,
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    mut locked: impl FnMut(&TransactionOutpoint) -> bool,
) -> io::Result<Option<VerifiedFeeReserveV1>> {
    let Some(terms) = offer.review.as_ref() else { return Ok(None) };
    let input = terms.fee_input;
    let entry = unspent(&input).ok_or_else(|| invalid("review fee source is not actually unspent"))?;
    let payer = kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key);
    if input == offer.original_fee.input
        || input == offer.job.quote.funding_bond.0
        || candidate_spends(&input)
        || locked(&input)
        || state.bond(&PalwBondKeyV2(input)).is_some()
        || read::<Hash64>(state, lock_key(input))?.is_some()
        || entry.amount <= terms.fee_maximum_sompi
        || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(payer)
        || entry.is_coinbase && entry.block_daa_score.checked_add(params.coinbase_spend_maturity()).is_none_or(|m| m > point.daa_score)
    {
        return Err(invalid("review service source reuses locked funds, lacks payer authority or cannot preserve nonzero change"));
    }
    NativeCarriageMassParamsV22::from_consensus_params(params).packet_mass(&terms.fee_envelope).map_err(io::Error::other)?;
    Ok(Some(VerifiedFeeReserveV1 {
        account: FeeAccount {
            offer: offer.id(),
            lease: offer.lease,
            accepted: point,
            payer,
            original_input: input,
            initial_amount: entry.amount,
            head: input,
            remaining: entry.amount,
            service_paid: 0,
            transaction_fees: 0,
            sequence: 0,
            claim: ClaimSlot::default(),
            paid: PaidIndex::default(),
            released: ReleaseSlot::default(),
        },
        fee_finalization_daa: terms.fee_finalization_daa,
    }))
}
pub(super) fn bind_reserve(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedFeeReserveV1,
) -> Result<(), PalwStateV2Error> {
    let a = &proof.account;
    if a.accepted != *point
        || read::<FeeAccount>(&b.state, key(ACCOUNT, a.offer)).map_err(|_| INVALID)?.is_some()
        || read::<Hash64>(&b.state, lock_key(a.head)).map_err(|_| INVALID)?.is_some()
    {
        return Err(INVALID);
    }
    check_account(&b.state, a).map_err(|_| INVALID)?;
    if b.state
        .fast_cycle_offer(a.offer)
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?
        .offer
        .review
        .is_none_or(|t| t.fee_finalization_daa != proof.fee_finalization_daa)
    {
        return Err(INVALID);
    }
    write(b, a.lease, key(ACCOUNT, a.offer), Some(a))?;
    write(b, a.lease, key(ACTIVE, a.offer), Some(&a.lease))?;
    write(b, a.lease, lock_key(a.head), Some(&a.offer))?;
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        write(b, a.lease, payment_key(a.offer, role), Some(&PaymentSlot::new(a.offer, a.lease, role)))?;
    }
    finalization::reserve(b, a)?;
    super::moe3_award::minimal_review::reserve(b, a.offer, a.lease)
}
pub(super) fn claim_room(state: &PalwChainStateV2, offer: Hash64, claim: Hash64) -> io::Result<bool> {
    // The fee account owns a fixed-size ClaimSlot already charged at offer admission.
    let Some(a) = read::<FeeAccount>(state, key(ACCOUNT, offer))? else { return Ok(false) };
    Ok(a.released.value.is_none() && claim != Hash64::default() && a.claim.value.is_none_or(|old| old == claim))
}
pub(super) fn bind_claim(b: &mut TransitionBuilder<'_>, offer: Hash64, claim: Hash64) -> Result<(), PalwStateV2Error> {
    let mut a = read::<FeeAccount>(&b.state, key(ACCOUNT, offer)).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if a.released.value.is_some() || claim == Hash64::default() || a.claim.value.is_some_and(|old| old != claim) {
        return Err(INVALID);
    }
    if a.claim.value == Some(claim) {
        return Ok(());
    }
    a.claim.value = Some(claim);
    write(b, a.lease, key(ACCOUNT, offer), Some(&a))
}
fn check_account(state: &PalwChainStateV2, a: &FeeAccount) -> io::Result<()> {
    let row = state.fast_cycle_offer(a.offer)?.ok_or_else(|| invalid("review fee account lost its signed Job"))?;
    let t = row.offer.review.as_ref().ok_or_else(|| invalid("legacy Job cannot own a review fee account"))?;
    let lease = state.fast_cycle_lease(a.lease)?.ok_or_else(|| invalid("review fee account lost profile lease"))?;
    t.check_policy(&lease.profile.review.ok_or_else(|| invalid("review fee profile missing"))?)?;
    a.paid.validate()?;
    if a.lease != row.offer.lease
        || a.accepted != row.accepted
        || a.payer != kaspa_hashes::blake2b_512_address_payload(&row.offer.original_fee.payer_key)
        || a.original_input != t.fee_input
        || a.initial_amount <= t.fee_maximum_sompi
        || a.remaining == 0
        || a.service_paid.checked_add(a.transaction_fees).and_then(|n| n.checked_add(a.remaining)) != Some(a.initial_amount)
        || a.service_paid.checked_add(a.transaction_fees).is_none_or(|n| n > t.fee_maximum_sompi)
        || a.sequence as usize != a.paid.len()
        || a.sequence > 2 * (u32::from(lease.profile.review.unwrap().max_replacements) + 1)
        || a.claim.value == Some(Hash64::default())
        || a.sequence == 0 && (a.head != a.original_input || a.remaining != a.initial_amount)
        || a.released.value.is_some_and(|(p, clock)| {
            p.block == Hash64::default() || p.blue_score < a.accepted.blue_score || p.daa_score < a.accepted.daa_score || clock == 0
        })
    {
        return Err(invalid("review fee account changes its original input, finite budget or conserved balance"));
    }
    Ok(())
}
fn earned(
    state: &PalwChainStateV2,
    offer: Hash64,
    allocation: Hash64,
) -> io::Result<Option<(MinimalReviewFeeInstructionV1, Hash64, u64)>> {
    let Some(a) = read::<FeeAccount>(state, key(ACCOUNT, offer))? else { return Ok(None) };
    check_account(state, &a)?;
    let Some(claim) = a.claim.value else { return Ok(None) };
    let Some(assigned) = state.minimal_review_allocation_by_id(allocation)? else { return Ok(None) };
    if assigned.claim != claim {
        return Ok(None);
    }
    let Some(set) = state.minimal_review_candidate_set(claim)? else { return Ok(None) };
    let Some(candidate) = set.candidates.iter().find(|c| Some(c.panel_id) == assigned.selected()) else {
        return Err(invalid("fee allocation lost its exact recipient"));
    };
    let Some(signed) = state.minimal_review_signed_approval(claim, assigned.role)? else { return Ok(None) };
    let approval = verify_approval(&signed, &candidate.signing_key)?;
    if approval.verdict != ReplayVerdictV1::Matches
        || !approval.matches_source(&set.source)
        || approval.allocation != allocation
        || approval.role != assigned.role
        || approval.selected_position != assigned.position
        || approval.panel_id != candidate.panel_id
        || approval.operator_id != candidate.operator_id
    {
        return Ok(None);
    }
    let original = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("earned fee lost Original Job"))?;
    if original.id() != offer {
        return Err(invalid("earned fee attempts another Job's dedicated source"));
    }
    let t = original.offer.review.as_ref().ok_or_else(|| invalid("earned fee lacks original explicit service price"))?;
    let amount =
        if assigned.position == 0 { t.role_fee_sompi[assigned.role.index()] } else { t.replacement_fee_sompi[assigned.role.index()] };
    if amount == 0 || amount > candidate.fee_cap_sompi[assigned.role.index()] || assigned.position > set.policy.max_replacements {
        return Err(invalid("earned service fee exceeds its signed candidate or original Job terms"));
    }
    Ok(Some((
        MinimalReviewFeeInstructionV1 {
            version: 2,
            offer,
            claim,
            allocation,
            role: assigned.role,
            position: assigned.position,
            sequence: a.sequence,
        },
        candidate.payout_payload,
        amount,
    )))
}
impl PalwChainStateV2 {
    pub fn minimal_review_fee_quote(
        &self,
        offer: Hash64,
        allocation: Hash64,
        transaction_fee: u64,
    ) -> io::Result<Option<MinimalReviewFeeQuoteV1>> {
        let Some(a) = read::<FeeAccount>(self, key(ACCOUNT, offer))? else { return Ok(None) };
        check_account(self, &a)?;
        if a.released.value.is_some() || a.paid.contains_key(&allocation) {
            return Ok(None);
        }
        let row = self.fast_cycle_offer(offer)?.ok_or_else(|| invalid("fee quote lost original Job"))?;
        let t = row.offer.review.as_ref().ok_or_else(|| invalid("fee quote lacks signed terms"))?;
        let Some((instruction, recipient, amount)) = earned(self, offer, allocation)? else { return Ok(None) };
        if read::<Hash64>(self, lock_key(a.head))? != Some(offer) {
            return Err(invalid("fee quote lost dedicated native lock"));
        }
        if transaction_fee > t.fee_transaction_maximum_sompi
            || a.service_paid
                .checked_add(a.transaction_fees)
                .and_then(|n| n.checked_add(amount))
                .and_then(|n| n.checked_add(transaction_fee))
                .is_none_or(|n| n > t.fee_maximum_sompi)
        {
            return Err(invalid("fee quote exceeds original total or transaction cap"));
        }
        let change = a
            .remaining
            .checked_sub(amount)
            .and_then(|n| n.checked_sub(transaction_fee))
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid("review fee cannot preserve the payer's exact remaining money"))?;
        Ok(Some(MinimalReviewFeeQuoteV1 {
            parent: self.last_point().ok_or_else(|| invalid("fee quote lacks selected parent"))?.block,
            instruction,
            input: a.head,
            input_amount: a.remaining,
            payer_key: row.offer.original_fee.payer_key,
            recipient,
            service_sompi: amount,
            transaction_fee_sompi: transaction_fee,
            change_sompi: change,
            envelope: t.fee_envelope,
        }))
    }
    pub fn minimal_review_fees_active_for_lease(&self, lease: Hash64) -> io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        for ((table, k), raw) in route.aux.range((TABLE, ACTIVE.to_vec())..) {
            if *table != TABLE || !k.starts_with(ACTIVE) {
                break;
            }
            if borsh::from_slice::<Hash64>(raw)? == lease {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn minimal_review_fee_locked_outpoints(&self) -> io::Result<Vec<TransactionOutpoint>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        route
            .aux
            .range((TABLE, LOCK.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(LOCK))
            .map(|((_, k), _)| borsh::from_slice(&k[LOCK.len()..]))
            .collect()
    }
    pub fn minimal_pending_review_fees_after(&self, after: Option<Hash64>, limit: u32) -> io::Result<Vec<(Hash64, Hash64)>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        for ((table, k), _) in route.aux.range((TABLE, ACTIVE.to_vec())..) {
            if *table != TABLE || !k.starts_with(ACTIVE) {
                break;
            }
            let offer = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid fee active key"))?);
            let a = read::<FeeAccount>(self, key(ACCOUNT, offer))?.ok_or_else(|| invalid("active fee lost account"))?;
            let Some(claim) = a.claim.value else { continue };
            for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
                let Some(signed) = self.minimal_review_signed_approval(claim, role)? else { continue };
                let (approval, _) = crate::palw_minimal_review_v1::decode_approval(&signed)?;
                if !after.is_some_and(|id| approval.allocation <= id)
                    && !a.paid.contains_key(&approval.allocation)
                    && earned(self, offer, approval.allocation)?.is_some()
                {
                    out.push((offer, approval.allocation));
                }
            }
        }
        out.sort_by_key(|(_, allocation)| *allocation);
        out.truncate(limit as usize);
        Ok(out)
    }
}
/// Unlock the same unspent payer change after all earned fees are paid and no
/// new success can arise. This creates no output and consumes no extra fee.
pub(super) fn sweep(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, elapsed: u64) -> Result<(), PalwStateV2Error> {
    let Some(route) = &b.state.kernel_route else { return Ok(()) };
    let ids = route
        .aux
        .range((TABLE, ACTIVE.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE))
        .map(|((_, k), _)| k[ACTIVE.len()..].try_into().map(Hash64::from_bytes).map_err(|_| INVALID))
        .collect::<Result<Vec<_>, _>>()?;
    for id in ids {
        let mut a = read::<FeeAccount>(&b.state, key(ACCOUNT, id)).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let row = b.state.fast_cycle_offer(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let t = row.offer.review.as_ref().ok_or(INVALID)?;
        let lease = b.state.fast_cycle_lease(a.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let now = lease.profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?;
        let mut completed = 0;
        let mut unpaid = false;
        if let Some(claim) = a.claim.value {
            for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
                if let Some(signed) = b.state.minimal_review_signed_approval(claim, role).map_err(|_| INVALID)? {
                    let (approval, _) = crate::palw_minimal_review_v1::decode_approval(&signed).map_err(|_| INVALID)?;
                    if earned(&b.state, id, approval.allocation).map_err(|_| INVALID)?.is_some() {
                        completed += 1;
                        unpaid |= !a.paid.contains_key(&approval.allocation);
                    }
                }
            }
        }
        let ended = completed == 2
            || matches!(row.phase, super::fast_jobs::JobPhaseV1::Unexecuted { .. })
            || now >= t.original_deadline_ms
            || point.daa_score > t.original_deadline_daa;
        finalization::advance(b, point, &a, completed == 2 && !unpaid)?;
        if !ended || unpaid {
            continue;
        }
        if a.released.value.is_some() || read::<Hash64>(&b.state, lock_key(a.head)).map_err(|_| INVALID)? != Some(id) {
            return Err(INVALID);
        }
        a.released.value = Some((*point, now));
        write::<Hash64>(b, a.lease, lock_key(a.head), None)?;
        write::<Hash64>(b, a.lease, key(ACTIVE, id), None)?;
        write(b, a.lease, key(ACCOUNT, id), Some(&a))?;
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(FeeAccount;offer,lease,accepted,payer,original_input,initial_amount,head,remaining,
    service_paid,transaction_fees,sequence,claim,paid,released);
crate::palw_native_resource_v1::wire::wire_struct!(FeeAccount;Hash64,Hash64,PalwBlockContextV2,Hash64,TransactionOutpoint,u64,
    TransactionOutpoint,u64,u64,u64,u32,ClaimSlot,PaidIndex,ReleaseSlot);
crate::palw_native_resource_v1::native_struct!(VerifiedFeeReserveV1;account,fee_finalization_daa);
