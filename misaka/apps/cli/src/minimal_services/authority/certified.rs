//! An operator has to name the certificate, assignment, authority and
//! range in the signed terms. Nothing here fills fields from the RPC.
use super::*;
use kaspa_consensus_core::{
    config::params::Params,
    palw_fast_final600::{ConsensusTimeMs, cycle::CycleLeaseV1},
    palw_fast_worker_v1::lease_source::certified_start_floor,
};
use kaspa_rpc_core::GetPalwFenceScheduleRequest;
use std::collections::BTreeSet;

const VIEW: &str = "minimal-resident-lease-source-v2";

fn read_index(rows: &Value, complete: &Value, count: &Value) -> Result<Vec<CycleLeaseV1>, CliError> {
    let rows = rows.as_array().filter(|rows| rows.len() <= 64)
        .ok_or_else(|| fail("missing or oversized certified lease index"))?;
    if complete != &Value::Bool(true) || count.as_u64() != Some(rows.len() as u64) {
        return Err(fail("incomplete certified lease index"));
    }
    let mut seen = BTreeSet::new();
    rows.iter().map(|row| {
        let raw = hex(row, CycleLeaseV1::WIRE_BYTES)?;
        let prior: CycleLeaseV1 = borsh::from_slice(&raw).map_err(fail)?;
        if row.as_str() != Some(faster_hex::hex_string(&raw).as_str()) || body(&prior)? != raw || !seen.insert(prior.id()) {
            return Err(fail("noncanonical or duplicate entry in certified lease index"));
        }
        Ok(prior)
    }).collect()
}

fn check_floor(source: &CycleLeaseSourceFactsV1, rows: &[CycleLeaseV1], observed: &Value) -> Result<u64, CliError> {
    let start = certified_start_floor(source, rows).map_err(fail)?;
    if observed["certifiedStartFloor"] != start.to_string() {
        return Err(fail("reported certified start differs from certificate lease history"));
    }
    Ok(start)
}

fn check_ranges(lease: &CycleLeaseV1, observed: &Value) -> Result<(), CliError> {
    let active = read_index(&observed["canonicalActiveLeases"], &observed["activeLeasesComplete"], &observed["activeLeaseCount"])?;
    if active.iter().any(|prior| prior.conflicts(lease)) {
        return Err(fail("signed initial certified lease conflicts with the selected range"));
    }
    Ok(())
}

fn decimal(value: &Value) -> Result<u64, CliError> {
    value.as_str().and_then(|s| s.parse::<u64>().ok().filter(|n| n.to_string() == s))
        .ok_or_else(|| fail("missing or noncanonical certified lease clock or generation"))
}

// This binds the selected predecessor, not merely the height or the
// presence of a future certificate. Neither relation grants Job intake.
fn check_relation(observed: &Value, source: &CycleLeaseSourceFactsV1, authority: Hash64) -> Result<(), CliError> {
    let current = &observed["currentRole"];
    let epoch = decimal(&current["epoch"])?;
    let assignment: Hash64 = from(&current["assignment"])?;
    let active: Hash64 = from(&current["authority"])?;
    let activated: Hash64 = from(&current["activatedAt"])?;
    let certificate: Hash64 = from(&current["certificateBlock"])?;
    if [assignment, active, activated, certificate].contains(&Hash64::default()) || observed["jobIntakeAuthorized"] != false {
        return Err(fail("certified preparation needs a selected predecessor and cannot admit Jobs"));
    }
    let valid = match observed["certificateRelation"].as_str() {
        Some("current") => epoch == source.role_epoch && assignment == source.role_assignment && active == authority
            && certificate == source.source_anchor && activated != source.source_anchor
            && current["operationalKeyCommitments"] == serde_json::json!(source.operational_keys),
        Some("incoming") => epoch.checked_add(1) == Some(source.role_epoch)
            && assignment != source.role_assignment && active != authority
            && certificate != source.source_anchor && activated != source.source_anchor,
        _ => false,
    };
    if !valid { return Err(fail("selected ROLE differs from the current or incoming certificate generation")); }
    Ok(())
}

fn check_candidate(
    observed: &Value, selected_daa: u64, selected_blue: u64, source_ms: u64, first_phase_ms: u64, expires_daa: u64,
) -> Result<(), CliError> {
    let daa = decimal(&observed["candidateDaa"])?;
    let projected = decimal(&observed["candidateClockMs"])?;
    if decimal(&observed["candidateBlue"])? <= selected_blue || daa < selected_daa || daa >= expires_daa
        || projected < source_ms || projected > first_phase_ms
    {
        return Err(fail("candidate is outside the certified lease preparation window"));
    }
    Ok(())
}

fn validate(
    params: &Params,
    tip: Hash64,
    daa: u64,
    doc: &Value,
    policy: &CycleLeasePolicyTermsV1,
    preview: Option<&InitialLeasePreviewV1>,
) -> Result<(), CliError> {
    let observed = &doc["state"];
    let profile = params.palw_fast_final600_at(daa).ok_or_else(|| fail("missing adopted cycle profile"))?;
    let source: CycleLeaseSourceFactsV1 = from(&observed["source"])?;
    let contract = params
        .isolated_gc2_profile_at(daa)
        .and_then(|p| kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract::at(p, daa))
        .ok_or_else(|| fail("missing adopted Minimal contract"))?
        .id()
        .map_err(fail)?;
    let clock = decimal(&observed["inclusionClockMs"])?;
    check_relation(observed, &source, policy.initial_authority)?;
    decimal(&doc["importEpoch"])?;
    decimal(&doc["virtualGeneration"])?;
    if from::<Hash64>(&doc["nativePostStateRoot"])? == Hash64::default() {
        return Err(fail("missing selected certified lease state root"));
    }
    if doc["version"] != 1
        || doc["kind"] != VIEW
        || doc["selectedBlock"] != tip.to_string()
        || doc["selectedDaa"] != daa.to_string()
        || doc["readOnly"] != true
        || doc["found"] != true
        || doc["consensusParamsId"] != policy.consensus_params.to_string()
        || doc["consensusScheduleId"] != policy.consensus_schedule.to_string()
        || doc["genesis"] != policy.genesis.to_string()
        || doc["configuredMinimalActivation"] != contract.to_string()
        || doc["nativeMinimalActivation"] != contract.to_string()
        || !params.certified_successor_v4_active_at(daa)
        || !params.certified_successor_v4_active_at(source.source_daa_score)
        || source.source_daa_score > daa
        || daa >= policy.expires_daa
        || daa >= source.original_service_until_exclusive_daa
        || profile.cycle_at(ConsensusTimeMs(clock)) != Some(source.source_cycle_sequence)
        || observed["leaseVersion"] != CycleLeaseV1::CERTIFIED_SUCCESSOR
        || observed["certificateBlock"] != policy.initial_source_anchor.to_string()
        || observed["assignment"] != policy.initial_assignment.to_string()
        || observed["authority"] != policy.initial_authority.to_string()
        || observed["profileId"] != profile.id().to_string()
        || source.source_anchor != policy.initial_source_anchor
        || source.role_assignment != policy.initial_assignment
    {
        return Err(fail("wrong successor certificate, profile, or signing scope at selected parent"));
    }
    let owners: [Hash64; 4] = from(&observed["ownerKeyIds"])?;
    let workers: [Hash64; 4] = from(&observed["operationalKeyIds"])?;
    if workers.iter().filter(|&&key| key == policy.worker).count() != 1
        || !workers.iter().zip(owners).any(|(&key, owner)| key == policy.worker && owner == policy.owner)
    {
        return Err(fail("owner and worker are not paired at this certified seat"));
    }
    let at_certificate = read_index(
        &observed["canonicalCertificateLeases"],
        &observed["certificateLeasesComplete"],
        &observed["certificateLeaseCount"],
    )?;
    for prior in &at_certificate {
        prior.validate(&profile).map_err(fail)?;
    }
    if tip == source.source_anchor && observed["canonicalCertificateLeases"] != observed["canonicalActiveLeases"] {
        return Err(fail("unequal lease indexes at the same selected certificate"));
    }
    // Derive the range at B only. A later release at the tip cannot
    // move the start backwards, and a new conflict cannot shift it forwards.
    let floor = check_floor(&source, &at_certificate, observed)?;
    let proposed = policy
        .from_certified_source(&profile, &source, floor)
        .map_err(fail)?
        .ok_or_else(|| fail("certified lease exceeds the signed sequence bounds"))?;
    if at_certificate.iter().any(|prior| prior.conflicts(&proposed)) {
        return Err(fail("proposed certified range conflicts with a reservation at its original certificate"));
    }
    let start = profile.cycle_start(proposed.first_sequence).map_err(fail)?;
    let first = proposed.phases.absolute(start).map_err(fail)?[0];
    check_candidate(observed, daa, decimal(&doc["selectedBlue"])?, clock, first, policy.expires_daa.min(source.original_service_until_exclusive_daa))?;
    if let Some(given) = preview {
        if given.certified_start_floor != Some(floor)
            || body(&given.source)? != body(&source)?
            || given.lease().map_err(fail)? != proposed
        {
            return Err(fail("offline preview differs from the selected successor certificate"));
        }
    }
    check_ranges(&proposed, observed)
}

fn same_preview(checked: &Value, fresh: &str) -> Result<bool, CliError> {
    Ok(fresh.len() <= 512 * 1024 && &serde_json::from_str::<Value>(fresh).map_err(fail)? == checked)
}

pub(super) async fn preflight(ctx: &Ctx, kind: Kind, draft: &Draft) -> Result<Option<Value>, CliError> {
    let preview: Option<InitialLeasePreviewV1> = match kind {
        Kind::NativeLease => Some(from(&draft.terms)?),
        Kind::CycleLease => None,
        _ => return Ok(None),
    };
    let policy: CycleLeasePolicyTermsV1 = match &preview {
        Some(p) => p.policy.clone(),
        None => from(&draft.terms)?,
    };
    if policy.version != CycleLeaseV1::CERTIFIED_SUCCESSOR {
        return Ok(None);
    }
    let (params, _) = crate::wallet::chain_params(ctx, ctx.network.parse().map_err(fail)?)?;
    if !ctx.paid_network_selected()
        || !params.certified_successor_v4_active_at(policy.not_before_daa)
        || policy.genesis != params.genesis.hash
        || policy.consensus_params != params.consensus_params_id()
        || policy.consensus_schedule != params.consensus_schedule_id()
        || params.palw_fast_final600_at(policy.not_before_daa).is_none_or(|p| p.id() != policy.profile)
    {
        return Err(fail("V4 requires an explicit matching genesis, schedule and certified successor fence"));
    }
    let reader = crate::palw_derived::connect(ctx).await?;
    let result = async {
        let tip = reader.client.get_sink().await.map_err(fail)?.sink;
        let request =
            GetPalwFenceScheduleRequest { view: VIEW.into(), key: format!("{tip}/certified/{}", policy.initial_source_anchor) };
        let reply = reader.client.get_palw_fence_schedule(request.clone()).await.map_err(fail)?;
        if !reply.available || !reply.found || reply.view_json.len() > 512 * 1024 {
            return Err(fail("certified lease source unavailable"));
        }
        let doc = serde_json::from_str::<Value>(&reply.view_json).map_err(fail)?;
        validate(&params, tip, reply.now_daa, &doc, &policy, preview.as_ref())?;
        // A completed import or a new candidate clock can keep the same
        // sink. Require the exact checked preview at this point.
        let fresh = reader.client.get_palw_fence_schedule(request).await.map_err(fail)?;
        if !fresh.available || !fresh.found || fresh.now_daa != reply.now_daa
            || !same_preview(&doc, &fresh.view_json)?
            || reader.client.get_sink().await.map_err(fail)?.sink != tip
        {
            return Err(fail("selected certificate view changed before authorization"));
        }
        let state = &doc["state"];
        Ok(Some(serde_json::json!({"selectedBlock":tip,"selectedDaa":doc["selectedDaa"],"importEpoch":doc["importEpoch"],
            "virtualGeneration":doc["virtualGeneration"],"nativePostStateRoot":doc["nativePostStateRoot"],
            "certificateRelation":state["certificateRelation"],"certificateBlock":state["certificateBlock"],
            "currentAssignment":state["currentRole"]["assignment"],"currentEpoch":state["currentRole"]["epoch"],
            "leaseAssignment":state["assignment"],"leaseEpoch":state["source"]["role_epoch"].as_u64().map(|n| n.to_string()),
            "jobIntakeAuthorized":false})))
    }
    .await;
    let _ = reader.client.disconnect().await;
    result
}

#[test]
fn candidate_preparation_cut_is_inclusive_but_daa_expiry_is_exclusive() {
    let view = serde_json::json!({"candidateDaa":"100", "candidateBlue":"902", "candidateClockMs":"4000"});
    assert!(check_candidate(&view, 100, 901, 3000, 4000, 101).is_ok());
    assert!(check_candidate(&view, 100, 902, 3000, 4000, 101).is_err());
    assert!(check_candidate(&view, 100, 903, 3000, 4000, 101).is_err());
    assert!(check_candidate(&view, 100, 901, 3000, 4000, 100).is_err());
    assert!(check_candidate(&view, 100, 901, 3000, 3999, 101).is_err());
    assert!(check_candidate(&view, 101, 901, 3000, 4000, 102).is_err());
    assert!(check_candidate(&Value::Null, 100, 901, 3000, 4000, 101).is_err());
}

#[test]
fn same_tip_requires_the_same_publication_and_candidate_clock() {
    use serde_json::json;
    let doc = json!({"selectedBlock":"tip","importEpoch":"5","virtualGeneration":"6","nativePostStateRoot":"root",
        "state":{"candidateClockMs":"100","certificateRelation":"incoming"}});
    assert!(same_preview(&doc, &doc.to_string()).unwrap());
    for field in ["importEpoch", "virtualGeneration", "nativePostStateRoot"] {
        let mut changed = doc.clone();
        changed[field] = json!("7");
        assert!(!same_preview(&doc, &changed.to_string()).unwrap());
    }
    let mut changed = doc.clone();
    changed["state"]["candidateClockMs"] = json!("101");
    assert!(!same_preview(&doc, &changed.to_string()).unwrap());
}

#[test]
fn incoming_certificate_can_prepare_but_neither_role_can_open_intake_from_a_preview() {
    use serde_json::json;
    let h = Hash64::from_u64_word;
    let source = CycleLeaseSourceFactsV1 {
        source_anchor: h(1), source_daa_score: 7, source_cycle_sequence: 8, role_assignment: h(3), role_epoch: 3,
        operational_keys: [h(11), h(12), h(13), h(14)],
        original_service_until_exclusive_daa: 400, original_evidence_until_exclusive_daa: 800,
    };
    let mut view = json!({"certificateRelation":"incoming","jobIntakeAuthorized":false,
        "currentRole":{"assignment":h(2),"epoch":"2","authority":h(5),"certificateBlock":h(6),"activatedAt":h(7)}});
    assert!(check_relation(&view, &source, h(4)).is_ok());
    for epoch in ["1", "02", "3", "18446744073709551615"] {
        let mut stale = view.clone();
        stale["currentRole"]["epoch"] = json!(epoch);
        assert!(check_relation(&stale, &source, h(4)).is_err());
    }
    view["certificateRelation"] = json!("current");
    assert!(check_relation(&view, &source, h(4)).is_err());
    view["currentRole"] = json!({"assignment":h(3),"epoch":"3","authority":h(4),"certificateBlock":h(1),
        "activatedAt":h(9),"operationalKeyCommitments":source.operational_keys});
    assert!(check_relation(&view, &source, h(4)).is_ok());
    for (field, wrong) in [("activatedAt",json!(h(1))), ("authority",json!(h(5))), ("operationalKeyCommitments",json!([]))] {
        let mut changed = view.clone();
        changed["currentRole"][field] = wrong;
        assert!(check_relation(&changed, &source, h(4)).is_err());
    }
    view["jobIntakeAuthorized"] = json!(true);
    assert!(check_relation(&view, &source, h(4)).is_err());
}

#[test]
fn signed_initial_range_is_never_shifted_to_clear_a_conflict() {
    let mut raw = vec![0; CycleLeaseV1::WIRE_BYTES];
    raw[..2].copy_from_slice(&CycleLeaseV1::CERTIFIED_SUCCESSOR.to_le_bytes());
    let mut initial: CycleLeaseV1 = borsh::from_slice(&raw).unwrap();
    initial.role_epoch = 3;
    initial.role_assignment = Hash64::from_u64_word(3);
    initial.first_sequence = 12;
    initial.end_sequence_exclusive = 20;
    let mut prior = initial;
    prior.version = CycleLeaseV1::RESIDENT;
    prior.role_epoch = 2;
    prior.role_assignment = Hash64::from_u64_word(2);
    prior.first_sequence = 4;
    let snapshot = |row: &CycleLeaseV1| {
        serde_json::json!({
        "canonicalActiveLeases":[faster_hex::hex_string(&body(row).unwrap())],"activeLeasesComplete":true, "activeLeaseCount":1})
    };
    prior.end_sequence_exclusive = 12;
    assert!(check_ranges(&initial, &snapshot(&prior)).is_ok());
    prior.end_sequence_exclusive = 13;
    assert!(check_ranges(&initial, &snapshot(&prior)).is_err());
    assert_eq!(initial.first_sequence, 12);
    assert!(check_ranges(&initial, &serde_json::json!({})).is_err());
}

#[test]
fn neither_snapshot_accepts_partial_duplicate_or_noncanonical_entries() {
    use serde_json::json;
    let mut raw = vec![0; CycleLeaseV1::WIRE_BYTES];
    raw[..2].copy_from_slice(&CycleLeaseV1::RESIDENT.to_le_bytes());
    raw[2] = 0xab;
    let row = faster_hex::hex_string(&raw);
    let single = json!([row]);
    assert_eq!(read_index(&single, &json!(true), &json!(1)).unwrap().len(), 1);
    assert!(read_index(&single, &json!(false), &json!(1)).is_err());
    assert!(read_index(&single, &json!(true), &json!(2)).is_err());
    assert!(read_index(&json!([]), &json!(true), &Value::Null).is_err());
    assert!(read_index(&json!([row, row]), &json!(true), &json!(2)).is_err());
    assert!(read_index(&json!([row.to_uppercase()]), &json!(true), &json!(1)).is_err());
    assert!(read_index(&json!([&row[2..]]), &json!(true), &json!(1)).is_err());
    assert!(read_index(&Value::Array(vec![Value::Null; 65]), &json!(true), &json!(65)).is_err());
}

#[test]
fn certificate_floor_is_recomputed_and_never_taken_from_tip_or_operator() {
    use serde_json::json;
    let h = Hash64::from_u64_word;
    let source = CycleLeaseSourceFactsV1 {
        source_anchor: h(1),
        source_daa_score: 7,
        source_cycle_sequence: 8,
        role_assignment: h(3),
        role_epoch: 3,
        operational_keys: [h(11), h(12), h(13), h(14)],
        original_service_until_exclusive_daa: 400,
        original_evidence_until_exclusive_daa: 800,
    };
    let mut view = json!({"certifiedStartFloor":"12", "canonicalActiveLeases":[]});
    assert_eq!(check_floor(&source, &[], &view).unwrap(), 12);
    let mut prior: CycleLeaseV1 = borsh::from_slice(&vec![0; CycleLeaseV1::WIRE_BYTES]).unwrap();
    prior.version = CycleLeaseV1::RESIDENT;
    prior.role_epoch = 2;
    prior.role_assignment = h(2);
    prior.first_sequence = 4;
    prior.end_sequence_exclusive = 20;
    // A lease that has exited the active tip still fixes the certificate floor.
    assert!(check_floor(&source, &[prior], &view).is_err());
    view["certifiedStartFloor"] = json!("20");
    assert_eq!(check_floor(&source, &[prior], &view).unwrap(), 20);
    assert!(check_floor(&source, &[], &view).is_err());
    for malformed in [json!(null), json!(12), json!("012"), json!("13"), json!("11")] {
        view["certifiedStartFloor"] = malformed;
        assert!(check_floor(&source, &[], &view).is_err());
    }
}
