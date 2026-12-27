//! Read-only proof of inclusion for the proposed T12 contract. This is not
//! live authorization: the original T12 profile has no such transaction tags.
use super::super::{Incident, ServiceReview, origin, proposal, selected};
use super::*;
use crate::{
    api::ConsensusApi,
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2 as root,
    palw_tb1::{
        common_role::handover::generation::edge_contract::anchor::initial, rebootstrap::RecoveryPurpose, stage_capacity::Allocation,
    },
};

// Read the first selected child, not the numerically next Blue or DAA.
// Never hold the native state-reader lock while asking for another view.
struct Carrier {
    parent: Hash64,
    before: Hash64,
    after: Hash64,
    tx: Transaction,
}

fn carrier(
    native: &dyn ConsensusApi,
    tip: Hash64,
    source: Hash64,
    blue: u64,
    daa: u64,
    id: Hash64,
    full: Hash64,
) -> io::Result<Carrier> {
    if tip == source {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let path = native.get_virtual_chain_from_block(source, Some(1)).map_err(io::Error::other)?;
    let child = initial::accepting_child(source, &path.removed, &path.added)?;
    let header = native.get_header(child).map_err(io::Error::other)?;
    let parent = native.get_selected_parent_hash(source).map_err(io::Error::other)?;
    if [Hash64::default(), source, child].contains(&parent)
        || header.hash != child
        || crate::hashing::header::hash(&header) != child
        || !header.direct_parents().contains(&source)
        || native.get_selected_parent_hash(child).map_err(io::Error::other)? != source
        || (child != tip && !native.is_chain_ancestor_of(child, tip).map_err(io::Error::other)?)
        || header.blue_score <= blue
        || header.daa_score < daa
        || !native.palw_tb1_batch_parent_stable(tip, parent, proposal::anchor(), RecoveryPurpose::Role)?
    {
        return Err(invalid());
    }
    let block = native.get_block(source).map_err(io::Error::other)?;
    crate::palw_tb1::verify_accepted_body(&block, source).map_err(|e| match e {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => invalid(),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(r) => io::Error::other(r.to_string()),
    })?;
    let coinbase = block.transactions.first().filter(|tx| tx.is_coinbase() && tx.id_is_current()).ok_or_else(invalid)?;
    let mut found = block.transactions.iter().enumerate().filter(|(_, t)| t.id() == id);
    let (index, tx) = found.next().ok_or_else(invalid)?;
    if found.next().is_some()
        || !block.header.direct_parents().contains(&parent)
        || block.header.blue_score != blue
        || block.header.daa_score != daa
        || Payment::from_tx(tx)?.full != full
    {
        return Err(invalid());
    }
    let data = native.get_block_acceptance_data(child).map_err(io::Error::other)?;
    initial::check_acceptance(
        &data,
        source,
        index.try_into().map_err(io::Error::other)?,
        id,
        coinbase.id(),
        block.header.accepted_id_merkle_root,
        header.accepted_id_merkle_root,
    )?;
    Ok(Carrier { parent, before: block.header.palw_state_root, after: header.palw_state_root, tx: tx.clone() })
}

fn check_seat(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    draft: &Draft,
    seat: u8,
    r: Receipt,
    packet: &[u8],
) -> io::Result<()> {
    let original = carrier(native, tip, r.block, r.blue, r.daa, r.payment.tx, r.payment.full)?;
    if original.tx.payload.strip_prefix(PART) != Some(packet) || Payment::from_tx(&original.tx)? != r.payment {
        return Err(invalid());
    }
    let key = (TABLE, key(draft.incident, seat));
    initial::at(native, tip, original.parent, |s| {
        let pt = s.last_point().ok_or_else(invalid)?;
        if pt.daa_score < draft.fence
            || pt.daa_score > r.daa
            || pt.blue_score >= r.blue
            || s.kernel_route.as_ref().ok_or_else(invalid)?.aux.contains_key(&key)
            || root(s, params) != original.before
            || selected(params, s)?.is_none()
        {
            return Err(invalid());
        }
        Ok(())
    })?;
    let row = [borsh::to_vec(&r)?.as_slice(), packet].concat();
    initial::at(native, tip, r.block, |s| {
        let pt = s.last_point().ok_or_else(invalid)?;
        if pt.blue_score != r.blue
            || pt.daa_score != r.daa
            || root(s, params) != original.after
            || s.kernel_route.as_ref().ok_or_else(invalid)?.aux.get(&key) != Some(&row)
            || selected(params, s)?.is_none()
        {
            return Err(invalid());
        }
        Ok(())
    })
}

struct Prior {
    incident: Incident,
    refs: [Hash64; 5],
    seats: [(Receipt, Box<[u8]>); 4],
    reservation: Hash64,
}

fn before(
    params: &Params,
    state: &PalwChainStateV2,
    draft: &Draft,
    rule: Hash64,
    at: &PalwBlockContextV2,
    opening: Opening,
    close: &Carrier,
) -> io::Result<Prior> {
    let id = draft.id()?;
    if opening.parent != close.parent
        || root(state, params) != close.before
        || state.tb1_common_service_duty(id).map_err(io::Error::other)?.is_some()
        || state.tb1_stage_reservation(id)?.is_some()
        || state.tb1_cohort_authority(id)?.is_some()
        || state.tb1_common_joint_ready(id)?.is_some()
    {
        return Err(invalid());
    }
    let incident = selected(params, state)?.ok_or_else(invalid)?;
    let set = Enrollment::restore(state, Parts::open(params, state, rule, draft, at)?)?;
    if set.opening(&close.tx)? != opening {
        return Err(invalid());
    }
    let packets = set.parts.packets()?;
    let mut seats = Vec::with_capacity(4);
    for (i, packet) in packets.into_iter().enumerate() {
        if state.tb1_common_duty_keys(id, i as u8)?.is_some() || state.tb1_common_key_point(id, i as u8)?.is_some() {
            return Err(invalid());
        }
        seats.push((set.receipts[i].ok_or_else(invalid)?, Box::<[u8]>::from(packet)));
    }
    let reservation = Allocation::check(
        params,
        state,
        id,
        &draft.terms.plan,
        at.blue_score,
        at.daa_score,
        draft.terms.terms.evidence_until_exclusive,
    )?
    .ok_or_else(invalid)?
    .reservation
    .id();
    Ok(Prior { incident, refs: set.parts.reference()?, seats: seats.try_into().map_err(|_| invalid())?, reservation })
}

/// Verify the five original carriers and the selected state on both sides
/// of their acceptance. Never re-price historical spends from today's UTXOs.
/// A current worker still needs live backing and the separately adopted rules.
pub fn review_selected_start(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    rule: Hash64,
    draft: &Draft,
) -> io::Result<ServiceReview> {
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    proposal::pinned_tip(native, tip, || {
        let id = draft.id()?;
        let (at, opening) = initial::at(native, tip, tip, |s| origin::stored(s, id))?;
        let close = carrier(native, tip, at.block, at.blue_score, at.daa_score, opening.tx, opening.full)?;
        let prior = initial::at(native, tip, close.parent, |s| before(params, s, draft, rule, &at, opening, &close))?;
        for (i, (receipt, packet)) in prior.seats.iter().enumerate() {
            check_seat(native, params, tip, draft, i as u8, *receipt, packet)?;
        }
        let verify = |s: &PalwChainStateV2| {
            let point = s.last_point().ok_or_else(invalid)?;
            if s.tb1_stage_reservation(id)?.ok_or_else(invalid)?.id() != prior.reservation {
                return Err(invalid());
            }
            origin::read(s, params, &prior.incident, draft, &at, prior.refs, opening, point.daa_score)
        };
        initial::at(native, tip, at.block, |s| {
            if s.last_point() != Some(&at) || root(s, params) != close.after || s.tb1_common_joint_ready(id)?.is_some() {
                return Err(invalid());
            }
            verify(s)
        })?;
        let result = initial::at(native, tip, tip, verify)?;
        if native.palw_producer_read_generation_v1() != Some(generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(result)
    })
}

#[cfg(test)]
pub(in crate::palw_state_v2::t12_expired::enrollment) mod tests;
