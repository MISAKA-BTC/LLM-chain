//! Read-only Job checks. A Ready cut permits a consent request, never an
//! assumption of acceptance. Resume through the exact original offer receipt.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    header::Header,
    palw_fast_final600::{
        ConsensusTimeMs,
        cycle::{CycleLeaseV1, CyclePlanV1},
        offer::JobOfferV1,
    },
    palw_state_v2::{
        PalwBlockContextV2,
        fast_jobs::JobPhaseV1,
        fast_vss::{CycleReadyReceiptV1, PhaseCutV1, cycle_id},
        gc2_protocol_profile::MinimalContract,
    },
    palw_tb1::fast_cycle_vss::QualifiedRoundV1,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi, market_position::PositionPublication};
use kaspa_wrpc_client::KaspaRpcClient;
use serde_json::{Value, json};
use std::io;

mod classes;
pub use classes::class_candidates;
mod court_v3;
mod duty;
mod economics;
pub mod provider;
pub use court_v3::{court_failure_display_v3, court_storage_page_v3, court_storage_with_funding_v3, selected_court_storage_v3, selected_court_v3, selected_court_with_payments_v3};
pub use duty::{selected_court_clock, selected_duty};

const VIEW: &str = "minimal-resident-cycle-v1";

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn field<T: std::str::FromStr + ToString>(v: &Value) -> io::Result<T> {
    let raw = v.as_str().ok_or_else(|| bad("missing resident Job field"))?;
    raw.parse::<T>().ok().filter(|n| n.to_string() == raw).ok_or_else(|| bad("noncanonical resident Job field"))
}
fn nonzero(v: &Value) -> io::Result<Hash64> {
    let h = field(v)?;
    if h == Hash64::default() {
        return Err(bad("empty resident Job reference"));
    }
    Ok(h)
}

fn phase(v: &Value) -> io::Result<PhaseCutV1> {
    Ok(PhaseCutV1 {
        block: nonzero(&v["block"])?,
        blue_score: field(&v["blue"])?,
        daa_score: field(&v["daa"])?,
        clock_ms: field(&v["clockMs"])?,
    })
}
fn lease_opening(hex: &Value) -> io::Result<CycleLeaseV1> {
    let encoded = hex
        .as_str()
        .filter(|s| s.len() == 2 * CycleLeaseV1::WIRE_BYTES)
        .ok_or_else(|| bad("missing fixed-size cycle lease opening"))?;
    let digit = |c: u8| match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        _ => Err(bad("noncanonical cycle lease hex")),
    };
    let mut raw = [0; CycleLeaseV1::WIRE_BYTES];
    for (byte, pair) in raw.iter_mut().zip(encoded.as_bytes().chunks_exact(2)) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    let lease: CycleLeaseV1 = borsh::from_slice(&raw)?;
    if !lease.resident() || borsh::to_vec(&lease)?.as_slice() != raw {
        return Err(bad("noncanonical or pre-resident lease"));
    }
    Ok(lease)
}

fn no_later_than(a: PhaseCutV1, b: PhaseCutV1) -> bool {
    a == b || (a.block != b.block && a.blue_score < b.blue_score && a.daa_score <= b.daa_score && a.clock_ms <= b.clock_ms)
}

fn history(state: &Value, bounds: [u64; 6], accepted: PhaseCutV1, tip: PhaseCutV1) -> io::Result<()> {
    let init = phase(&state["preparation"]["initialized"])?;
    if init.daa_score < field::<u64>(&state["lease"]["acceptedDaa"])?
        || init.clock_ms < field::<u64>(&state["lease"]["acceptedClockMs"])?
        || !(bounds[0]..=bounds[1]).contains(&init.clock_ms)
        || !no_later_than(init, tip)
        || accepted.clock_ms <= bounds[5]
        || !no_later_than(accepted, tip)
    {
        return Err(bad("Ready history differs from selected duty or clock"));
    }
    let mut previous = init;
    for (index, end) in bounds[1..].iter().enumerate() {
        let cut = phase(&state["preparation"]["cuts"][index])?;
        if !no_later_than(previous, cut) || cut.clock_ms > *end || !no_later_than(cut, accepted) {
            return Err(bad("nonmonotonic resident preparation cut"));
        }
        previous = cut;
    }
    Ok(())
}

fn ready(state: &Value, lease: Hash64, sequence: u64) -> io::Result<CycleReadyReceiptV1> {
    let preparation = &state["preparation"];
    if preparation["version"] != CyclePlanV1::INDEPENDENT
        || preparation.get("reclaimedAt") != Some(&Value::Null)
        || preparation["cuts"].as_array().is_none_or(|cuts| cuts.len() != 5)
    {
        return Err(bad("independent cycle preparation is absent or reclaimed"));
    }
    let cut = phase(&preparation["cuts"][4])?;
    let v = &state["ready"];
    let accepted = phase(&v["accepted"])?;
    let rounds = v["rounds"].as_array().filter(|r| r.len() == 2).ok_or_else(|| bad("both Ready rounds are required"))?;
    let qualified = |q: &Value| -> io::Result<QualifiedRoundV1> {
        let row = QualifiedRoundV1 {
            round: nonzero(&q["round"])?,
            ready_cut: nonzero(&q["readyCut"])?,
            ready_blue: cut.blue_score,
            qual_root: nonzero(&q["qualificationRoot"])?,
            roster_root: nonzero(&q["rosterRoot"])?,
            dealer_mask: q["dealerMask"].as_u64().and_then(|i| i.try_into().ok()).ok_or_else(|| bad("invalid Ready mask"))?,
        };
        row.validate()?;
        if row.ready_cut != cut.block {
            return Err(bad("wrong Ready cut"));
        }
        Ok(row)
    };
    let receipt =
        CycleReadyReceiptV1 { lease, cycle_sequence: sequence, accepted, rounds: [qualified(&rounds[0])?, qualified(&rounds[1])?] };
    if cut.block == accepted.block
        || cut.blue_score >= accepted.blue_score
        || cut.daa_score > accepted.daa_score
        || cut.clock_ms >= accepted.clock_ms
        || receipt.rounds[0].round == receipt.rounds[1].round
        || receipt.id() != nonzero(&v["id"])?
    {
        return Err(bad("Ready does not bind the two original rounds, cut, lease and sequence"));
    }
    Ok(receipt)
}

fn free_cycle(state: &Value) -> io::Result<()> {
    if state["offersComplete"] != true
        || ["offers", "profileOffers"].iter().any(|k| state[*k].as_array().is_none_or(|a| !a.is_empty()))
        || ["queue", "exec"].iter().any(|k| state.get(*k) != Some(&Value::Null))
        || state["lease"]["closed"] != false
    {
        return Err(bad("resident cycle closed, already occupied or incompletely observed"));
    }
    Ok(())
}

async fn selected_header(client: &(impl RpcApi + ?Sized), tip: Hash64) -> io::Result<Header> {
    let block = client.get_block(tip, false).await.map_err(|e| io::Error::other(e.to_string()))?;
    let header = Header::try_from(&block.header).map_err(|e| io::Error::other(e.to_string()))?;
    if block.header.hash != tip || kaspa_consensus_core::hashing::header::hash(&header) != tip
        || block.verbose_data.as_ref().is_none_or(|v| v.hash != tip || !v.is_chain_block
            || (header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION
                && header.gc2_extension.security_parent != v.selected_parent_hash))
    {
        return Err(bad("resident Job observation left the selected branch"));
    }
    Ok(header)
}

// A Ready receipt may predate the transfer of service. Never use the
// certificate as evidence that the successor already accepts Jobs.
fn certified_role(state: &Value, original: &CycleLeaseV1) -> io::Result<Hash64> {
    let role = &state["currentRole"];
    let activation = nonzero(&role["activatedAt"])?;
    if state["certifiedSuccessorActive"] != true
        || nonzero(&role["certificateBlock"])? != original.source_anchor
        || nonzero(&role["assignment"])? != original.role_assignment
        || field::<u64>(&role["epoch"])? != original.role_epoch
        || role["operationalKeyCommitments"] != json!(original.operational_keys)
        || original.source_anchor == activation
    {
        return Err(bad("successor has not activated with the original certified duty"));
    }
    nonzero(&role["authority"])?;
    Ok(activation)
}

// Keep a worker's retry policy separate from a malformed observation.
// A read-only reconnect must never grant a new signature.
fn publication_error(err: kaspa_rpc_core::error::RpcError) -> io::Error {
    use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcError};
    // Pre-diagnostic nodes used this exact message on the same read-only
    // route. Never classify arbitrary RPC or transaction failures as busy.
    const OLD_BUSY: &str = "resident native observation is busy; retry without changing the chain";
    let kind = match &err {
        RpcError::Diagnostic(d) if d.code == DiagnosticCode::RouteIsFull
            && d.retry == RetryClass::AfterRecovery => io::ErrorKind::WouldBlock,
        RpcError::General(s) if s == OLD_BUSY => io::ErrorKind::WouldBlock,
        RpcError::RpcSubsystem(s) if s.strip_prefix("RPC Server (remote error) -> ") == Some(OLD_BUSY) => io::ErrorKind::WouldBlock,
        RpcError::Diagnostic(d) if d.code == DiagnosticCode::NativeUnavailable
            && d.retry == RetryClass::AfterStateChange => io::ErrorKind::WouldBlock,
        _ if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&err) => io::ErrorKind::NotConnected,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, err.to_string())
}

/// The lightweight publication is independent of book activation. It
/// brackets mutable reads. A historical committed parent is not a live tip.
pub async fn live_publication(
    client: &(impl RpcApi + ?Sized), params: &Params, tip: Hash64,
) -> io::Result<PositionPublication> {
    let sample = PositionPublication::read(client, params.net, params.genesis.hash, tip)
        .await.map_err(publication_error)?;
    if !sample.matches_params(params) || (requires_epoch(params) && sample.import_epoch().is_none()) {
        return Err(bad("resident observation differs from the configured Job publication"));
    }
    Ok(sample)
}

fn requires_epoch(params: &Params) -> bool {
    params.mainnet_paid_tb1_profile().is_some() ||
        params.palw_dns_retirement.as_ref().is_some_and(|f| f.activation != kaspa_consensus_core::config::params::ForkActivation::never())
}

/// Augment the native unsigned-offer preflight for a resident assignment.
/// Query exactly the offered sequence. Never walk forward to another Ready pair.
pub async fn intake(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    offer: &JobOfferV1,
    parent: &PalwBlockContextV2,
    candidate_daa: u64,
) -> io::Result<Value> {
    let tip = offer.source_anchor;
    let lease = offer.lease;
    let sequence = offer.cycle_sequence;
    if !params.resident_service_v3_active_at(candidate_daa) {
        return Err(bad("resident Job intake inactive"));
    }
    let profile = params.palw_fast_final600_at(candidate_daa).ok_or_else(|| bad("missing Job profile"))?;
    offer.validate(&profile)?;
    let schedule = params.palw_exec_schedule.ok_or_else(|| bad("missing Job schedule"))?;
    if !matches!(schedule.rate_clock,NativeRateClockPolicy::SelectedPrefixMonotonicV2{origin_ms} if origin_ms==profile.origin_ms)
        || Params::fast_final600_schedule_id(&schedule) != profile.carrier_policy
    {
        return Err(bad("resident Job clock differs from the carrier profile"));
    }
    let publication = live_publication(client, params, tip).await?;
    let reply = client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key: format!("{tip}/{lease}/{sequence}") })
        .await
        .map_err(|e| io::Error::other(e.to_string()))?;
    if !reply.available || !reply.found || reply.view_json.len() > 8 << 20 {
        return Err(bad("resident cycle not available"));
    }
    let v: Value = serde_json::from_str(&reply.view_json)?;
    let header = selected_header(client, tip).await?;
    let contract = params
        .isolated_gc2_profile_at(header.daa_score)
        .and_then(|p| MinimalContract::at(p, header.daa_score))
        .ok_or_else(|| bad("missing active Minimal contract"))?;
    let activation = contract.id()?;
    if v["version"] != 1
        || v["kind"] != VIEW
        || v["found"] != true
        || v["readOnly"] != true
        || nonzero(&v["selectedBlock"])? != tip
        || nonzero(&v["genesis"])? != params.genesis.hash
        || v["consensusParamsId"] != params.consensus_params_id().to_string()
        || v["consensusScheduleId"] != params.consensus_schedule_id().to_string()
        || nonzero(&v["configuredMinimalActivation"])? != activation
        || nonzero(&v["nativeMinimalActivation"])? != activation
        || contract.profile != profile
        || contract.schedule != schedule
        || parent.block != tip
        || parent.daa_score != header.daa_score
        || parent.blue_score != header.blue_score
        || header.daa_score != reply.now_daa
        || candidate_daa < header.daa_score
        || field::<u64>(&v["selectedDaa"])? != header.daa_score
        || field::<u64>(&v["selectedBlue"])? != header.blue_score
        || field::<u64>(&v["acceptedTimestampMs"])? != header.timestamp
    {
        return Err(bad("resident Job chain, activation or selected header differs"));
    }
    let import = v.get("importEpoch").filter(|v|!v.is_null()).map(field::<u64>).transpose()?;
    let cursor = field::<u64>(&v["rateClockElapsedMs"])?;
    let absolute = |n| profile.origin_ms.checked_add(n).ok_or_else(|| bad("resident clock overflow"));
    let previous = absolute(cursor)?;
    let clock = ConsensusTimeMs(absolute(
        schedule.rate_clock.fold_elapsed_ms(Some(cursor), header.timestamp).ok_or_else(|| bad("resident clock before origin"))?,
    )?);
    let state = &v["state"];
    let duty = &state["lease"];
    let start = profile.cycle_start(sequence).map_err(bad)?;
    let original = lease_opening(&state["canonicalLeaseHex"])?;
    original.validate(&profile).map_err(bad)?;
    if !params.admits_new_cycle_version(original.version, candidate_daa)
        || duty["leaseVersion"] != original.version || original.id() != lease {
        return Err(bad("resident lease or candidate version differs from the offer"));
    }
    if original.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
        let activation = certified_role(state, &original)?;
        let certificate = selected_header(client, original.source_anchor).await?;
        let start = selected_header(client, activation).await?;
        if !params.certified_successor_v4_active_at(certificate.daa_score)
            || certificate.blue_score >= start.blue_score || certificate.daa_score > start.daa_score
            || start.blue_score > header.blue_score || start.daa_score > header.daa_score
            || (start.blue_score == header.blue_score && activation != tip) {
            return Err(bad("successor certificate and activation are outside the selected Job history"));
        }
    }
    let refs = CyclePlanV1::independent(&original, sequence).and_then(|plan| plan.round_refs(&original, &profile)).map_err(bad)?;
    let cut = original.intake_cut(&profile, sequence).map_err(bad)?;
    if candidate_daa >= original.original_service_until_exclusive_daa
        || original.role_epoch != field::<u64>(&duty["roleEpoch"])?
        || original.role_assignment != nonzero(&duty["roleAssignment"])?
        || original.source_anchor != nonzero(&duty["sourceAnchor"])?
        || original.first_sequence != field::<u64>(&duty["firstSequence"])?
        || original.end_sequence_exclusive != field::<u64>(&duty["endSequenceExclusive"])?
    {
        return Err(bad("resident lease, generation or service horizon changed"));
    }
    if previous != field::<u64>(&v["rateClockAbsoluteMs"])?
        || sequence != CycleLeaseV1::intake_sequence_for(original.version, &profile, clock).map_err(bad)?
        || sequence != field::<u64>(&state["sequence"])?
        || cycle_id(lease, sequence) != nonzero(&state["cycle"])?
        || nonzero(&duty["id"])? != lease
        || nonzero(&duty["profile"])? != profile.id()
        || start != field::<u64>(&state["cycleStartMs"])?
        || cut != field::<u64>(&state["intakeCutMs"])?
        || clock.0 >= cut
    {
        return Err(bad("Job is not in its first eligible resident intake window"));
    }
    free_cycle(state)?;
    let r = ready(state, lease, sequence)?;
    let point = PhaseCutV1 { block: tip, blue_score: header.blue_score, daa_score: header.daa_score, clock_ms: previous };
    history(state, original.phases.absolute(start).map_err(bad)?, r.accepted, point)?;
    let after = live_publication(client, params, tip).await?;
    publication.check_again(&after, header.daa_score, candidate_daa).map_err(|e| io::Error::other(e.to_string()))?;
    if import != publication.import_epoch()
        || r.rounds.map(|q| q.round) != refs.map(|reference| reference.id())
        || !(offer.job.earliest_open_daa..=offer.job.latest_open_daa).contains(&r.accepted.daa_score)
        || client.get_sink().await.map_err(|e| io::Error::other(e.to_string()))?.sink != tip
    {
        return Err(bad("resident Ready outside original Job window or selected parent changed"));
    }
    Ok(json!({"selectedBlock":tip,"selectedDaa":header.daa_score.to_string(),
        "nativePostStateRoot":nonzero(&v["nativePostStateRoot"])?,"importEpoch":import.map(|v|v.to_string()),
        "virtualGeneration":publication.virtual_generation().map(|n|n.to_string()),
        "lease":lease,"leaseVersion":original.version,"roleAssignment":original.role_assignment,"roleEpoch":original.role_epoch.to_string(),
        "sequence":sequence.to_string(),"cycle":cycle_id(lease,sequence),"ready":r.id(),"rounds":r.rounds.map(|q|q.round),
        "inclusionClockMs":clock.0.to_string(),"intakeCutMs":cut.to_string(),"candidateDaa":candidate_daa.to_string()}))
}

/// A completed import can replace a local view at an identical tip.
pub async fn checked_import(client: &KaspaRpcClient, params: &Params) -> io::Result<Option<u64>> {
    let info = client.get_server_info().await.map_err(|e|io::Error::other(e.to_string()))?;
    let status = client.get_palw_node_status().await.map_err(|e|io::Error::other(e.to_string()))?;
    if !info.is_synced || info.network_id != params.net || status.genesis_hash != params.genesis.hash.to_string()
        || status.consensus_params_id != params.consensus_params_id().to_string()
        || status.consensus_schedule_id != params.consensus_schedule_id().to_string()
        || (status.import_session_available && (!status.pruning_import_stable || !status.import_session_point.is_empty()
            || !matches!(status.import_session_phase.as_str(),"idle" | "legacy-stable")))
        || (!status.import_session_available && requires_epoch(params))
    {
        return Err(bad("waiting for the configured synchronized Job ledger"));
    }
    kaspa_rpc_core::gc2_protection::read(client, params.net, &status, None).await.map_err(publication_error)?;
    Ok(status.import_session_available.then_some(status.import_session_epoch))
}

fn pending_phase(phase: &JobPhaseV1, claim: Option<Hash64>, original_fee_released: bool) -> Option<(&'static str, &'static str)> {
    match phase {
        JobPhaseV1::Queued => Some(("job-queued", "observe-original-cycle-exec")),
        JobPhaseV1::Unexecuted { .. } => Some(("job-unexecuted", "reconcile-original-reservation-and-fees")),
        // The selected sweep releases an unpaid input only after this
        // offer's signed Original window. A reorg may restore that hold.
        JobPhaseV1::ExecBound { .. } if claim.is_none() && original_fee_released => {
            Some(("original-fee-released", "reconcile-original-reservation-and-fees"))
        }
        JobPhaseV1::ExecBound { .. } if claim.is_none() => Some(("original-unobserved", "observe-original-at-bound-exec-slot")),
        JobPhaseV1::ExecBound { .. } => None,
    }
}

// Reading an immutable ancestor needs its committing header, not the
// generation of today's tip. If this exact block is live at both ends, its
// publication must be unchanged. A formerly historical child becoming the
// live tip requires a fresh read before exposing that new selection.
fn stable_job_cut<T: PartialEq>(before: Option<&T>, after: Option<&T>) -> bool {
    after.is_none() || before == after
}

async fn current_job_cut(
    client: &KaspaRpcClient, params: &Params, block: Hash64, import: Option<u64>,
) -> io::Result<Option<PositionPublication>> {
    if client.get_sink().await.map_err(|e| io::Error::other(e.to_string()))?.sink != block {
        return Ok(None);
    }
    let publication = live_publication(client, params, block).await;
    // Concurrent advancement is fine only if the caller independently
    // rechecks the historical child on the selected chain.
    if client.get_sink().await.map_err(|e| io::Error::other(e.to_string()))?.sink != block {
        return Ok(None);
    }
    let publication = publication?;
    if publication.import_epoch() != import { return Err(bad("resident Job import changed during publication read")); }
    Ok(Some(publication))
}

/// Inspect the parent state committed by a selected block. A missing receipt
/// (including a reorg) cannot authorize reassignment or a second signature.
/// Look up the original duty by ID even after the active committee has rotated.
pub async fn accepted(client: &KaspaRpcClient, params: &Params, block: Hash64, offer: &JobOfferV1) -> io::Result<Value> {
    let session = client.begin_observation(&format!("job/{}",offer.id())).ok_or_else(||bad("resident read limit reached"))?;
    let import = checked_import(client, params).await?;
    let before = current_job_cut(client, params, block, import).await?;
    let view = crate::state_carriage_rpc::fetch_state_carriage_v1(client, params, block).await.map_err(io::Error::other)?;
    let result = accepted_in_carriage(&view, block, offer, import)?;
    // The selected tip may have advanced during the paged read. Recheck the
    // pinned child on the selected chain instead of requiring a stationary tip.
    let after = current_job_cut(client, params, block, import).await?;
    let header = selected_header(client, block).await?;
    if !stable_job_cut(before.as_ref(), after.as_ref())
        || after.as_ref().and_then(|cut| cut.selected_daa()).is_some_and(|daa| daa != header.daa_score)
        || checked_import(client, params).await? != import || header.palw_state_root != view.committed_root
        || !client.same_read_session(&session) {
        return Err(bad("resident Job connection, import or committing header changed"));
    }
    Ok(result)
}

/// Project the same receipt for a batch already using this verified op-243
/// parent. The caller pins the child and import, then rechecks the selected
/// header, publication and read session after completing the entire batch.
/// No observed phase can confer a new signing or submission grant.
pub fn accepted_in_carriage(
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    block: Hash64, offer: &JobOfferV1, import: Option<u64>,
) -> io::Result<Value> {
    let state = &view.state;
    let row = state
        .fast_cycle_offer(offer.id())?
        .ok_or_else(|| bad("no exact accepted offer at the committed parent; assignment unknown, do not redraw"))?;
    let duty = state.fast_cycle_lease(offer.lease)?.ok_or_else(|| bad("original Job duty missing"))?;
    offer.validate(&duty.profile)?;
    let sequence = offer.cycle_sequence;
    if row.offer != *offer
        || duty.id() != offer.lease
        || offer.version != 2
        || row.accepted.daa_score > view.parent_daa
        || !state.fast_job_window_at_acceptance(&duty, &row)?
    {
        return Err(bad("Job receipt differs from the accepted original terms"));
    }
    let ready = state.fast_vss_ready(offer.lease, sequence)?;
    if duty.lease.independent()
        && state.fast_cycle_profile_occupancy(
            &duty.profile,
            sequence,
            usize::try_from(duty.profile.max_jobs_per_cycle).map_err(|_| bad("Job profile capacity overflow"))?,
        )? != [(offer.id(), offer.lease)]
    {
        return Err(bad("independent Job no longer owns its exact profile cycle"));
    }
    if duty.lease.independent()
        && ready.is_none_or(|r| {
            (duty.lease.resident() && r.accepted.block == row.accepted.block)
                || !(offer.job.earliest_open_daa..=offer.job.latest_open_daa).contains(&r.accepted.daa_score)
        })
    {
        return Err(bad("accepted Job lost its original Ready"));
    }
    let mut duty_progress = None;
    let mut selected_claim = None;
    let phase = match row.phase {
        JobPhaseV1::Queued => json!({"kind":"queued"}),
        JobPhaseV1::Unexecuted { block, clock_ms } => json!({"kind":"unexecuted","block":block,"clockMs":clock_ms.to_string()}),
        JobPhaseV1::ExecBound { close, slot, reservation } => {
            let (claim, final_id) = if let Some((claim, _)) = state.qf1_original_for_slot(close, slot)? {
                if state.minimal_review_original_offer(claim)?.as_ref() != Some(&row) {
                    return Err(bad("Original differs from this exact EXEC assignment"));
                }
                selected_claim = Some(claim);
                duty_progress = selected_duty(state,claim,close,slot,reservation)?;
                (Some(claim), state.minimal_native_final_receipt(claim)?.map(|r| r.id()))
            } else {
                (None, None)
            };
            json!({"kind":"exec-bound","close":close,"slot":slot.to_string(),"reservation":reservation,"claim":claim,"historicalFinal":final_id})
        }
    };
    let economics = match &offer.job.economics {
        Some(signed) if state.natural_target_snapshot(signed.target_snapshot)?.is_some() => {
            let verified = state.verify_retained_fast_job_economics(&offer.job, offer.source_anchor, row.accepted, &duty.profile)?;
            Some(economics::projection(verified.terms(), offer.job.class_id, offer.job.accepted_model,
                offer.job.descriptor, offer.profile, row.reserved_reward_sompi)?)
        }
        _ => None,
    };
    let pending = pending_phase(&row.phase, selected_claim, row.original_fee_released);
    let wait = pending.map(|p| p.0).or_else(|| duty_progress.as_ref()?["waitReason"].as_str());
    let resume = pending.map(|p| p.1).or_else(|| duty_progress.as_ref()?["resumeCondition"].as_str());
    Ok(json!({"version":1,"kind":"accepted-review-job","duty":duty_progress,"importEpoch":import.map(|v|v.to_string()),
        "waitReason":wait,"resumeCondition":resume,"resendAuthorized":false,
        "committedRoot":view.committed_root,"reservedRewardSompi":row.reserved_reward_sompi.to_string(),
        "frozenEconomics":economics,
        "rewardReservation":row.reward_reservation,"originalFeePaid":row.original_fee_paid,
        "originalFeeReleased":row.original_fee_released,
        "originalDeadlineDaa":offer.review.as_ref().map(|r|r.original_deadline_daa.to_string()),
        "originalDeadlineMs":offer.review.as_ref().map(|r|r.original_deadline_ms.to_string()),"readOnly":true,"committingBlock":block,
        "observedParent":view.parent,"observedParentDaa":view.parent_daa.to_string(),"stateRoot":view.state_root,
        "offer":row.id(),"publicMinimalContract":state.fast_job_public_contract(row.id())?,"job":offer.job.id(),"model":offer.job.accepted_model,"profile":offer.profile,
        "sourceAnchor":offer.source_anchor,"acceptedBlock":row.accepted.block,"acceptedDaa":row.accepted.daa_score.to_string(),
        "acceptedClockMs":row.accepted_clock_ms.to_string(),"lease":duty.id(),"leaseClosed":duty.closed(),"leaseVersion":duty.lease.version,
        "roleAssignment":duty.lease.role_assignment,"roleEpoch":duty.lease.role_epoch.to_string(),"sequence":sequence.to_string(),
        "ready":ready.map(|r|r.id()),"rounds":ready.map(|r|r.rounds.map(|q|q.round)),"phase":phase,"reassignmentAuthorized":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_retries_only_transport_and_pending_state() {
        use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let diagnostic = |code, retry| RpcError::Diagnostic(Box::new(RpcDiagnostic::new(code, retry, String::new())));
        for (err, expected) in [
            (diagnostic(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange), io::ErrorKind::WouldBlock),
            (diagnostic(DiagnosticCode::RouteIsFull, RetryClass::AfterRecovery), io::ErrorKind::WouldBlock),
            (diagnostic(DiagnosticCode::RouteIsFull, RetryClass::Never), io::ErrorKind::Other),
            (RpcError::RpcSubsystem("RPC Server (remote error) -> resident native observation is busy; retry without changing the chain".into()), io::ErrorKind::WouldBlock),
            (RpcError::General("resident native observation is busy".into()), io::ErrorKind::Other),
            (diagnostic(DiagnosticCode::Corrupt, RetryClass::AfterRecovery), io::ErrorKind::Other),
            (diagnostic(DiagnosticCode::NativeUnavailable, RetryClass::Never), io::ErrorKind::Other),
            (RpcError::ClientRequestTimeout, io::ErrorKind::NotConnected),
        ] {
            assert_eq!(publication_error(err).kind(), expected);
        }
    }

    #[test]
    fn job_generation_is_bound_only_to_the_live_committing_child() {
        let old = (7u64, Some(9_007_199_254_740_992u64));
        let next = (7u64, Some(9_007_199_254_740_993u64));
        let legacy = (7u64, None);
        assert!(stable_job_cut(Some(&old), Some(&old)));
        assert!(stable_job_cut(Some(&legacy), Some(&legacy)));
        assert!(!stable_job_cut(Some(&old), Some(&next)));
        assert!(!stable_job_cut(Some(&old), Some(&legacy)));
        assert!(!stable_job_cut(None, Some(&old)));
        assert!(stable_job_cut(Some(&old), None));
        assert!(stable_job_cut::<(u64, Option<u64>)>(None, None));
    }

    #[test]
    fn job_waits_for_its_bound_original_without_redrawing_a_missing_claim() {
        let h = Hash64::from_u64_word;
        let phase = JobPhaseV1::ExecBound { close: h(1), slot: 2, reservation: h(3) };
        assert_eq!(pending_phase(&phase, None, false).unwrap().0, "original-unobserved");
        assert!(pending_phase(&phase, Some(h(4)), false).is_none());
        assert_eq!(pending_phase(&JobPhaseV1::Queued, None, false).unwrap().0, "job-queued");
        let closed = JobPhaseV1::Unexecuted { block: h(5), clock_ms: 6 };
        assert_eq!(pending_phase(&closed, None, false).unwrap().1, "reconcile-original-reservation-and-fees");
    }

    #[test]
    fn released_original_fee_stops_waiting_until_the_selected_hold_returns() {
        let h = Hash64::from_u64_word;
        let bound = JobPhaseV1::ExecBound { close: h(1), slot: 2, reservation: h(3) };
        let released = ("original-fee-released", "reconcile-original-reservation-and-fees");
        let held = ("original-unobserved", "observe-original-at-bound-exec-slot");
        for (flag, expected) in [(true, released), (false, held), (true, released)] {
            assert_eq!(pending_phase(&bound, None, flag), Some(expected));
        }
        let closed = JobPhaseV1::Unexecuted { block: h(5), clock_ms: 6 };
        assert_eq!(pending_phase(&closed, None, true).unwrap().0, "job-unexecuted");
    }

    #[test]
    fn resident_lease_wire_requires_fixed_lowercase_hex_and_version() {
        let hex = "0300".to_owned() + &"00".repeat(CycleLeaseV1::WIRE_BYTES - 2);
        let decoded = lease_opening(&json!(hex)).unwrap();
        assert_eq!(decoded.version, CycleLeaseV1::RESIDENT);
        let v4 = lease_opening(&json!("0400".to_owned() + &hex[4..])).unwrap();
        assert_eq!(v4.version, CycleLeaseV1::CERTIFIED_SUCCESSOR);
        assert_ne!(decoded.id(), v4.id());
        assert!(lease_opening(&json!("0500".to_owned() + &hex[4..])).is_err());
        for malformed in
            [&hex[..hex.len() - 2], &("FF".to_owned() + &hex[2..]), &("0200".to_owned() + &hex[4..]), &(hex.clone() + "00")]
        {
            assert!(lease_opening(&json!(malformed)).is_err());
        }
    }

    #[test]
    fn certificate_and_ready_cannot_stand_in_for_job_activation() {
        let h = Hash64::from_u64_word;
        let mut lease = lease_opening(&json!("0400".to_owned() + &"00".repeat(CycleLeaseV1::WIRE_BYTES - 2))).unwrap();
        lease.source_anchor = h(1);
        lease.role_assignment = h(2);
        lease.role_epoch = 4;
        lease.operational_keys = [h(8), h(9), h(10), h(11)];
        let state = json!({"certifiedSuccessorActive":true,"currentRole":{
            "certificateBlock":h(1),"activatedAt":h(3),"assignment":h(2),"epoch":"4","authority":h(5),
            "operationalKeyCommitments":lease.operational_keys}});
        assert_eq!(certified_role(&state, &lease).unwrap(), h(3));
        for (name, value) in [("certificateBlock",json!(h(7))), ("activatedAt",json!(h(1))), ("epoch",json!("5")),
            ("authority",Value::Null), ("assignment",json!(h(6))), ("operationalKeyCommitments",json!([]))] {
            let mut other = state.clone();
            other["currentRole"][name] = value;
            assert!(certified_role(&other, &lease).is_err());
        }
        for value in [json!(false), Value::Null] {
            let mut pending = state.clone();
            pending["certifiedSuccessorActive"] = value;
            assert!(certified_role(&pending, &lease).is_err());
        }
    }

    #[test]
    fn preparation_accepts_a_shared_cut_but_not_two_blocks_at_one_blue_score() {
        let h = Hash64::from_u64_word;
        let cut = json!({"block":h(1),"blue":"2","daa":"1","clockMs":"8"});
        let mut state =
            json!({"lease":{"acceptedDaa":"1","acceptedClockMs":"7"},"preparation":{"initialized":cut,"cuts":vec![cut.clone();5]}});
        let accepted = PhaseCutV1 { block: h(2), blue_score: 3, daa_score: 1, clock_ms: 20 };
        let check = |s: &Value| history(s, [8, 9, 10, 11, 12, 13], accepted, accepted);
        check(&state).unwrap();
        state["preparation"]["cuts"][3]["block"] = json!(h(3));
        assert!(check(&state).is_err());
    }

    #[test]
    fn joint_ready_cannot_change_duty_cycle_purpose_or_cut() {
        let h = Hash64::from_u64_word;
        let rounds = [1, 2].map(|n| QualifiedRoundV1 {
            round: h(n),
            ready_cut: h(3),
            ready_blue: 42,
            qual_root: h(4),
            roster_root: h(5),
            dealer_mask: 7,
        });
        let accepted = PhaseCutV1 { block: h(6), blue_score: 43, daa_score: 25, clock_ms: 100 };
        let r = CycleReadyReceiptV1 { lease: h(7), cycle_sequence: 8, accepted, rounds };
        let state = json!({"preparation":{"version":CyclePlanV1::INDEPENDENT,"reclaimedAt":null,
            "cuts":[null,null,null,null,{"block":h(3),"blue":"42","daa":"25","clockMs":"90"}]},
            "ready":{"id":r.id(),"accepted":{"block":h(6),"blue":"43","daa":"25","clockMs":"100"},
            "rounds":rounds.map(|q|json!({"round":q.round,"readyCut":q.ready_cut,"qualificationRoot":q.qual_root,"rosterRoot":q.roster_root,"dealerMask":q.dealer_mask}))}});
        let read = |s: &Value| ready(s, h(7), 8);
        assert_eq!(read(&state).unwrap(), r);
        assert!(ready(&state, h(8), 8).is_err());
        assert!(ready(&state, h(7), 9).is_err());
        let mut swapped = state.clone();
        swapped["ready"]["rounds"].as_array_mut().unwrap().swap(0, 1);
        assert!(read(&swapped).is_err());
        for (path, value) in [
            ("/preparation/cuts/4/blue", json!("41")),
            ("/ready/rounds/0/dealerMask", json!(11)),
            ("/ready/accepted/daa", json!("025")),
            ("/preparation/reclaimedAt", json!({})),
            ("/ready", Value::Null),
        ] {
            let mut changed = state.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(read(&changed).is_err());
        }
    }

    #[test]
    fn successor_duty_cannot_reuse_an_occupied_or_unknown_profile_cycle() {
        let state = json!({"lease":{"closed":false},"offersComplete":true,"profileOffers":[],"offers":[],"queue":null,"exec":null});
        free_cycle(&state).unwrap();
        for (path, value) in [
            ("/lease/closed", json!(true)),
            ("/profileOffers", json!([{"lease":"old"}])),
            ("/offersComplete", json!(false)),
            ("/profileOffers", Value::Null),
            ("/queue", json!({})),
            ("/exec", json!({})),
        ] {
            let mut changed = state.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(free_cycle(&changed).is_err());
        }
    }
}
