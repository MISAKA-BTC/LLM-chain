use super::{Gc2DealerContext, invalid, pending};
use crate::{
    Hash64, api::ConsensusApi, block::Block, config::params::Params, palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::PalwChainStateV2,
};
use std::io;
pub(super) fn actual_body(native: &dyn ConsensusApi, hash: Hash64) -> io::Result<Block> {
    let block = match native.get_block(hash) {
        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_)) => native.palw_qf1_source_body(hash),
        value => value,
    }
    .map_err(|why| pending(format!("GC2 original source body unavailable: {why}")))?;
    crate::palw_tb1::verify_accepted_body(&block, hash).map_err(|why| match why {
        NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
        NativeDecodeErrorV1::Decode(()) => invalid("GC2 source body differs from its actual commitment"),
    })?;
    Ok(block)
}

pub(super) fn authenticate(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
) -> io::Result<()> {
    original(params, native, state, context).map(|_| ())
}
pub(super) fn original(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
) -> io::Result<crate::palw_state_v2::gc2_dealer_lifecycle::plan2_history::VerifiedPlanOrigin> {
    if state.gc2_consensus_fault_receipt(context.profile().id())?.is_some() {
        return Err(invalid("GC2 prospective work is stopped by its selected fault receipt"));
    }
    checked_origin(params, native, state, context)
}
/// Historical verification of an already accepted source. Subsequent Court
/// outcomes do not remove its original signature, accepted location or fee.
pub(super) fn authenticate_retained_origin(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
) -> io::Result<()> {
    checked_origin(params, native, state, context).map(|_| ())
}
fn checked_origin(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
) -> io::Result<crate::palw_state_v2::gc2_dealer_lifecycle::plan2_history::VerifiedPlanOrigin> {
    let profile = context.profile();
    let tip = context.parent();
    if params.isolated_gc2_profile() != Some(profile) || state.last_point().map(|point| point.block) != Some(tip) {
        return Err(invalid("GC2 retained original profile and selected native state differ"));
    }
    let limits = profile.manifest().history;
    let plan = context
        .plan_authorization()
        .filter(|plan| super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(plan.version))
        .ok_or_else(|| invalid("GC2 paid stage requires the original signed conditional PLAN3"))?;
    let mut plan_checked = None;
    native.palw_with_gc2_acceptance_v1(plan.accepted_block, limits, &mut |accepted| {
        if plan_checked.is_some() {
            return Err(invalid("GC2 repeated plan history callback"));
        }
        let loc = context.plan_source(accepted)?.ok_or_else(|| invalid("GC2 plan has no source locator"))?;
        let body = actual_body(native, loc.source_block)?;
        let origin = context.read_plan_origin(accepted, &body)?.ok_or_else(|| invalid("GC2 conditional plan was not opened"))?;
        native.palw_gc2_read_parent_state_v1(tip, plan.accepted_block, &mut |original| {
            if plan_checked.is_some() {
                return Err(invalid("GC2 repeated plan state callback"));
            }
            plan_checked = Some(origin.verify(native, original)?);
            Ok(())
        })
    })?;
    let mut funding_checked = false;
    native.palw_with_gc2_acceptance_v1(context.authorization().accepted_block, limits, &mut |accepted| {
        if funding_checked {
            return Err(invalid("GC2 repeated funding history callback"));
        }
        let loc = context.funding_source(accepted)?;
        let body = actual_body(native, loc.source_block)?;
        native.palw_gc2_read_parent_state_v1(tip, context.authorization().accepted_block, &mut |original| {
            if funding_checked {
                return Err(invalid("GC2 repeated funding state callback"));
            }
            context.verify_funding_origin(native, original, accepted, &body)?;
            funding_checked = true;
            Ok(())
        })
    })?;
    let origin =
        plan_checked.filter(|_| funding_checked).ok_or_else(|| pending("GC2 original funding or plan history unavailable"))?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 original conditional plan is missing"))?;
    let booking = super::super::gc2_dealer_lifecycle::conditional::read(route, context.terms().reservation)?
        .ok_or_else(|| invalid("GC2 original sponsor booking not found"))?;
    if booking.sponsor() != origin.sponsor() {
        return Err(invalid("GC2 retained sponsor differs from its actual signed PLAN3"));
    }
    Ok(origin)
}
