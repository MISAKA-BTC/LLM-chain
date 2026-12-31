//! Native own-candidate publication proof. Ordinary transaction validation and
//! the original signed service-budget covenant are enforced by the caller.
use super::{
    Gc2DealerContext, authentication,
    carrier::Gc2PublicationReference,
    history, invalid, pending,
    record::{self, PublicationRecord, VerifiedGc2DealerStageAcceptanceV1, VerifiedGc2DealerStageV1},
};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    config::params::Params,
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, gc2_panel_v2::prepare_gc2_panel_freeze},
    palw_tb1::{
        publication::{
            PublicationLimits,
            gc2::freeze_consent::{FREEZE_CONSENT_BYTES, FREEZE_CONSENT_TAG, FreezeConsentStatement},
        },
        vss_public::gc2::Gc2VssStage,
    },
    tx::Transaction,
};
use sha3::{Digest, Sha3_512};
use std::io;

pub fn may_contain_gc2_stage(raw: &[u8]) -> bool {
    [
        super::carrier::PREPARATION_TAG,
        super::carrier::CLOSE_TAG,
        super::carrier::CERTIFICATE_TAG,
        FREEZE_CONSENT_TAG,
        b"TB1VSP01",
        b"TB1RDY01",
        b"TB1REL01",
    ]
    .iter()
    .any(|tag| raw.starts_with(tag.as_slice()))
}
fn hint(raw: &[u8]) -> io::Result<Option<(Option<Hash64>, Option<Hash64>, u8)>> {
    if let Some(reference) = Gc2PublicationReference::from_payload(raw)? {
        let kind = match reference {
            Gc2PublicationReference::Preparation { .. } => record::PREPARATION,
            Gc2PublicationReference::Close { .. } => record::CLOSE,
            Gc2PublicationReference::Certificate { .. } => record::CERTIFICATE,
        };
        return Ok(Some((Some(reference.slot()), None, kind)));
    }
    if raw.starts_with(FREEZE_CONSENT_TAG) {
        if raw.len() != FREEZE_CONSENT_BYTES {
            return Err(invalid("invalid GC2 consent carrier extent"));
        }
        let statement: FreezeConsentStatement = borsh::from_slice(&raw[8..858])?;
        statement.validate()?;
        return Ok(Some((None, Some(statement.round), record::CONSENT)));
    }
    let (round, kind) = if raw.starts_with(b"TB1VSP01") && raw.len() > 144 {
        (
            &raw[8..72],
            match raw[144] {
                phase @ 0..=2 => phase,
                _ => return Ok(None),
            },
        )
    } else if raw.starts_with(b"TB1RDY01") && raw.len() == crate::palw_tb1::ready_carrier::READY_PACKET_BYTES {
        (&raw[12..76], 3)
    } else if raw.starts_with(b"TB1REL01") && raw.len() >= 84 && raw[16..20] == 64u32.to_be_bytes() {
        (&raw[20..84], record::BATCH)
    } else {
        return Ok(None);
    };
    Ok(Some((None, Some(Hash64::from_bytes(round.try_into().map_err(|_| invalid("short GC2 round"))?)), kind)))
}
pub(super) fn context_for(
    params: &Params,
    state: &PalwChainStateV2,
    parent: Hash64,
    tx: &Transaction,
) -> io::Result<Option<(Gc2DealerContext, u8)>> {
    let Some((slot, round, kind)) = hint(&tx.payload)? else { return Ok(None) };
    if let Some(slot) = slot {
        let context = state
            .gc2_publication_context(params, parent, slot)?
            .ok_or_else(|| invalid("GC2 reference has no original prospectively funded contract"))?;
        return Ok(Some((context, kind)));
    }
    let slots = state.gc2_publication_slots(params, parent)?;
    let mut found = None;
    for &slot in slots.iter() {
        let Some(context) = state.gc2_publication_context(params, parent, slot)? else { continue };
        if Some(context.grant().round.round_ref()?) == round {
            if found.is_some() {
                return Err(invalid("GC2 round aliases multiple native slots"));
            }
            found = Some((context, kind));
        }
    }
    Ok(found)
}
/// Resolve only a recognized funded conditional stage. The normal relay and
/// candidate owners independently validate its payload, identity and fee.
pub fn conditional_stage_owner(
    params: &Params,
    state: &PalwChainStateV2,
    parent: Hash64,
    tx: &Transaction,
) -> io::Result<Option<(Hash64, u8)>> {
    if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE || !may_contain_gc2_stage(&tx.payload) {
        return Ok(None);
    }
    Ok(context_for(params, state, parent, tx)?.and_then(|(context, kind)| {
        context.event_calendar().then_some((
            context.terms().reservation,
            match kind {
                0..=3 => kind,
                4..=6 => 4,
                7 => 5,
                _ => 6,
            },
        ))
    }))
}
fn row(
    context: &Gc2DealerContext,
    parent: Hash64,
    point: PalwBlockContextV2,
    tx: &Transaction,
    kind: u8,
) -> io::Result<PublicationRecord> {
    let stage = match kind {
        0..=3 => kind,
        4..=6 => 4,
        7 => 5,
        8 => 6,
        _ => return Err(invalid("unsupported GC2 public stage")),
    };
    Ok(PublicationRecord {
        version: 1,
        profile: context.profile().id(),
        slot: context.grant().round.slot,
        reservation: context.terms().reservation,
        event: Hash64::default(),
        point,
        parent,
        transaction: tx.id(),
        marker: Hash64::default(),
        stage,
        kind,
        preparation: Hash64::default(),
        claim: Hash64::default(),
        close: Hash64::default(),
        consent: Hash64::default(),
        batch: Hash64::default(),
        selection: Hash64::default(),
        round: context.grant().round.round_ref()?,
        qualification: Hash64::default(),
        first_share_position: 0,
        seed: [0; 32],
    })
}
fn paid_predecessor(state: &PalwChainStateV2, slot: Hash64, kind: u8) -> io::Result<PublicationRecord> {
    let row = record::milestone(state, slot, kind)?.ok_or_else(|| invalid("GC2 preceding publication is absent"))?;
    if !record::check_paid(state, &row)? {
        return Err(invalid("GC2 preceding publication has not reached ordinary UTXO acceptance"));
    }
    Ok(row)
}
fn copy_close(out: &mut PublicationRecord, close: &PublicationRecord) {
    out.preparation = close.preparation;
    out.claim = close.claim;
    out.close = close.point.block;
    out.selection = close.selection;
    out.qualification = close.qualification;
}

pub fn prepare_candidate_gc2_stage(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    point: &PalwBlockContextV2,
    candidate: &Block,
    require_marker: bool,
) -> io::Result<Option<VerifiedGc2DealerStageV1>> {
    if !params.isolated_gc2_profile_at(point.daa_score).is_some_and(|p| p.manifest().version == 2) {
        return Ok(None);
    }
    if point.block != candidate.hash()
        || point.daa_score != candidate.header.daa_score
        || point.blue_score != candidate.header.blue_score
        || state.last_point().is_none_or(|p| p.block != parent)
        || (require_marker && candidate.header.gc2_extension.security_parent != parent)
        || !candidate.header.direct_parents().contains(&parent)
    {
        return Err(invalid("GC2 candidate differs from its exact native point"));
    }
    let lease = reserve_native_pending_requests_v1(196608).map_err(|why| pending(why.to_string()))?;
    let mut selected = None;
    for tx in candidate.transactions.iter().skip(1) {
        if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE || !may_contain_gc2_stage(&tx.payload) {
            continue;
        }
        if let Some((context, kind)) = context_for(params, state, parent, tx)? {
            if selected.is_some() {
                return Err(invalid("multiple GC2 public services share one native marker"));
            }
            if tx.inputs.is_empty() || !tx.id_is_current() || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
                return Err(invalid("GC2 public service is not an ordinary paid lifecycle transaction"));
            }
            selected = Some((tx, context, kind));
        }
    }
    let Some((tx, context, kind)) = selected else { return Ok(None) };
    authentication::authenticate(params, native, state, &context)?;
    let mut out = row(&context, parent, *point, tx, kind)?;
    if context.plan_authorization().is_some_and(|p| super::super::gc2_dealer_lifecycle::plan2::uses_selected_funding(p.version)) {
        let route = state.kernel_route().ok_or_else(|| invalid("missing selected GC2 slot state"))?;
        if !super::super::gc2_dealer_lifecycle::selected_slots::permits_next(route, out.reservation, usize::from(out.stage))? {
            return Err(invalid("GC2 source does not occupy its original selected-parent stage position"));
        }
    }
    if context.event_calendar() && state.gc2_event_stage_state(out.reservation)?.is_none_or(|cut| cut.next_stage != Some(out.stage))
        || context.event_calendar()
            && !state.gc2_conditional_service_at(out.reservation, point.blue_score, point.daa_score, out.stage)?
    {
        return Err(invalid("GC2 native event predecessor or selected position is unavailable"));
    }
    let window = context.terms().stages[out.stage as usize];
    if !(window.earliest_daa..=window.deadline_daa).contains(&point.daa_score) {
        return Err(invalid("GC2 public service is outside its original signed stage window"));
    }
    let round = &context.grant().round;
    let mut action = None;
    match kind {
        0..=3 => {
            let stage = [Gc2VssStage::Complaint, Gc2VssStage::Reveal, Gc2VssStage::Consistent, Gc2VssStage::Ready][kind as usize];
            let mut public =
                context.read_vss(native, state, parent, stage, history::limits(&context)).map_err(history::native_error)?;
            action =
                public.authenticate_public_carrier(point.daa_score, point.blue_score, &tx.payload).map_err(history::native_error)?;
            let Some(identity) = action else { return Err(invalid("GC2 public service has no authenticated new phase action")) };
            out.marker = Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/PALW/GC2/TB1/public-service/v1")
                    .chain_update(out.profile.as_byte_slice())
                    .chain_update(out.round.as_byte_slice())
                    .chain_update(identity.as_byte_slice())
                    .chain_update(tx.id().as_byte_slice())
                    .finalize()
                    .into(),
            );
        }
        record::PREPARATION => {
            if point.blue_score >= round.close_blue_score {
                return Err(invalid("GC2 preparation leaves no original close position"));
            }
            let public = context
                .read_vss(native, state, parent, Gc2VssStage::Qualified, history::limits(&context))
                .map_err(history::native_error)?;
            let Some((qual, marker)) = public
                .with_qualification(|qualified| Ok((Hash64::from_bytes(qualified.root()), round.preparation_commitment(qualified)?)))
                .map_err(history::native_error)?
            else {
                return Err(invalid("GC2 preparation has no actually accepted qualified quorum"));
            };
            out.qualification = qual;
            out.marker = marker;
            out.preparation = point.block;
        }
        record::CLOSE => {
            let Some(Gc2PublicationReference::Close { claim, preparation, .. }) = Gc2PublicationReference::from_transaction(tx)?
            else {
                return Err(invalid("GC2 close reference is absent"));
            };
            if context.plan_authorization().is_some_and(|p| p.version == super::super::gc2_dealer_lifecycle::plan2::EVENT_VERSION) {
                let route = state.kernel_route().ok_or_else(|| invalid("missing selected Claim reservation"))?;
                if super::super::gc2_dealer_lifecycle::selected_slots::completed_claim(route, out.reservation)? != Some(claim) {
                    return Err(invalid("GC2 close differs from its two accepted Original/G14 positions"));
                }
            }
            let prep = paid_predecessor(state, out.slot, record::PREPARATION)?;
            if prep.point.block != preparation {
                return Err(invalid("GC2 close changes original preparation"));
            }
            history::actual_record_body(native, &context, &prep)?;
            let public = context
                .read_vss(native, state, parent, Gc2VssStage::Qualified, history::limits(&context))
                .map_err(history::native_error)?;
            let Some((selection, qualification, marker)) = public
                .with_qualification(|qualified| {
                    if round.preparation_commitment(qualified)? != prep.marker {
                        return Err(invalid("GC2 preparation changes actual quorum"));
                    }
                    let frozen = prepare_gc2_panel_freeze(params, native, state, point, claim, round, preparation, qualified)?;
                    Ok((
                        frozen.selection().selection_id().map_err(|_| invalid("GC2 selection encoding failed"))?,
                        Hash64::from_bytes(qualified.root()),
                        round.freeze_commitment(qualified, frozen.selection(), frozen.history(), parent)?,
                    ))
                })
                .map_err(history::native_error)?
            else {
                return Err(invalid("GC2 close has no actual qualified quorum"));
            };
            out.selection = selection;
            out.qualification = qualification;
            out.marker = marker;
            out.preparation = preparation;
            out.claim = claim;
            out.close = point.block;
        }
        record::CONSENT => {
            let close = paid_predecessor(state, out.slot, record::CLOSE)?;
            if point.blue_score <= close.point.blue_score || point.daa_score >= round.release_from_daa {
                return Err(invalid("GC2 consent is outside its original post-close window"));
            }
            let marker = history::with_frozen(params, native, state, &context, &close, |frozen, qualified| {
                let statement = FreezeConsentStatement::from_frozen(
                    context.profile(),
                    round,
                    frozen.work(),
                    frozen.subject(),
                    frozen.selection(),
                    frozen.policy(),
                    frozen.history(),
                    close.point.block,
                    close.parent,
                    qualified,
                )?;
                Ok(statement.verify_certificate(&context.grant().holder_keys, &tx.payload)?.packet_commitment())
            })?;
            copy_close(&mut out, &close);
            out.consent = point.block;
            out.marker = marker;
        }
        record::BATCH | record::CERTIFICATE => {
            let close = paid_predecessor(state, out.slot, record::CLOSE)?;
            let consent = paid_predecessor(state, out.slot, record::CONSENT)?;
            copy_close(&mut out, &close);
            out.consent = consent.point.block;
            history::with_publication(params, native, state, parent, out.slot, |publication| {
                let budget = PublicationLimits::for_native_batch(
                    context.policy().stage[5].envelope.max_payload_bytes as usize,
                    publication.qualification(),
                )?;
                if kind == record::BATCH {
                    out.marker = Hash64::from_bytes(publication.candidate_batch_marker(native, parent, candidate, budget)?);
                    out.batch = point.block;
                } else {
                    let batch = paid_predecessor(state, out.slot, record::BATCH)?;
                    history::actual_record_body(native, &context, &batch)?;
                    let expected = Gc2PublicationReference::Certificate {
                        slot: out.slot,
                        close: close.point.block,
                        batch: batch.point.block,
                        consent: consent.point.block,
                    };
                    if Gc2PublicationReference::from_transaction(tx)? != Some(expected) {
                        return Err(invalid("GC2 certificate changes original source locators"));
                    }
                    let (marker, seed) =
                        publication.candidate_certificate_marker(native, parent, batch.point.block, candidate, budget)?;
                    out.marker = Hash64::from_bytes(marker);
                    out.batch = batch.point.block;
                    out.first_share_position = publication.first_share_position();
                    out.seed = *seed.as_bytes();
                    if require_marker {
                        publication.verify_candidate_release(native, parent, batch.point.block, candidate, budget)?;
                    }
                }
                Ok(())
            })?
            .ok_or_else(|| invalid("GC2 public release has no original authenticated consent"))?;
        }
        _ => return Err(invalid("unknown GC2 native public service")),
    }
    out.event = record::event_key(&context, kind, action.as_ref().map_or(&[][..], |value| value.as_byte_slice()))?;
    if record::read_event(state, out.event)?.is_some()
        || kind >= record::PREPARATION && record::milestone(state, out.slot, kind)?.is_some()
    {
        return Err(invalid("GC2 original phase action has already consumed its native unit"));
    }
    out.validate()?;
    if require_marker && crate::palw_tb1::qf1_original_carrier::qf1_marker(candidate) != Some(out.marker.as_bytes()) {
        return Err(invalid("GC2 public candidate does not commit to its native verified action"));
    }
    if let Some(lease) = &lease {
        lease.materialized_v1();
    }
    Ok(Some(VerifiedGc2DealerStageV1 { row: out }))
}

/// The native accepting owner calls this only for the actual accepted entry.
/// Reconstruct the original own-candidate proof before the economic owner may
/// finish its pending payment. The event is not applied again.
pub fn authenticate_gc2_stage_acceptance(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    point: &PalwBlockContextV2,
    source_block: Hash64,
    index: u32,
    transaction: Hash64,
) -> io::Result<Option<VerifiedGc2DealerStageAcceptanceV1>> {
    let Some(current) = state.last_point() else {
        return Err(pending("GC2 accepting parent unavailable"));
    };
    if current.block != parent
        || point.block == crate::blockhash::ORIGIN
        || point.block == parent
        || point.blue_score <= current.blue_score
        || point.daa_score < current.daa_score
    {
        return Err(invalid("GC2 actual accepting point differs from the current native parent"));
    }
    Ok(authenticate_gc2_stage_source(params, native, state, parent, source_block, index, transaction)?
        .map(|publication| VerifiedGc2DealerStageAcceptanceV1 { parent, point: *point, publication }))
}

pub fn authenticate_gc2_stage_source(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    source_block: Hash64,
    index: u32,
    transaction: Hash64,
) -> io::Result<Option<VerifiedGc2DealerStageV1>> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(id) = route.aux.get(&(super::super::qf1_terminal_court::TABLE, record::key(record::BLOCK_PREFIX, source_block))) else {
        return Ok(None);
    };
    let id = Hash64::from_bytes(id.as_slice().try_into().map_err(|_| invalid("GC2 source publication index width differs"))?);
    let original = record::read_event(state, id)?.ok_or_else(|| invalid("GC2 accepted source has no native original event"))?;
    if original.transaction != transaction || original.point.block != source_block {
        return Ok(None);
    }
    if state.last_point().is_none_or(|p| p.block != parent) || !native.palw_gc2_checked_ancestor_v1(source_block, parent)? {
        return Err(invalid("GC2 actual payment leaves the original selected publication"));
    }
    let body = authentication::actual_body(native, source_block)?;
    if body.transactions.get(index as usize).is_none_or(|tx| !tx.id_is_current() || tx.id() != transaction) {
        return Err(invalid("GC2 actual payment index differs from its source transaction"));
    }
    let mut result = None;
    native.palw_gc2_read_parent_state_v1(parent, original.point.block, &mut |source_parent| {
        if result.is_some() {
            return Err(invalid("GC2 source payment callback repeated"));
        }
        let verified = prepare_candidate_gc2_stage(params, native, source_parent, original.parent, &original.point, &body, true)?
            .ok_or_else(|| invalid("GC2 source no longer reconstructs its original publication"))?;
        if verified.row != original {
            return Err(invalid("GC2 source publication changes its original native proof"));
        }
        result = Some(verified);
        Ok(())
    })?;
    result.map(Some).ok_or_else(|| pending("GC2 actual payment source state unavailable"))
}
