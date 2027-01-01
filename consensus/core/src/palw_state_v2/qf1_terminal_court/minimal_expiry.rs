//! Prospective C=0 expiry of explicitly adopted MinimalGC2 Originals.
//! Old P2 uses its original due namespace and keeps its historical fold.
//! Every due right is handled at the original DAA, without a delayed batch.
use super::*;
use crate::palw_state_v2::gc2_protocol_profile::MinimalContract;
use crate::palw_bond_budget_v1::PalwBudgetOriginV1;
use crate::palw_gc2::minimal_activation_v1::IsolatedMinimalActivationV1;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_state_v2::{fast_jobs::AcceptedJobOfferV1, gc2_original_receipt::OriginalSource};
use std::{collections::BTreeSet, io, ops::Bound::{Excluded, Included, Unbounded}};
use crate::palw_native_resource_v1::{
    BTreeNodeEnvelopeV1, NativeRetainedV1, TirNativeRequestsV1, reserve_native_requests_v1,
};
use crate::palw_state_v2::court6h::PayloadPinsV1;

mod custody;
pub(super) use custody::{check_delta, check_entries};

fn mismatch() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("minimal deferred expiry lost its adopted native contract")
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "minimal expiry changes its adopted Original/Job owner")
}
fn activation(
    builder: &TransitionBuilder<'_>, parent: &PalwChainStateV2, point: &PalwBlockContextV2,
) -> Result<Option<MinimalContract>, PalwStateV2Error> {
    let retained = parent.gc2_minimal_contract().map_err(|_| mismatch())?;
    let expected = builder.extras.gc2_protocol_profile.and_then(|p| MinimalContract::at(p, point.daa_score));
    let Some(value) = expected else {
        if retained.is_some() { return Err(mismatch()); }
        return Ok(None);
    };
    parent.check_gc2_protocol_profile(builder.extras.gc2_protocol_profile).map_err(|_| mismatch())?;
    match retained {
        Some(old) if old == value => (),
        None => value.check_parent(parent).map_err(|_| mismatch())?,
        _ => return Err(mismatch()),
    }
    Ok(Some(value))
}
fn source_offer(
    route: &PalwKernelRouteStateV1, value: &IsolatedMinimalActivationV1,
    source: &OriginalSource, claim: Hash64, reservation: Hash64, expires_at: u64,
) -> io::Result<AcceptedJobOfferV1> {
    let profile = super::super::gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
    source.check_manifest(&profile.manifest)?;
    let accepted = super::super::fast_jobs::execution::original_source_offer(route, source)?;
    let offer = &accepted.offer;
    if source.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        || source.reservation != reservation || source.subject.original_id != claim
        || source.work.protocol_profile != value.base_profile_id
        || source.work.genesis_hash != value.genesis || source.work.network_id != value.network
        || source.open_daa < value.activation_daa || accepted.accepted.daa_score < value.activation_daa
        || offer.profile != value.profile.id() || offer.network != value.network
        || offer.job.gc2.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        || offer.job.gc2.protocol_profile != value.base_profile_id
        || offer.job.quote.deadline.checked_add(1).is_none_or(|bound| expires_at > bound)
    { return Err(invalid()); }
    Ok(accepted)
}
fn selected_contract(
    state: &PalwChainStateV2, value: &IsolatedMinimalActivationV1,
    claim: Hash64, reservation: Hash64, expires_at: u64,
) -> Result<Hash64, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let source = state.gc2_original_source(claim).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    let accepted = source_offer(route, value, &source, claim, reservation, expires_at).map_err(|_| mismatch())?;
    // Rebinding moved the whole Job reserve to one EXEC. An issued or
    // partially consumed right is never an unissued expiry, even after GC.
    let budget = state.bond_budget().ok_or_else(mismatch)?;
    if budget.claim_row(&accepted.reward_reservation).is_some()
        || state.moe3_consumed_slot(reservation)?.is_some()
        || state.confirmation_award(claim).map_err(|_| mismatch())?.is_some()
        || state.private_moe2_exec_settlement(&claim).is_some()
    { return Err(mismatch()); }
    if let Some(row) = budget.claim_row(&reservation) {
        let PalwBudgetOriginV1::FastExecBound { close, slot, expires_at: bound,
            offer, offer_accepted_daa, source_anchor } = row.origin else { return Err(mismatch()); };
        if close != source.work.execution_anchor || slot != source.work.exec_slot
            || offer != accepted.id() || offer_accepted_daa != accepted.accepted.daa_score
            || row.accepted_daa != accepted.accepted.daa_score || source_anchor != accepted.offer.source_anchor
            || accepted.offer.job.quote.deadline.checked_add(1) != Some(bound) || expires_at > bound
            || row.bond != accepted.offer.job.quote.funding_bond
            || row.model.is_none_or(|(model, _)| model != accepted.offer.job.quote.model)
            || row.reserved.claims != 1 || row.consumed != crate::palw_bond_budget_v1::PalwBudgetVectorV1::ZERO
            || (row.reserved.reward_sompi != 0 && row.reserved.reward_sompi != accepted.reserved_reward_sompi)
        { return Err(mismatch()); }
        budget.unissued_exec_views(reservation, row).map_err(|_| mismatch())?;
    }
    // A collected budget row cannot remove the retained native source owners.
    Ok(accepted.id())
}

/// A pending original belongs to its accepted Job even if EXEC or Original
/// lands after a public adoption. Keep the historical due namespace for that Job.
fn preexisting_public_job(
    route: &PalwKernelRouteStateV1, contract: MinimalContract, source: &OriginalSource,
) -> io::Result<bool> {
    let MinimalContract::Public(public) = contract else { return Ok(false); };
    let accepted = super::super::fast_jobs::execution::original_source_offer(route, source)?;
    Ok(accepted.accepted.daa_score < public.activation_daa)
}

/// The sealed input is known at Original creation; select the final due key
/// directly instead of transiently rekeying a legacy row.
pub(super) fn initial_due_prefix(
    builder: &TransitionBuilder<'_>, point: &PalwBlockContextV2, source: Option<&OriginalSource>,
    claim: Hash64, reservation: Hash64, last_award_daa: u64,
) -> Result<&'static [u8; 8], PalwStateV2Error> {
    let Some(source) = source.filter(|s| s.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION)
        else { return Ok(DEFERRED_AWARD_DUE); };
    let value = builder.extras.gc2_protocol_profile.and_then(|p| MinimalContract::at(p, point.daa_score))
        .ok_or_else(mismatch)?;
    // fold_capacity authenticated the exact parent before Original writes.
    if builder.state.gc2_minimal_contract().map_err(|_| mismatch())? != Some(value)
        || source.original_block != point.block
    { return Err(mismatch()); }
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    if preexisting_public_job(route, value, source).map_err(|_| mismatch())? { return Ok(DEFERRED_AWARD_DUE); }
    source_offer(route, &value, source, claim, reservation,
        last_award_daa.checked_add(1).ok_or_else(mismatch)?).map_err(|_| mismatch())?;
    Ok(MINIMAL_DEFERRED_AWARD_DUE)
}

/// Snapshot ownership comes from the retained source, never a chosen prefix
/// or a still-live Court payload/slot.
pub(super) fn snapshot_is_minimal(
    route: &PalwKernelRouteStateV1, claim: Hash64, reservation: Hash64, expires_at: u64,
) -> io::Result<bool> {
    let Some(source) = super::super::gc2_original_receipt::read_source(route, claim)?
        else { return Ok(false); };
    if source.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION { return Ok(false); }
    let value = super::super::gc2_protocol_profile::read_minimal_contract(route)?.ok_or_else(invalid)?;
    if preexisting_public_job(route, value, &source)? { return Ok(false); }
    source_offer(route, &value, &source, claim, reservation, expires_at)?;
    Ok(true)
}

/// Closed Job frames remain charged by fast_jobs::retained_bytes and
/// fast_cycle::stock::actual. Lease admission subtracts closed stock from
/// schedule_available, whose stock axis cannot exceed schedule_partition[5].
/// Each due has one distinct accepted Job: ignoring all value bytes gives a
/// conservative finite bound even after payload release. No active-slot cap
/// or deadline extension is assumed here.
fn maximum_pending(value: &IsolatedMinimalActivationV1) -> u64 {
    let minimum_offer_frame = 9 + super::super::fast_jobs::OFFER.len() as u64 + 64;
    value.schedule.schedule_partition.0[5] / minimum_offer_frame
}
fn due_extent(route: &PalwKernelRouteStateV1, now: u64, maximum: u64) -> Result<usize, PalwStateV2Error> {
    let mut count = 0u64;
    for ((table, k), raw) in route.aux.range((TABLE, MINIMAL_DEFERRED_AWARD_DUE.to_vec())..) {
        if *table != TABLE || !k.starts_with(MINIMAL_DEFERRED_AWARD_DUE) { break; }
        let (expiry, _) = decode_deferred_award_due_key(k).ok_or_else(mismatch)?;
        if expiry > now { break; }
        if count >= maximum || raw.len() != 64 { return Err(mismatch()); }
        count = count.checked_add(1).ok_or_else(mismatch)?;
    }
    usize::try_from(count).map_err(|_| mismatch())
}

/// A verified failed review explains only why no public window was opened.
/// It never excuses another live Court, supply, split or collection obligation.
fn obligations_required(mut pins: PayloadPinsV1, verified_failed_review: bool) -> bool {
    if verified_failed_review { pins.missing_public_window = false; }
    pins.required()
}

fn add_review_row_requests(
    route: &PalwKernelRouteStateV1, key: &[u8], requests: &mut TirNativeRequestsV1,
) -> Result<(), PalwStateV2Error> {
    let Some(raw) = route.aux.get(&(TABLE, key.to_vec())) else { return Ok(()); };
    let mut reader = crate::palw_native_resource_v1::NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
    let shape = super::super::minimal_review::scan_row(key, &mut reader).map_err(|_| mismatch())?;
    if reader.remaining() != 0 { return Err(mismatch()); }
    requests.add_v1(shape.heap.checked_mul(2).ok_or_else(mismatch)?)
        .map_err(PalwStateV2Error::NativeResource)?;
    requests.vec_v1::<u8>(raw.len() as u64).map_err(PalwStateV2Error::NativeResource)
}

/// Existing review codecs supply the actual variable-size decode shape.
/// Failure validation can coexist with its snapshot/work/fault and serialized
/// commitments; the two record copies and bounded candidate uniqueness trees
/// are charged before reading, not hidden in the old 32 KiB Job scratch.
fn review_read_workspace(
    route: &PalwKernelRouteStateV1, accepted: &AcceptedJobOfferV1, claim: Hash64,
) -> Result<Option<crate::palw_native_resource_v1::NativeDemandLeaseV1>, PalwStateV2Error> {
    let terms = accepted.offer.review.as_ref().ok_or_else(mismatch)?;
    let mut requests = TirNativeRequestsV1::new();
    for (prefix, id) in [
        (b"MinimalReview/v2/snapshot/".as_slice(), terms.candidate_snapshot),
        (b"MinimalReview/v2/work/".as_slice(), claim),
        (b"MinimalReview/v2/approved/".as_slice(), claim),
        (b"MinimalReview/v2/work-fault/".as_slice(), claim),
        (b"MinimalReview/v2/failed/".as_slice(), claim),
        (b"MinimalReview/v2/supply-start/".as_slice(), claim),
    ] {
        let key = [prefix, id.as_byte_slice()].concat();
        add_review_row_requests(route, &key, &mut requests)?;
    }
    // Public-window authentication also re-opens two signed replay rows and
    // the selected four-root probes. These are claim-local prefixes, bounded
    // by the existing dual-role and <=4 probes/tree codec policies.
    for (prefix, maximum) in [
        (b"MinimalReview/v2/replay/".as_slice(), 2usize),
        (b"MinimalReview/v2/supply-probe/".as_slice(), 16usize),
    ] {
        let prefix = [prefix, claim.as_byte_slice()].concat();
        for (index, ((table, key), _)) in route.aux.range((TABLE, prefix.clone())..).enumerate() {
            if *table != TABLE || !key.starts_with(&prefix) { break; }
            if index >= maximum { return Err(mismatch()); }
            add_review_row_requests(route, key, &mut requests)?;
        }
    }
    // The outer supply check and its one current probe each derive a bounded
    // coordinate vector; the accumulated IDs and current tree index coexist.
    requests.vec_v1::<crate::palw_tb1::panel_material::PublicOpening>(32)
        .map_err(PalwStateV2Error::NativeResource)?;
    requests.vec_v1::<Hash64>(16).map_err(PalwStateV2Error::NativeResource)?;
    requests.exact_v1::<BTreeNodeEnvelopeV1<u64, ()>>(4).map_err(PalwStateV2Error::NativeResource)?;
    let candidates = crate::palw_minimal_review_v1::MAX_CANDIDATES as u64;
    requests.exact_v1::<BTreeSet<Hash64>>(4).map_err(PalwStateV2Error::NativeResource)?;
    requests.exact_v1::<BTreeNodeEnvelopeV1<Hash64, ()>>(2 * candidates).map_err(PalwStateV2Error::NativeResource)?;
    requests.exact_v1::<BTreeNodeEnvelopeV1<PalwBondKeyV2, ()>>(candidates).map_err(PalwStateV2Error::NativeResource)?;
    requests.exact_v1::<BTreeNodeEnvelopeV1<&[u8;2592], ()>>(candidates).map_err(PalwStateV2Error::NativeResource)?;
    reserve_native_requests_v1(requests.bytes_v1()).map_err(PalwStateV2Error::NativeResource)
}

/// Both expiry writers re-open the same adopted native Original/Job/EXEC.
/// A bare due key or a caller-supplied reserve ID cannot acquire this exemption.
fn pending_contract(
    state: &PalwChainStateV2, value: &IsolatedMinimalActivationV1,
    claim: Hash64, reservation: Hash64, expires_at: u64,
) -> Result<(Hash64, bool), PalwStateV2Error> {
    let offer = selected_contract(state, value, claim, reservation, expires_at)?;
    if state.last_point().is_none_or(|point| point.daa_score < expires_at)
        && state.bond_budget().and_then(|book| book.claim_row(&reservation)).is_none()
    {
        // The signed EXEC lasts at least until this cutoff. Ordinary
        // budget GC cannot have removed it on an earlier parent.
        return Err(mismatch());
    }
    let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let due = scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE, expires_at, claim);
    if pending_deferred_award_due(route, expires_at, claim).map_err(|_| mismatch())? != Some((due, reservation))
        || state.qf1_deferred_award_window(claim) != Some((reservation, expires_at))
        || route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_EXPIRED, claim)))
    { return Err(mismatch()); }
    let accepted = state.fast_cycle_offer(offer).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    let _read_workspace = review_read_workspace(route, &accepted, claim)?;
    let pins = state.fast_payload_pins(claim).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    let failed = state.minimal_failed_review(claim).map_err(|_| mismatch())?;
    if let Some(failed) = &failed {
        let terms = accepted.offer.review.as_ref().ok_or_else(mismatch)?;
        if failed.offer != offer || failed.lease != accepted.offer.lease || failed.snapshot != terms.candidate_snapshot {
            return Err(mismatch());
        }
    }
    let held = obligations_required(pins, failed.is_some());
    if held && state.bond_budget().and_then(|budget| budget.claim_row(&reservation)).is_none_or(|row|
        !row.open || !row.live || row.reserved.reward_sompi != accepted.reserved_reward_sompi)
    {
        // A compact source authenticates history, but cannot recreate released money.
        return Err(mismatch());
    }
    Ok((offer, held))
}

/// Retain every exact pinned reserve in the finite due prefix. Validate all
/// owners and offer uniqueness before either caller can mutate accounting.
fn pinned_for_activation(
    state: &PalwChainStateV2, value: &IsolatedMinimalActivationV1, now: u64,
) -> Result<NativeRetainedV1<BTreeSet<Hash64>>, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let count = due_extent(route, now, maximum_pending(value))?;
    let mut requests = TirNativeRequestsV1::new();
    requests.exact_v1::<BTreeSet<Hash64>>(2).map_err(PalwStateV2Error::NativeResource)?;
    requests.exact_v1::<BTreeNodeEnvelopeV1<Hash64, ()>>(
        u64::try_from(count).map_err(|_| mismatch())?.checked_mul(2).ok_or_else(mismatch)?)
        .map_err(PalwStateV2Error::NativeResource)?;
    requests.add_v1(2 * crate::palw_fast_final600::offer::MAX_BODY_BYTES as u64)
        .map_err(PalwStateV2Error::NativeResource)?;
    let lease = reserve_native_requests_v1(requests.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?;
    let mut offers = BTreeSet::new();
    let mut held = BTreeSet::new();
    for ((_, key), raw) in route.aux.range((TABLE, MINIMAL_DEFERRED_AWARD_DUE.to_vec())..).take(count) {
        let (expires_at, claim) = decode_deferred_award_due_key(key).ok_or_else(mismatch)?;
        let reservation: Hash64 = borsh::from_slice(raw).map_err(|_| mismatch())?;
        let (offer, keep) = pending_contract(state, value, claim, reservation, expires_at)?;
        if !offers.insert(offer) { return Err(mismatch()); }
        if keep { held.insert(reservation); }
    }
    Ok(NativeRetainedV1::from_owner_reserved_v1(held, lease))
}

/// Budget admission previews have no runtime extras: authenticate the immutable
/// descriptor retained by native state, then use the identical bounded reader.
/// No descriptor leaves every historical budget path unchanged.
pub(in crate::palw_state_v2) fn pinned_minimal_award_reservations(
    state: &PalwChainStateV2, now: u64,
) -> Result<NativeRetainedV1<BTreeSet<Hash64>>, PalwStateV2Error> {
    let Some(value) = state.gc2_minimal_contract().map_err(|_| mismatch())? else {
        return Ok(NativeRetainedV1::from_owner_reserved_v1(BTreeSet::new(), None));
    };
    if now < value.activation_daa { return Err(mismatch()); }
    pinned_for_activation(state, &value, now)
}

/// Same pre-object invocation in rehearsal and the ordinary ordered fold.
pub(in crate::palw_state_v2) fn sweep_minimal_deferred_awards(
    builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, point: &PalwBlockContextV2,
) -> Result<bool, PalwStateV2Error> {
    let Some(value) = activation(builder, parent, point)? else { return Ok(false); };
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let count = due_extent(route, point.daa_score, maximum_pending(&value))?;
    if count == 0 { return Ok(true); }

    let held = pinned_for_activation(&builder.state, &value, point.daa_score)?;
    // A held first row must not starve a later unpinned due right. The cursor
    // advances over original keys; no deadline/source/window is rewritten.
    let mut lower = Included((TABLE, MINIMAL_DEFERRED_AWARD_DUE.to_vec()));
    for _ in 0..count {
        let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
        let ((table, key), raw) = route.aux.range((lower.clone(), Unbounded)).next().ok_or_else(mismatch)?;
        if *table != TABLE || !key.starts_with(MINIMAL_DEFERRED_AWARD_DUE) { return Err(mismatch()); }
        let (expires_at, claim) = decode_deferred_award_due_key(key).ok_or_else(mismatch)?;
        let reservation: Hash64 = borsh::from_slice(raw).map_err(|_| mismatch())?;
        let due = key.clone();
        lower = Excluded((TABLE, due.clone()));
        if held.contains(&reservation) { continue; }
        expire_deferred_award_due(builder, claim, reservation, expires_at, due)?;
    }
    Ok(true)
}

#[cfg(test)]
pub(super) mod tests;
