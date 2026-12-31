//! Native retained-history reconstruction for prospective GC2 publication.
use super::{
    Gc2DealerContext, authentication,
    carrier::Gc2PublicationReference,
    invalid, pending,
    record::{self, PublicationRecord},
};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    config::params::Params,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{
        PalwChainStateV2,
        gc2_panel_v2::{Gc2PanelFreeze, prepare_gc2_panel_freeze},
    },
    palw_tb1::{
        publication::{
            PublicationLimits,
            gc2::{GateCPublication, VerifiedGateCRelease, freeze_consent::FreezeConsentStatement},
        },
        qualification::Tb1Qualification,
        vss_public::gc2::{Gc2VssHistory, Gc2VssLimits, Gc2VssStage},
    },
};
use std::io;

pub(super) fn native_error(why: NativeDecodeErrorV1<io::Error>) -> io::Error {
    match why {
        NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    }
}
pub(super) fn limits(context: &Gc2DealerContext) -> Gc2VssLimits {
    let limits = context.profile().manifest().history;
    Gc2VssLimits {
        max_blocks: limits.max_parent_reads as usize,
        max_records: limits.max_accepted_transactions as usize,
        acceptance: limits,
    }
}
fn check_paid_history(
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
    row: &PublicationRecord,
) -> io::Result<()> {
    if !record::check_paid(state, row)? {
        return Err(pending("GC2 signed service has no confirmed native payment"));
    }
    let payment = state.gc2_dealer_stage_payment(row.transaction)?.ok_or_else(|| pending("GC2 paid source no longer retained"))?;
    let at = payment.accepted_at();
    if !native.palw_gc2_checked_ancestor_v1(at.block, context.parent())?
        || !native.palw_gc2_checked_ancestor_v1(row.point.block, at.block)?
    {
        return Err(invalid("GC2 payment leaves its exact original service branch"));
    }
    let limits = context.profile().manifest().history;
    let source = authentication::actual_body(native, row.point.block)?;
    let mut checked = false;
    native.palw_with_gc2_acceptance_v1(at.block, limits, &mut |accepted| {
        let loc = super::FundingSource::accepted(accepted, row.transaction, limits)?;
        if checked
            || loc.source_block != row.point.block
            || source
                .transactions
                .get(loc.transaction_index as usize)
                .is_none_or(|tx| !tx.id_is_current() || tx.id() != row.transaction)
        {
            return Err(invalid("GC2 signed service does not match its exact paid transaction locator"));
        }
        checked = true;
        Ok(())
    })?;
    if !checked {
        return Err(pending("GC2 paid service acceptance not available"));
    }
    Ok(())
}
pub(super) fn actual_record_body(native: &dyn ConsensusApi, context: &Gc2DealerContext, row: &PublicationRecord) -> io::Result<Block> {
    if row.profile != context.profile().id()
        || row.slot != context.grant().round.slot
        || row.reservation != context.terms().reservation
        || row.round != context.grant().round.round_ref()?
    {
        return Err(invalid("GC2 publication opening changes original funding scope"));
    }
    let body = authentication::actual_body(native, row.point.block)?;
    if body.header.blue_score != row.point.blue_score
        || body.header.daa_score != row.point.daa_score
        || native.get_selected_parent_hash(row.point.block).map_err(|why| pending(why.to_string()))? != row.parent
        || !native.palw_gc2_checked_ancestor_v1(row.point.block, context.parent())?
        || crate::palw_tb1::qf1_original_carrier::qf1_marker(&body) != Some(row.marker.as_bytes())
    {
        return Err(invalid("GC2 original publication differs from its native block"));
    }
    let mut sources = body.transactions.iter().filter(|tx| tx.id_is_current() && tx.id() == row.transaction);
    let tx = sources.next().ok_or_else(|| invalid("GC2 publication transaction is absent from native body"))?;
    if sources.next().is_some() || tx.inputs.is_empty() || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(invalid("GC2 publication does not have one ordinary paid source"));
    }
    Ok(body)
}
fn source<'a>(body: &'a Block, row: &PublicationRecord) -> io::Result<&'a crate::tx::Transaction> {
    body.transactions.iter().find(|tx| tx.id() == row.transaction).ok_or_else(|| invalid("GC2 exact source transaction disappeared"))
}

pub(super) fn with_frozen<T>(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
    close: &PublicationRecord,
    visit: impl FnOnce(&Gc2PanelFreeze, &Tb1Qualification<'_>) -> io::Result<T>,
) -> io::Result<T> {
    if close.kind != record::CLOSE {
        return Err(invalid("GC2 original close opening has the wrong kind"));
    }
    check_paid_history(native, state, context, close)?;
    let body = actual_record_body(native, context, close)?;
    let expected = Gc2PublicationReference::Close { slot: close.slot, claim: close.claim, preparation: close.preparation };
    if Gc2PublicationReference::from_transaction(source(&body, close)?)? != Some(expected) {
        return Err(invalid("GC2 close source changes its original references"));
    }
    let preparation = record::milestone(state, close.slot, record::PREPARATION)?
        .filter(|row| row.point.block == close.preparation)
        .ok_or_else(|| pending("GC2 original preparation opening unavailable"))?;
    check_paid_history(native, state, context, &preparation)?;
    let prep_body = actual_record_body(native, context, &preparation)?;
    if Gc2PublicationReference::from_transaction(source(&prep_body, &preparation)?)?
        != Some(Gc2PublicationReference::Preparation { slot: close.slot })
    {
        return Err(invalid("GC2 preparation source changes its funded slot"));
    }
    if !native.palw_gc2_checked_ancestor_v1(preparation.point.block, close.parent)? {
        return Err(invalid("GC2 original preparation does not precede the close"));
    }
    let history = context.read_vss(native, state, close.parent, Gc2VssStage::Qualified, limits(context)).map_err(native_error)?;
    history
        .with_qualification(|qualified| {
            let round = &context.grant().round;
            if context.profile().id() != close.profile
                || Hash64::from_bytes(qualified.root()) != close.qualification
                || preparation.qualification != close.qualification
                || round.preparation_commitment(qualified)? != preparation.marker
            {
                return Err(invalid("GC2 retained preparation differs from actual accepted Ready quorum"));
            }
            let mut callback = Some(visit);
            let mut result = None;
            native.palw_gc2_read_parent_state_v1(context.parent(), close.point.block, &mut |parent| {
                if result.is_some() || parent.last_point().is_none_or(|point| point.block != close.parent) {
                    return Err(invalid("GC2 original close state callback differs"));
                }
                let freeze =
                    prepare_gc2_panel_freeze(params, native, parent, &close.point, close.claim, round, close.preparation, qualified)?;
                if freeze.security_parent() != close.parent
                    || freeze.selection().selection_id().map_err(|_| invalid("invalid GC2 frozen selection"))? != close.selection
                    || round.freeze_commitment(qualified, freeze.selection(), freeze.history(), close.parent)? != close.marker
                {
                    return Err(invalid("GC2 close source changes its authenticated Original/G14 selection"));
                }
                result = Some(callback.take().ok_or_else(|| invalid("GC2 frozen callback repeated"))?(&freeze, qualified)?);
                Ok(())
            })?;
            result.ok_or_else(|| pending("GC2 exact original close state unavailable"))
        })
        .map_err(native_error)?
        .ok_or_else(|| invalid("GC2 stored preparation has no real accepted qualified quorum"))
}

pub fn freeze_statement(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    slot: Hash64,
) -> io::Result<Option<FreezeConsentStatement>> {
    let Some(context) = state.gc2_publication_context(params, parent, slot)? else { return Ok(None) };
    authentication::authenticate(params, native, state, &context)?;
    let Some(close) = record::milestone(state, slot, record::CLOSE)? else { return Ok(None) };
    if record::milestone(state, slot, record::CONSENT)?.is_some() {
        return Ok(None);
    }
    if !record::check_paid(state, &close)? {
        return Ok(None);
    }
    let now = state.last_point().ok_or_else(|| pending("GC2 signing point unavailable"))?.daa_score;
    if now >= context.grant().round.release_from_daa {
        return Ok(None);
    }
    with_frozen(params, native, state, &context, &close, |freeze, qualified| {
        let statement = FreezeConsentStatement::from_frozen(
            context.profile(),
            &context.grant().round,
            freeze.work(),
            freeze.subject(),
            freeze.selection(),
            freeze.policy(),
            freeze.history(),
            close.point.block,
            close.parent,
            qualified,
        )?;
        statement.signing_message_at(now)?;
        Ok(Some(statement))
    })
}

pub fn with_publication<T>(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    slot: Hash64,
    visit: impl FnOnce(&GateCPublication<'_>) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let Some(context) = state.gc2_publication_context(params, parent, slot)? else { return Ok(None) };
    authentication::authenticate(params, native, state, &context)?;
    with_authenticated_publication(params, native, state, &context, slot, visit)
}
fn with_authenticated_publication<T>(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
    slot: Hash64,
    visit: impl FnOnce(&GateCPublication<'_>) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let Some(close) = record::milestone(state, slot, record::CLOSE)? else { return Ok(None) };
    let Some(consent) = record::milestone(state, slot, record::CONSENT)? else { return Ok(None) };
    if consent.close != close.point.block
        || consent.selection != close.selection
        || consent.preparation != close.preparation
        || consent.claim != close.claim
    {
        return Err(invalid("GC2 consent changes its original close"));
    }
    if !record::check_paid(state, &close)? || !record::check_paid(state, &consent)? {
        return Ok(None);
    }

    check_paid_history(native, state, &context, &consent)?;
    let consent_body = actual_record_body(native, &context, &consent)?;
    with_frozen(params, native, state, &context, &close, |freeze, qualified| {
        let statement = FreezeConsentStatement::from_frozen(
            context.profile(),
            &context.grant().round,
            freeze.work(),
            freeze.subject(),
            freeze.selection(),
            freeze.policy(),
            freeze.history(),
            close.point.block,
            close.parent,
            qualified,
        )?;
        let verified = statement.verify_certificate(&context.grant().holder_keys, &source(&consent_body, &consent)?.payload)?;
        if verified.packet_commitment() != consent.marker {
            return Err(invalid("GC2 consent marker changes actual signatures"));
        }
        let publication = GateCPublication::observe_funded(
            native,
            context,
            freeze.work(),
            freeze.subject(),
            freeze.selection(),
            freeze.policy(),
            freeze.history(),
            close.point.block,
            qualified,
            consent.point.block,
            &verified,
        )?;
        visit(&publication).map(Some)
    })
}

pub fn authenticate_gc2_native_gate_c_release(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    certificate: Hash64,
) -> io::Result<VerifiedGateCRelease> {
    let parent = state.last_point().ok_or_else(|| pending("GC2 release verification point unavailable"))?.block;
    let opening =
        state.gc2_retained_gate_c_release(certificate)?.ok_or_else(|| pending("GC2 original certificate opening unavailable"))?;
    let context = state
        .gc2_publication_context(params, parent, opening.slot())?
        .ok_or_else(|| pending("GC2 original certificate funding unavailable"))?;
    check_paid_history(native, state, &context, &opening.row)?;
    let body = actual_record_body(native, &context, &opening.row)?;
    let batch =
        record::milestone(state, opening.slot(), record::BATCH)?.ok_or_else(|| pending("GC2 signed batch opening unavailable"))?;
    if batch.point.block != opening.batch() || !record::check_paid(state, &batch)? {
        return Err(invalid("GC2 certificate lost exact paid release batch"));
    }
    check_paid_history(native, state, &context, &batch)?;
    actual_record_body(native, &context, &batch)?;
    let expected = Gc2PublicationReference::Certificate {
        slot: opening.slot(),
        close: opening.close(),
        batch: opening.batch(),
        consent: opening.consent(),
    };
    if Gc2PublicationReference::from_transaction(source(&body, &opening.row)?)? != Some(expected) {
        return Err(invalid("GC2 certificate source changes original publication references"));
    }
    authentication::authenticate_retained_origin(params, native, state, &context)?;
    with_authenticated_publication(params, native, state, &context, opening.slot(), |publication| {
        let budget = PublicationLimits::for_native_batch(
            context.policy().stage[5].envelope.max_payload_bytes as usize,
            publication.qualification(),
        )?;
        let release = publication.read_verified_release(native, parent, opening.batch(), certificate, budget)?;
        opening.check_release(&release)?;
        Ok(release)
    })?
    .ok_or_else(|| pending("GC2 certificate native publication gate unavailable"))
}

/// A worker can reconstruct the complete selected assignment as soon as its
/// independent release certificate was paid. No C1 or panel vote is an input.
pub fn with_paid_gate_c_assignment<T>(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    tip: Hash64,
    slot: Hash64,
    visitor: impl FnOnce(&Gc2PanelFreeze, &crate::palw_gc2::attestation::GateCAssignment<'_>) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let point = state.last_point().ok_or_else(|| pending("GC2 worker tip state unavailable"))?;
    if point.block != tip {
        return Err(pending("GC2 worker selected tip changed"));
    }
    let Some(context) = state.gc2_publication_context(params, tip, slot)? else { return Ok(None) };
    authentication::authenticate(params, native, state, &context)?;
    let round = &context.grant().round;
    if point.daa_score >= round.deadline_exclusive_daa || !context.event_calendar() && point.daa_score < round.release_from_daa {
        return Ok(None);
    }
    let Some(cert) = record::milestone(state, slot, record::CERTIFICATE)? else { return Ok(None) };
    if !record::check_paid(state, &cert)? {
        return Ok(None);
    }
    let release = authenticate_gc2_native_gate_c_release(params, native, state, cert.point.block)?;
    let close = record::milestone(state, slot, record::CLOSE)?.ok_or_else(|| invalid("GC2 paid CERT lost the original close"))?;
    if close.point.block != cert.close || close.claim != cert.claim || close.selection != cert.selection {
        return Err(invalid("GC2 published CERT changes its frozen close or claim"));
    }
    with_frozen(params, native, state, &context, &close, |freeze, _| {
        let selected = freeze.selection();
        if !(selected.replay_from_daa..selected.replay_until_daa_exclusive).contains(&point.daa_score) {
            return Ok(None);
        }
        freeze.with_assignment(&release, |assignment| visitor(freeze, assignment).map(Some))
    })
}

/// Reopen the exact paid CERT and its independent freeze on their checked
/// branch. The visitor cannot substitute a different Original or selection.
pub fn with_certificate_assignment<T>(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    frame: &crate::palw_gc2::certificate::CertificateEnvelope<'_>,
    visit: impl FnOnce(&Gc2PanelFreeze, &crate::palw_gc2::attestation::GateCAssignment<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let parent = state.last_point().ok_or_else(|| pending("GC2 assignment parent unavailable"))?.block;
    let opening = state
        .gc2_retained_gate_c_release(frame.seed_certificate())?
        .ok_or_else(|| pending("GC2 exact paid CERT is not yet available on this branch"))?;
    if opening.claim() != frame.original() || opening.row.selection != frame.frozen_selection() || opening.profile() != frame.profile()
    {
        return Err(invalid("GC2 envelope changes the native CERT or original selection"));
    }
    let release = authenticate_gc2_native_gate_c_release(params, native, state, opening.point().block)?;
    let context =
        state.gc2_publication_context(params, parent, opening.slot())?.ok_or_else(|| pending("GC2 original funding unavailable"))?;
    let close = record::milestone(state, opening.slot(), record::CLOSE)?.ok_or_else(|| invalid("GC2 CERT lost the original close"))?;
    if close.point.block != opening.close() {
        return Err(invalid("GC2 certificate changes original close"));
    }
    with_frozen(params, native, state, &context, &close, |freeze, _| {
        freeze.with_assignment(&release, |assignment| visit(freeze, assignment))
    })
}

/// Construct worker references from the selected native ledger. Choosing among
/// eligible Originals is local producer policy; every literal candidate repeats
/// the complete independent draw and original approval verification.
pub fn reference_payload(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    slot: Hash64,
    action: super::Gc2PublicationAction,
) -> io::Result<Option<Vec<u8>>> {
    use super::Gc2PublicationAction as Action;
    let Some(context) = state.gc2_publication_context(params, parent, slot)? else { return Ok(None) };
    authentication::authenticate(params, native, state, &context)?;
    let point = state.last_point().ok_or_else(|| pending("GC2 worker selected state unavailable"))?;
    let kind = match action {
        Action::Preparation => record::PREPARATION,
        Action::Close => record::CLOSE,
        Action::Certificate => record::CERTIFICATE,
    };
    if record::milestone(state, slot, kind)?.is_some() {
        return Ok(None);
    }
    let round = &context.grant().round;
    let window = context.terms().stages[if kind == record::CERTIFICATE { 6 } else { 4 }];
    let stage = if kind == record::CERTIFICATE { 6 } else { 4 };
    if context.event_calendar()
        && state.gc2_event_stage_state(context.terms().reservation)?.is_none_or(|e| e.next_stage != Some(stage))
    {
        return Ok(None);
    }
    if point.daa_score > window.deadline_daa || point.daa_score < window.earliest_daa {
        return Ok(None);
    }
    let reference = match action {
        Action::Preparation => {
            if point.blue_score.checked_add(1).is_none_or(|blue| blue >= round.close_blue_score)
                || (!context.event_calendar() && point.daa_score <= context.terms().stages[3].deadline_daa)
            {
                return Ok(None);
            }
            let history = context.read_vss(native, state, parent, Gc2VssStage::Qualified, limits(&context)).map_err(native_error)?;
            if history.with_qualification(|quorum| round.preparation_commitment(quorum)).map_err(native_error)?.is_none() {
                return Ok(None);
            }
            Gc2PublicationReference::Preparation { slot }
        }
        Action::Close => {
            if point
                .blue_score
                .checked_add(1)
                .is_none_or(|next| round.freeze_position_for_contract(point.daa_score, next, context.event_calendar()).is_err())
            {
                return Ok(None);
            }
            let Some(prep) = record::milestone(state, slot, record::PREPARATION)? else { return Ok(None) };
            if !record::check_paid(state, &prep)? {
                return Ok(None);
            }
            check_paid_history(native, state, &context, &prep)?;
            let route = state.kernel_route.as_ref().ok_or_else(|| pending("GC2 original registry not available"))?;
            let matches = |claim| -> io::Result<bool> {
                let Some(source) = state.gc2_original_source(claim)? else {
                    return Err(invalid("GC2 selected Original lost its source"));
                };
                if source.work.registration_slot_key != slot || source.deadline < round.deadline_exclusive_daa {
                    return Ok(false);
                }
                source.check_manifest(context.profile().manifest())?;
                round.check_protocol_scope(context.profile(), &source.work)?;
                let receipt =
                    state.gc2_selected_original_receipt(claim)?.ok_or_else(|| invalid("GC2 selected Original lost its G14"))?;
                if source.original_block != receipt.original_block
                    || !native.palw_gc2_checked_ancestor_v1(receipt.original_block, receipt.g14_block)?
                    || !native.palw_gc2_checked_ancestor_v1(receipt.g14_block, parent)?
                {
                    return Err(invalid("GC2 worker Original differs from selected G14 branch"));
                }
                Ok(true)
            };
            let claim = if context
                .plan_authorization()
                .is_some_and(|p| p.version == super::super::gc2_dealer_lifecycle::plan2::EVENT_VERSION)
            {
                let Some(claim) =
                    super::super::gc2_dealer_lifecycle::selected_slots::completed_claim(route, context.terms().reservation)?
                else {
                    return Ok(None);
                };
                if !matches(claim)? {
                    return Err(invalid("GC2 reserved Claim no longer matches its original signed slot"));
                }
                claim
            } else {
                let prefix = super::super::gc2_original_receipt::PREFIX;
                let table = super::super::qf1_terminal_court::TABLE;
                let mut chosen = None;
                let cap = context.profile().manifest().history.max_parent_reads as usize;
                for (i, ((_, key), _)) in route
                    .aux
                    .range((table, prefix.to_vec())..)
                    .take_while(|((t, k), _)| *t == table && k.starts_with(prefix))
                    .enumerate()
                {
                    if i >= cap {
                        return Err(pending("GC2 worker selected Original search reached its bounded read budget"));
                    }
                    let claim =
                        Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| invalid("invalid GC2 Original registry key"))?);
                    if matches(claim)? {
                        chosen = Some(claim);
                        break;
                    }
                }
                let Some(claim) = chosen else {
                    return Ok(None);
                };
                claim
            };
            Gc2PublicationReference::Close { slot, claim, preparation: prep.point.block }
        }
        Action::Certificate => {
            if point.daa_score >= round.deadline_exclusive_daa || !context.event_calendar() && point.daa_score < round.release_from_daa
            {
                return Ok(None);
            }
            let Some(batch) = record::milestone(state, slot, record::BATCH)? else { return Ok(None) };
            if !record::check_paid(state, &batch)? {
                return Ok(None);
            }
            check_paid_history(native, state, &context, &batch)?;
            let body = actual_record_body(native, &context, &batch)?;
            let ready = with_publication(params, native, state, parent, slot, |publication| {
                let limit = PublicationLimits::for_native_batch(
                    context.policy().stage[5].envelope.max_payload_bytes as usize,
                    publication.qualification(),
                )?;
                let marker = publication.candidate_batch_marker(native, batch.parent, &body, limit)?;
                if marker != batch.marker.as_bytes() {
                    return Err(invalid("GC2 paid reconstruction changed its original signatures"));
                }
                Ok(())
            })?;
            if ready.is_none() {
                return Ok(None);
            }
            Gc2PublicationReference::Certificate { slot, close: batch.close, batch: batch.point.block, consent: batch.consent }
        }
    };
    Ok(Some(reference.encode()))
}
