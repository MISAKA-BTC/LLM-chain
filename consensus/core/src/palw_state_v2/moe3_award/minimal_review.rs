//! Versioned nominal/actual issuance receipt. Its fixed slot is reserved by
//! the signed Job; binding rekeys the same bytes and creates no second mint.
use super::*;
use crate::{
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1,
};
use std::{collections::BTreeMap, io};
pub(crate) const PREFIX: &[u8] = b"MinimalReviewFee/v2/award/";
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct MinimalReviewAwardReceiptV2 {
    pub version: u16,
    pub source: Hash64,
    pub block: Hash64,
    pub work: Hash64,
    pub reservation: Hash64,
    pub quote: MinimalReviewRewardQuoteV1,
}
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
struct Slot {
    offer: Hash64,
    lease: Hash64,
    awarded: bool,
    receipt: MinimalReviewAwardReceiptV2,
    confirmation: super::gc2_confirmation::MinimalSourceConfirmationV1,
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid minimal-review reward issuance receipt")
}
fn empty() -> MinimalReviewAwardReceiptV2 {
    let z = Hash64::default();
    MinimalReviewAwardReceiptV2 {
        version: 0,
        source: z,
        block: z,
        work: z,
        reservation: z,
        quote: MinimalReviewRewardQuoteV1 {
            version: 0,
            offer: z,
            claim: z,
            payer: z,
            fee_finalization: z,
            nominal_sompi: 0,
            panel_budget_sompi: 0,
            paid_service_sompi: 0,
            reimbursement_sompi: 0,
            unissued_sompi: 0,
            issued_sompi: 0,
        },
    }
}
fn slot_key(awarded: bool, id: Hash64) -> Vec<u8> {
    [PREFIX, &[u8::from(awarded)], id.as_byte_slice()].concat()
}
fn decode(k: &[u8], bytes: &[u8]) -> io::Result<Slot> {
    let s: Slot = borsh::from_slice(bytes)?;
    if [s.offer, s.lease].contains(&Hash64::default())
        || *k != slot_key(s.awarded, if s.awarded { s.receipt.quote.claim } else { s.offer })
        || !s.awarded && (s.receipt != empty() || !s.confirmation.is_placeholder())
    {
        return Err(bad());
    }
    if s.awarded {
        s.receipt.quote.validate()?;
        if s.receipt.version != 2
            || s.receipt.quote.offer != s.offer
            || [s.receipt.source, s.receipt.block, s.receipt.work, s.receipt.reservation].contains(&Hash64::default())
        {
            return Err(bad());
        }
    }
    Ok(s)
}
pub(crate) fn row_lease(k: &[u8], bytes: &[u8]) -> io::Result<Hash64> {
    Ok(decode(k, bytes)?.lease)
}
pub(crate) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.len() != PREFIX.len() + 65 || !matches!(k[PREFIX.len()], 0 | 1) {
        return Err(bad());
    }
    Slot::scan_native_wire_v1(r)
}
fn initial(state: &PalwChainStateV2, offer: Hash64, lease: Hash64) -> io::Result<Slot> {
    Ok(Slot {
        offer,
        lease,
        awarded: false,
        receipt: empty(),
        confirmation: super::gc2_confirmation::MinimalSourceConfirmationV1::placeholder(state)?,
    })
}
pub(in crate::palw_state_v2) fn initial_retained_bytes(state: &PalwChainStateV2, offer: Hash64, lease: Hash64) -> io::Result<u64> {
    super::super::minimal_review_fee::frame_bytes(&slot_key(false, offer), &initial(state, offer, lease)?)
}
pub(in crate::palw_state_v2) fn reserve(b: &mut TransitionBuilder<'_>, offer: Hash64, lease: Hash64) -> Result<(), PalwStateV2Error> {
    let s = initial(&b.state, offer, lease)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("minimal confirmation slot profile unavailable"))?;
    let k = slot_key(false, offer);
    if b.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, k.clone()))) {
        return Err(PalwStateV2Error::DeltaMismatch("review award slot already reserved"));
    }
    let start = b.entries.len();
    b.write_kernel_row_encoded_v1(TABLE, &k, Some(&s))?;
    super::super::fast_cycle::charge_retained_rows(b, lease, start)
}
pub(super) fn bind(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    receipt: &AwardReceipt,
    q: &MinimalReviewRewardQuoteV1,
    proof: &super::gc2_confirmation::MinimalRewardSourceProofV1,
) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("minimal issuance changes original fee settlement");
    let route = b.state.kernel_route.as_ref().ok_or(invalid.clone())?;
    let old = slot_key(false, q.offer);
    let new = slot_key(true, claim);
    let mut s = decode(&old, route.aux.get(&(TABLE, old.clone())).ok_or(invalid.clone())?).map_err(|_| invalid.clone())?;
    if s.awarded
        || route.aux.contains_key(&(TABLE, new.clone()))
        || q.claim != claim
        || b.state.minimal_review_reward_quote(claim, receipt.coinbase).map_err(|_| invalid.clone())?.as_ref() != Some(q)
    {
        return Err(invalid);
    }
    if s.confirmation.capacity() != proof.confirmation().capacity()
        || borsh::to_vec(&s.confirmation).map_err(|_| invalid.clone())?.len()
            != borsh::to_vec(proof.confirmation()).map_err(|_| invalid.clone())?.len()
    {
        return Err(invalid);
    }
    s.confirmation = proof.confirmation().clone();
    s.awarded = true;
    s.receipt = MinimalReviewAwardReceiptV2 {
        version: 2,
        source: receipt.source,
        block: receipt.block,
        work: receipt.work,
        reservation: receipt.reservation,
        quote: q.clone(),
    };
    let start = b.entries.len();
    b.write_kernel_row(TABLE, old, None)?;
    b.write_kernel_row_encoded_v1(TABLE, &new, Some(&s))?;
    super::super::fast_cycle::charge_retained_rows(b, s.lease, start)
}
pub(crate) fn checked(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    receipt: &AwardReceipt,
) -> Result<Option<MinimalReviewAwardReceiptV2>, &'static str> {
    let k = slot_key(true, claim);
    let Some(raw) = route.aux.get(&(TABLE, k.clone())) else { return Ok(None) };
    let s = decode(&k, raw).map_err(|_| "invalid minimal award sidecar")?;
    let r = s.receipt;
    if !s.awarded
        || r.source != receipt.source
        || r.block != receipt.block
        || r.work != receipt.work
        || r.reservation != receipt.reservation
        || r.quote.claim != claim
        || r.quote.nominal_sompi != receipt.coinbase
        || r.quote.panel_budget_sompi != receipt.panel
    {
        return Err("minimal award sidecar changes original nominal allocation");
    }
    Ok(Some(r))
}
/// New awards are first economically mature at their authenticated issuance.
/// Restore reopens the exact native source and one-use consumption; the full
/// bounded confirmation is also checked by validate_state below.
pub(super) fn credit_maturity(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    receipt: &AwardReceipt,
) -> Result<Option<u64>, &'static str> {
    let Some(award) = checked(route, claim, receipt)? else { return Ok(None) };
    let k = slot_key(true, claim);
    let slot = decode(&k, route.aux.get(&(TABLE, k.clone())).ok_or("missing minimal credit owner")?)
        .map_err(|_| "invalid minimal credit owner")?;
    let source = super::super::gc2_original_receipt::read_source(route, claim)
        .map_err(|_| "invalid minimal credit Original")?
        .ok_or("minimal credit lost its Original")?;
    super::super::fast_jobs::execution::check_source(route, &source).map_err(|_| "minimal credit changes its native EXEC source")?;
    let funding: IssuedFunding =
        route.aux_row(TABLE, &row(b'U', claim.as_byte_slice())).ok_or("minimal credit lost actual funding")?;
    let reference = Moe2AwardReference {
        claim,
        close: source.work.execution_anchor,
        slot: source.work.exec_slot,
        attempt: funding.attempt,
        reservation: receipt.reservation,
    };
    let daa = slot.confirmation.issuance_daa();
    if award.quote.issued_sompi == 0
        || funding.output_value < award.quote.issued_sompi
        || funding.expiry_close_slot != Some((reference.close, reference.slot))
        || daa < funding.source_daa
        || source.reservation != receipt.reservation
        || route.aux.contains_key(&(TABLE, row(b'L', claim.as_byte_slice())))
        || !super::super::gc2_original_receipt::consumption_matches_source(route, &source, reference, receipt.work)
            .map_err(|_| "invalid minimal credit consumed Work")?
    {
        return Err("minimal credit differs from first authenticated monetary maturity");
    }
    Ok(Some(daa))
}
pub(crate) fn issued(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    receipt: &AwardReceipt,
) -> Result<u64, &'static str> {
    Ok(checked(route, claim, receipt)?.map_or(receipt.coinbase, |r| r.quote.issued_sompi))
}
pub(crate) fn panel(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    receipt: &AwardReceipt,
) -> Result<u64, &'static str> {
    Ok(checked(route, claim, receipt)?.map_or(receipt.panel, |r| r.quote.reimbursement_sompi))
}
impl PalwChainStateV2 {
    /// Display-only opening of a retained native issuance. This never creates a
    /// confirmation or monetary authority from a decoded or caller-provided row.
    pub fn minimal_source_confirmation_observation(&self, claim: Hash64, max_refs: u32) -> io::Result<Option<serde_json::Value>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(receipt) = self.moe3_award_receipt(claim) else { return Ok(None) };
        let Some(award) = checked(route, claim, &receipt).map_err(io::Error::other)? else { return Ok(None) };
        let key = slot_key(true, claim);
        let slot = decode(&key, route.aux.get(&(TABLE, key.clone())).ok_or_else(bad)?)?;
        // The existing owner check reopens the exact native funding and one-use
        // Work/Attempt consumption. Presence of an award row alone is insufficient.
        let issuance_daa = credit_maturity(route, claim, &receipt).map_err(io::Error::other)?.ok_or_else(bad)?;
        let mut view = slot.confirmation.checked_observation(self, claim, award.source, max_refs)?;
        if slot.confirmation.issuance_daa() != issuance_daa {
            return Err(bad());
        }
        view["monetaryConsumptionChecked"] = serde_json::Value::Bool(true);
        Ok(Some(view))
    }
    pub fn moe3_minimal_review_award(&self, claim: Hash64) -> io::Result<Option<MinimalReviewAwardReceiptV2>> {
        let Some(r) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(receipt) = self.moe3_award_receipt(claim) else { return Ok(None) };
        checked(r, claim, &receipt).map_err(io::Error::other)
    }
}
pub(in crate::palw_state_v2) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("invalid retained minimal issuance");
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    let mut owners = BTreeMap::new();
    let mut awarded = BTreeMap::new();
    for ((t, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *t != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        let s = decode(k, raw).map_err(|_| invalid.clone())?;
        let offer = state.fast_cycle_offer(s.offer).map_err(|_| invalid.clone())?.ok_or(invalid.clone())?;
        if offer.offer.review.is_none() || offer.offer.lease != s.lease || owners.insert(s.offer, ()).is_some() {
            return Err(invalid);
        }
        if s.awarded {
            if awarded.insert(s.receipt.quote.claim, s.offer).is_some() {
                return Err(invalid);
            }
            s.confirmation.check_retained(state, s.receipt.quote.claim, s.receipt.source).map_err(|_| invalid.clone())?;
            let receipt = state.moe3_award_receipt(s.receipt.quote.claim).ok_or(invalid.clone())?;
            checked(route, s.receipt.quote.claim, &receipt).map_err(|_| invalid.clone())?;
            if state.minimal_review_reward_quote(s.receipt.quote.claim, receipt.coinbase).map_err(|_| invalid.clone())?
                != Some(s.receipt.quote)
            {
                return Err(invalid);
            }
            if route.aux.contains_key(&(TABLE, row(b'L', s.receipt.quote.claim.as_byte_slice()))) {
                return Err(invalid);
            }
        } else if s.confirmation
            != super::gc2_confirmation::MinimalSourceConfirmationV1::placeholder(state).map_err(|_| invalid.clone())?
        {
            return Err(invalid);
        }
    }
    for ((t, k), raw) in route.aux.range((TABLE, super::super::fast_jobs::OFFER.to_vec())..) {
        if *t != TABLE || !k.starts_with(super::super::fast_jobs::OFFER) {
            break;
        }
        let offer: super::super::fast_jobs::AcceptedJobOfferV1 = borsh::from_slice(raw).map_err(|_| invalid.clone())?;
        if offer.offer.review.is_some() != owners.contains_key(&offer.id()) {
            return Err(invalid);
        }
    }
    let prefix = row(b'r', &[]);
    for ((t, k), _) in route.aux.range((TABLE, prefix.clone())..) {
        if *t != TABLE || !k.starts_with(&prefix) {
            break;
        }
        let claim = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid.clone())?);
        if let Some(offer) = state.minimal_review_original_offer(claim).map_err(|_| invalid.clone())?
            && offer.offer.review.is_some()
            && awarded.get(&claim) != Some(&offer.id())
        {
            return Err(invalid);
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("invalid minimal issuance slot transition");
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = e else { continue };
        if !k.starts_with(PREFIX) {
            continue;
        }
        if *table != TABLE {
            return Err(invalid);
        }
        match (old, new) {
            (None, Some(raw)) => {
                let s = decode(k, raw).map_err(|_| invalid.clone())?;
                if s.awarded && s.receipt.block != delta.point.block {
                    return Err(invalid);
                }
            }
            (Some(raw), None) => {
                if decode(k, raw).map_err(|_| invalid.clone())?.awarded {
                    return Err(invalid);
                }
            }
            _ => return Err(invalid),
        }
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(MinimalReviewAwardReceiptV2;version,source,block,work,reservation,quote);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewAwardReceiptV2;u16,Hash64,Hash64,Hash64,Hash64,MinimalReviewRewardQuoteV1);
crate::palw_native_resource_v1::native_struct!(Slot;offer,lease,awarded,receipt,confirmation);
crate::palw_native_resource_v1::wire::wire_struct!(Slot;Hash64,Hash64,bool,MinimalReviewAwardReceiptV2,super::gc2_confirmation::MinimalSourceConfirmationV1);
