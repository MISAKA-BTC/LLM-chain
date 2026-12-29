//! Prepare the unsigned v2 Job with the node-derived common Panel snapshot.
use crate::{CliError, CliResult, exit, node::Ctx, palw_user::{emit, text}};
use kaspa_consensus_core::{
    Hash64, palw_fast_final600::offer::{JobOfferV1, MAX_BODY_BYTES},
    palw_minimal_review_v1::{MinimalCandidateSnapshotV1, MAX_CANDIDATES},
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
};
use serde_json::Value;
use std::{io::Write, path::Path};

fn fail(why: impl ToString) -> CliError { CliError::new(exit::GENERIC, why.to_string()) }
fn decode<T: borsh::BorshDeserialize + borsh::BorshSerialize + NativeWireScanV1>(bytes: &[u8]) -> Result<T, CliError> {
    let mut scanner = NativeWireReaderV1::new(bytes, bytes.len() as u64);
    T::scan_native_wire_v1(&mut scanner).map_err(fail)?;
    if scanner.remaining() != 0 { return Err(fail("trailing native bytes")); }
    let value: T = borsh::from_slice(bytes).map_err(fail)?;
    if borsh::to_vec(&value).map_err(fail)? != bytes { return Err(fail("noncanonical native bytes")); }
    Ok(value)
}
fn bounded_hex(doc: &Value, field: &str, limit: usize) -> Result<Vec<u8>, CliError> {
    let encoded = doc[field].as_str().ok_or_else(|| fail(format!("missing {field}")))?;
    if encoded.is_empty() || encoded.len() % 2 != 0 || encoded.len() > 2 * limit { return Err(fail("invalid response extent")); }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(fail)?;
    Ok(bytes)
}
fn checked_prepared(doc: &Value, tip: Hash64, draft: &JobOfferV1)
    -> Result<(Vec<u8>, kaspa_consensus_core::palw_state_v2::PalwBlockContextV2), CliError> {
    let bytes = bounded_hex(doc, "canonicalOfferHex", MAX_BODY_BYTES)?;
    let prepared: JobOfferV1 = decode(&bytes)?;
    let snapshot_bytes = bounded_hex(doc, "canonicalSnapshotHex", 8192 + MAX_CANDIDATES * 4096)?;
    let snapshot: MinimalCandidateSnapshotV1 = decode(&snapshot_bytes)?;
    snapshot.validate().map_err(fail)?;
    let mut expected = draft.clone();
    let terms = expected.review.as_mut().ok_or_else(|| fail("v2 review terms are required"))?;
    terms.candidate_snapshot = snapshot.id();
    terms.validate().map_err(fail)?;
    let terms = *terms;
    if prepared != expected || draft.source_anchor != tip || snapshot.network != draft.network || snapshot.profile != draft.profile
        || snapshot.parent.block != tip || snapshot.parent.block != terms.snapshot_parent
        || snapshot.job_scope != draft.job.id() || snapshot.lease != draft.lease
        || snapshot.model != draft.job.class_id || snapshot.execution_contract != draft.job.gc2.rule
        || snapshot.miner_bond != terms.miner_bond || snapshot.policy.id() != terms.policy
        || snapshot.original_deadline_ms != terms.original_deadline_ms || snapshot.original_deadline_daa != terms.original_deadline_daa
        || doc["version"] != 1 || doc["selectedBlock"] != tip.to_string()
        || doc["inputOffer"] != draft.id().to_string() || doc["preparedOffer"] != prepared.id().to_string()
        || doc["candidateSnapshot"] != snapshot.id().to_string() || doc["candidateDaa"].as_u64().is_none_or(|daa| daa < snapshot.parent.daa_score)
        || doc["candidateCount"].as_u64() != Some(snapshot.candidates.len() as u64)
        || doc["network"] != snapshot.network.to_string() || doc["profile"] != snapshot.profile.to_string()
        || doc["policy"] != snapshot.policy.id().to_string()
        || doc["minerOperator"] != snapshot.miner_operator.to_string()
        || doc["minerControlGroup"] != snapshot.miner_control_group.to_string()
        || doc["admissionProven"] != false || doc["fundsReserved"] != false || doc["signed"] != false {
        return Err(fail("candidate response changes the original job, parent, funding or deadline"));
    }
    let rows = doc["candidates"].as_array().ok_or_else(|| fail("missing candidate summary"))?;
    if rows.len() != snapshot.candidates.len() || rows.iter().zip(&snapshot.candidates).any(|(row, c)|
        row["panel"] != c.panel_id.to_string() || row["operator"] != c.operator_id.to_string()
            || row["controlGroup"] != c.control_group.to_string() || row["roleMask"].as_u64() != Some(u64::from(c.role_mask))) {
        return Err(fail("candidate summary differs from canonical snapshot"));
    }
    Ok((bytes, snapshot.parent))
}

fn local_params(ctx: &Ctx) -> Result<kaspa_consensus_core::config::params::Params, CliError> {
    let network = ctx.network.parse().map_err(fail)?;
    crate::wallet::chain_params(ctx, network).map(|(params, _)| params)
}

/// Match the exact prepared offer at the same parent. Never accept a
/// caller-provided resident observation or replace an unavailable cycle.
pub(crate) async fn observe(
    ctx: &Ctx, node: Option<&crate::wallet::NodeView>, doc: &mut Value, tip: Hash64, draft: &JobOfferV1,
) -> Result<Vec<u8>, CliError> {
    let (bytes, parent) = checked_prepared(doc, tip, draft)?;
    let daa = doc["candidateDaa"].as_u64().ok_or_else(|| fail("missing Job admission DAA"))?;
    if doc.get("residentIntake").is_some() { return Err(fail("unexpected embedded intake view")); }
    let local;
    let params = if let Some(nv) = node { &nv.params } else {
        local = local_params(ctx)?;
        &local
    };
    if params.resident_service_v3_active_at(daa) {
        let prepared: JobOfferV1 = decode(&bytes)?;
        let checked = if let Some(nv) = node {
            misaka_palw_sdk::resident_job::intake(&nv.client, params, &prepared, &parent, daa).await
        } else {
            let reader = crate::palw_derived::connect(ctx).await?;
            let result = misaka_palw_sdk::resident_job::intake(&reader.client, params, &prepared, &parent, daa).await;
            let _ = reader.client.disconnect().await;
            result
        };
        doc["residentIntake"] = checked.map_err(fail)?;
    }
    Ok(bytes)
}

mod artifact_usage;

pub(crate) async fn status(
    ctx: &Ctx, block: Hash64, path: &Path, plan: Option<&Path>, resident: Option<&Path>,
    lane: Option<u32>, kernel: Option<Hash64>, external: &crate::minimal_services::DeliveryObservation, packet: Option<&Path>, json: bool,
) -> CliResult {
    if block == Hash64::default() { return Err(fail("nonzero committing block required")); }
    let offer: JobOfferV1 = decode(&crate::natural_target::read_bounded(path, MAX_BODY_BYTES)?)?;
    if offer.version != 2 { return Err(fail("prepared v2 Job required")); }
    let params = local_params(ctx)?;
    let target = artifact_usage::Target::new(&params, &offer, kernel);
    if kernel.is_some() && plan.is_none() && resident.is_none() {
        return Err(fail("artifact kernel pin requires an original delivery plan"));
    }
    let observe = || match resident {
        Some(path) => artifact_usage::resident(path, &params, &offer, block, lane, kernel),
        None => target.inspect(plan),
    };
    let meters = external.sample(&offer)?;
    if packet.is_some() && meters.is_none() { return Err(fail("delivery packet requires the original plan and meters")); }
    let before = observe()?;
    let reader = crate::palw_derived::connect(ctx).await?;
    let result = misaka_palw_sdk::resident_job::accepted(&reader.client, &params, block, &offer).await;
    let _ = reader.client.disconnect().await;
    let mut doc = result.map_err(fail)?;
    let after = observe()?;
    if before != after { return Err(fail("artifact counters or receipt changed during selected Job review")); }
    doc["artifactDelivery"] = after;
    if let Some(sample) = meters {
        let delivery = external.reconcile(sample, &offer, &params, &doc, packet)?;
        doc["externalDelivery"] = delivery;
    }
    emit(ctx, json, doc, |v| format!(
        "Committed parent: {}\nAccepted offer: {}\nOriginal lease: {}\nSequence: {}\nPhase: {}\nArtifact plan scope: {}\nLocal artifact observation: {}\n{}",
        text(&v["observedParent"]), text(&v["offer"]), text(&v["lease"]), text(&v["sequence"]), v["phase"],
        text(&v["artifactDelivery"]["scope"]), text(&v["artifactDelivery"]["status"]),
        v.get("externalDelivery").map(|d| format!("Mounted attempts charged {} (unknown {}, failed {}). No retry authorized.\n",
            d["attempts_charged"], d["unknown_attempts"], d["failed_attempts"])).unwrap_or_default()));
    Ok(())
}

pub(crate) async fn prepare(ctx: &Ctx, tip: Hash64, path: &Path, output: &Path, json: bool) -> CliResult {
    if tip == Hash64::default() { return Err(fail("nonzero selected parent is required")); }
    let bytes = crate::natural_target::read_bounded(path, MAX_BODY_BYTES)?;
    let draft: JobOfferV1 = decode(&bytes)?;
    if draft.version != 2 || draft.source_anchor != tip { return Err(fail("draft must name v2 and the pinned parent")); }
    draft.signature_domains().map_err(fail)?;
    draft.job.validate().map_err(fail)?;
    draft.review.as_ref().ok_or_else(|| fail("missing draft terms"))?.validate_draft().map_err(fail)?;
    let key = format!("{tip}/{}", faster_hex::hex_string(&bytes));
    let (available, found, raw) = crate::palw_status::status_view(ctx, "minimal-review-candidate-snapshot-v1", key).await?;
    if !available || !found { return Err(fail("native candidate snapshot unavailable at this parent")); }
    let mut doc: Value = serde_json::from_str(&raw).map_err(fail)?;
    let prepared = observe(ctx, None, &mut doc, tip, &draft).await?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(output).map_err(fail)?;
    file.write_all(&prepared).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    emit(ctx, json, doc, |d| format!(
        "Prepared unsigned job: {}\nSelected parent: {tip}\nCandidate snapshot: {}\nEligible common Panels: {}\nNo role assignment or money is reserved by this preparation.\n",
        output.display(), text(&d["candidateSnapshot"]), text(&d["candidateCount"])));
    Ok(())
}
