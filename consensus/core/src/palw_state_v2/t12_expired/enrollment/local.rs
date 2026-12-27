//! Cold reads of a previously committed, root-checked local tip or pruning
//! point. This is not the network snapshot importer or an authorization to
//! sign. No consensus reads under the store lock. The independent history
//! review (including original signatures and selected children) still applies.
use super::super::{incident_at, origin, profile};
use super::*;
use crate::{
    palw_native_resource_v1::{
        NativeChainStateV1, NativeDecodeErrorV1, NativeRetainedV1, reserve_native_wire_v1,
        retain_native_carriage_decode_with_preflight_error_v1, wire::preflight_carriage_route_v1,
    },
    palw_state_v2::PalwStateCarriageV2,
};

type LocalRoute = SavedRoute<false>;

fn decode(bytes: &[u8]) -> io::Result<PalwStateCarriageV2> {
    let mut reader = bytes;
    let carriage = PalwStateCarriageV2::decode_with_route(&mut reader, |r| Ok(LocalRoute::deserialize_reader(r)?.0))?;
    let mut expected = checkpoint::Compare(bytes);
    carriage.serialize(&mut expected)?;
    if !reader.is_empty() || !expected.0.is_empty() {
        return Err(invalid());
    }
    Ok(carriage)
}

// RPC clients opt into the incident grammar only with the exact compiled
// profile. The caller must still verify both roots and the selected point.
pub(crate) fn decode_pinned_rpc(
    params: &Params,
    block: Hash64,
    bytes: &[u8],
) -> io::Result<(PalwStateCarriageV2, Option<crate::palw_native_resource_v1::NativeDemandLeaseV1>)> {
    if params.palw_t12_enrollment.is_none() || !profile(params) {
        return Err(invalid());
    }
    let frame = preflight_carriage_route_v1::<LocalRoute>(bytes, bytes.len() as u64)?;
    let lease = reserve_native_wire_v1(block, &frame).map_err(|_| io::Error::other("T12 RPC restore exceeds native resources"))?;
    Ok((decode(bytes)?, lease))
}

pub(crate) fn check(params: &Params, block: Hash64, state: &PalwChainStateV2) -> io::Result<()> {
    let fence = params.palw_t12_enrollment.as_ref().ok_or_else(invalid)?;
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    let present = route
        .aux
        .range((TABLE, rows::PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(rows::PREFIX))
        .any(|((_, k), _)| rows::incident_key(k));
    if !present {
        return Ok(());
    }
    let point = state.last_point().ok_or_else(invalid)?;
    let draft = &fence.terms().draft;
    let id = fence.id();
    if point.block != block || point.daa_score < draft.terms.valid_from_daa {
        return Err(invalid());
    }
    let incident = incident_at(state, params.genesis.hash, true)?.ok_or_else(invalid)?;
    let closed = route.aux.contains_key(&(TABLE, incident.consumption_key()));
    rows::check(state, draft, closed.then_some(&incident))?;
    // Do not make old state depend on today's unspent funds or on a
    // still-open service window. Check each retained binding against the pin.
    for i in 0..4 {
        let Some(raw) = route.aux.get(&(TABLE, key(draft.incident, i as u8))) else { continue };
        let receipt: Receipt = borsh::from_slice(&raw[..HEADER])?;
        let binding: CommonDutyKeyBinding = borsh::from_slice(&raw[HEADER..HEADER + BODY_LEN])?;
        let seat = draft.terms.seats[i];
        if !(draft.terms.valid_from_daa..draft.enrollment_end).contains(&receipt.daa)
            || receipt.daa > point.daa_score
            || receipt.blue > point.blue_score
            || (receipt.block == block) != (receipt.blue == point.blue_score)
            || (receipt.block == block && receipt.daa != point.daa_score)
            || binding.assignment != id
            || binding.network != incident.network
            || binding.seat as usize != i
            || binding.bond != seat.bond
            || binding.operator != seat.operator
            || binding.successor_key_commitment() != draft.keys[i]
        {
            return Err(invalid());
        }
    }
    if closed {
        let (at, opening) = origin::stored(state, id)?;
        let (_, _, _, refs): (Hash64, Hash64, Hash64, [Hash64; 5]) = borsh::from_slice(
            route.aux.get(&(TABLE, [super::super::proposal::RECORD, id.as_byte_slice()].concat())).ok_or_else(invalid)?,
        )?;
        if refs[0] != id
            || at.daa_score > point.daa_score
            || at.blue_score > point.blue_score
            || draft.check(&incident, draft.rules, &at)? != id
        {
            return Err(invalid());
        }
        bound_packets(state, &incident, draft, opening, refs)?;
        if point.daa_score < draft.terms.terms.service_until_exclusive
            && origin::selected_epoch(state, None)?.is_none_or(|epoch| epoch.assignment != id)
        {
            return Err(invalid());
        }
    } else if state.tb1_cohort_authority(id)?.is_some()
        || state.tb1_common_service_duty(id).map_err(io::Error::other)?.is_some()
        || state.tb1_stage_reservation(id)?.is_some()
        || state.tb1_common_joint_ready(id)?.is_some()
    {
        return Err(invalid());
    }
    Ok(())
}

/// The store supplies the existing root and contract checks in restore.
/// No trial decode and no retry with a wider codec after a refusal.
pub fn restore_local_state<E: std::fmt::Display>(
    params: Option<&Params>,
    block: Hash64,
    canonical: &[u8],
    preflight_error: impl FnOnce(io::Error) -> NativeDecodeErrorV1<E>,
    invalid_data: impl Fn(io::Error) -> E,
    restore: impl FnOnce(PalwStateCarriageV2) -> Result<PalwChainStateV2, E>,
) -> Result<NativeChainStateV1, NativeDecodeErrorV1<E>> {
    let Some(params) = params.filter(|p| p.palw_t12_enrollment.is_some()) else {
        return retain_native_carriage_decode_with_preflight_error_v1(block, canonical, preflight_error, || {
            restore(borsh::from_slice(canonical).map_err(invalid_data)?)
        });
    };
    let fail = |e| NativeDecodeErrorV1::Decode(invalid_data(e));
    if !profile(params) {
        return Err(fail(invalid()));
    }
    let frame = preflight_carriage_route_v1::<LocalRoute>(canonical, canonical.len() as u64).map_err(preflight_error)?;
    let lease = reserve_native_wire_v1(block, &frame).map_err(NativeDecodeErrorV1::Resource)?;
    let state = restore(decode(canonical).map_err(&fail)?).map_err(NativeDecodeErrorV1::Decode)?;
    check(params, block, &state).map_err(fail)?;
    Ok(NativeRetainedV1::from_owner_reserved_v1(state, lease))
}

#[cfg(test)]
pub(super) fn exercise(prior: &Params, configured: &Params, state: &PalwChainStateV2, cut: usize) {
    let PalwConsensusMode::ConsensusV2(bundle) = &configured.palw_consensus_mode else { panic!() };
    let block = state.last_point().unwrap().block;
    let root = state.state_root();
    let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(state)).unwrap();
    let read = |params: &Params, at, expected, bytes: &[u8]| {
        restore_local_state(
            Some(params),
            at,
            bytes,
            NativeDecodeErrorV1::Decode,
            |e| e,
            |carriage| carriage.into_state_v3(&bundle.state, Some(expected), false, None).map_err(io::Error::other),
        )
    };
    let restored = read(configured, block, root, &bytes).unwrap_or_else(|e| panic!("local cut {cut}: {e:?}"));
    assert_eq!(restored.state_root(), root);
    assert_eq!(restored.last_point(), state.last_point());
    assert_eq!(read(prior, block, root, &bytes).is_ok(), cut == 0);
    assert!(read(configured, block, Hash64::default(), &bytes).is_err());
    if cut > 0 {
        assert!(read(configured, Hash64::default(), root, &bytes).is_err());
        assert!(borsh::from_slice::<PalwStateCarriageV2>(&bytes).is_err());
        assert!(crate::palw_native_resource_v1::preflight_native_carriage_v1(&bytes[..], bytes.len() as u64).is_err());
    }
    assert!(read(configured, block, root, &bytes[..bytes.len() - 1]).is_err());
    let mut extended = bytes;
    extended.push(0);
    assert!(read(configured, block, root, &extended).is_err());
}
