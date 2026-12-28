//! Read-only native target and unsigned economics quotes at an exact selected parent.
use crate::{CliError, CliResult, exit, node::Ctx, palw_user::{emit, text}};
use kaspa_consensus_core::{
    Hash64,
    palw_fast_final600::offer::{StaticJobV1, MAX_BODY_BYTES},
    palw_minimal_economics_v1::FrozenJobEconomicsV1,
};
use serde_json::Value;
use std::{io::Read, path::Path};

fn fail(why: impl ToString) -> CliError { CliError::new(exit::GENERIC, why.to_string()) }

fn checked_document(available: bool, raw: &str, tip: Hash64) -> Result<Value, CliError> {
    if !available { return Err(fail("native natural-target view is unavailable")); }
    let doc: Value = serde_json::from_str(raw).map_err(fail)?;
    if doc["version"] != 1 || doc["selectedBlock"] != tip.to_string() {
        return Err(fail("natural-target response differs from the pinned selected parent"));
    }
    Ok(doc)
}

pub(crate) async fn status(ctx: &Ctx, tip: Hash64, snapshot: Option<Hash64>, json: bool) -> CliResult {
    if tip == Hash64::default() || snapshot == Some(Hash64::default()) { return Err(fail("zero target query identity")); }
    let key = snapshot.map_or_else(|| tip.to_string(), |id| format!("{tip}/{id}"));
    let (available, found, raw) = crate::palw_status::status_view(ctx, "natural-target-v1", key).await?;
    let mut doc = checked_document(available, &raw, tip)?;
    if found && (doc["state"].is_null()
        || snapshot.is_some_and(|id| doc["state"]["snapshot"] != id.to_string())) {
        return Err(fail("target response lost the requested native snapshot"));
    }
    if !found && !doc["state"].is_null() { return Err(fail("absent target response contains a snapshot")); }
    doc["found"] = found.into();
    emit(ctx, json, doc, |d| {
        if !found { return format!("Selected parent: {tip}\nNo native target snapshot at this parent.\n"); }
        format!("Selected parent: {tip}\nSnapshot: {}\nProfile: {}\nWindow sequence: {}\nGlobal target: {}\nAccepted winners in live window: {}\nObservation hold: {}\n",
            text(&d["state"]["snapshot"]), text(&d["state"]["profile"]), text(&d["state"]["sequence"]),
            text(&d["state"]["globalTarget"]), text(&d["state"]["uniqueAcceptedWinners"]), text(&d["state"]["hold"]))
    });
    Ok(())
}

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(fail)?;
    let metadata = file.metadata().map_err(fail)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(fail("input must be a bounded regular Borsh file"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(fail)?;
    if bytes.len() > limit { return Err(fail("input exceeds the native body bound")); }
    Ok(bytes)
}

fn read_job(path: &Path) -> Result<(Vec<u8>, StaticJobV1), CliError> {
    let bytes = read_bounded(path, MAX_BODY_BYTES)?;
    let job: StaticJobV1 = borsh::from_slice(&bytes).map_err(fail)?;
    if borsh::to_vec(&job).map_err(fail)? != bytes { return Err(fail("job encoding is not canonical")); }
    job.validate().map_err(fail)?;
    Ok((bytes, job))
}

fn checked_quote(doc: &Value, input_job: Hash64, model: Hash64, descriptor: Hash64, maximum_ccu: u128)
    -> Result<FrozenJobEconomicsV1, CliError> {
    let encoded = doc["canonicalEconomicsHex"].as_str().ok_or_else(|| fail("quote lacks canonical economics"))?;
    if encoded.is_empty() || encoded.len() > 8192 || encoded.len() % 2 != 0 {
        return Err(fail("invalid canonical economics size"));
    }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(fail)?;
    let terms: FrozenJobEconomicsV1 = borsh::from_slice(&bytes).map_err(fail)?;
    let derived = terms.validated_target().map_err(fail)?;
    // Older v1 servers return only the signed inputs. When diagnostics
    // are supplied, refuse any disagreement before displaying a quote.
    if doc.get("targetCapReached").is_some_and(|v| v.as_bool() != Some(derived.cap_reached))
        || doc.get("targetDivisionRounded").is_some_and(|v| v.as_bool() != Some(derived.division_rounded)) {
        return Err(fail("target cap or rounding differs from canonical economics"));
    }
    if terms.model != model || terms.descriptor != descriptor || terms.w_job_max != maximum_ccu
        || doc["inputJob"] != input_job.to_string() || doc["economicsId"] != terms.id().to_string()
        || doc["network"] != terms.network.to_string() || doc["profile"] != terms.profile.to_string()
        || doc["modelWorkProfile"] != terms.model_work_profile.to_string() || doc["meter"] != terms.meter.to_string()
        || doc["model"] != terms.model.to_string() || doc["descriptor"] != terms.descriptor.to_string()
        || doc["targetSnapshot"] != terms.target_snapshot.to_string()
        || doc["budgetSnapshot"] != terms.budget_snapshot.to_string()
        || doc["jobMaximumCcu"] != terms.w_job_max.to_string()
        || doc["referenceCcu"] != terms.w_ref.to_string() || doc["modelMaximumCcu"] != terms.w_max.to_string()
        || doc["workUnit"] != terms.work_unit.to_string()
        || doc["baseRewardSompi"] != terms.r_base.to_string() || doc["reservedRewardSompi"] != terms.reserved_reward.to_string()
        || doc["globalTarget"] != faster_hex::hex_string(&terms.global_target)
        || doc["targetCap"] != faster_hex::hex_string(&terms.target_cap)
        || doc["modelTarget"] != faster_hex::hex_string(&terms.model_target)
        || doc["admissionProven"] != false || doc["fundsReserved"] != false || doc["signed"] != false
        || doc["candidateDaa"].as_u64().is_none() {
        return Err(fail("native quote or its displayed amounts differ from the requested job and canonical economics"));
    }
    Ok(terms)
}

pub(crate) async fn quote(ctx: &Ctx, tip: Hash64, path: &Path, maximum_ccu: u128, json: bool) -> CliResult {
    if tip == Hash64::default() || maximum_ccu == 0 { return Err(fail("nonzero parent and maximum CCU are required")); }
    let (bytes, job) = read_job(path)?;
    let key = format!("{tip}/{maximum_ccu}/{}", faster_hex::hex_string(&bytes));
    let (available, found, raw) = crate::palw_status::status_view(ctx, "natural-job-economics-v1", key).await?;
    let doc = checked_document(available, &raw, tip)?;
    if !found { return Err(fail("no native economics quote at this selected parent")); }
    let terms = checked_quote(&doc, job.id(), job.class_id, job.descriptor, maximum_ccu)?;
    let derived = terms.validated_target().map_err(fail)?;
    let mut doc = doc;
    doc["targetCapReached"] = Value::Bool(derived.cap_reached);
    doc["targetDivisionRounded"] = Value::Bool(derived.division_rounded);
    emit(ctx, json, doc, |d| format!(
        "Selected parent: {tip}\nCandidate DAA: {}\nTarget snapshot: {}\nModel target: {}\nReached cap: {}\nRounded down: {}\nReference CCU: {}\nMaximum job CCU: {}\nMaximum reward (sompi): {}\nUnsigned quote; no funds are reserved. Recheck at admission before signing.\n",
        text(&d["candidateDaa"]), text(&d["targetSnapshot"]), text(&d["modelTarget"]), derived.cap_reached, derived.division_rounded, text(&d["referenceCcu"]),
        text(&d["jobMaximumCcu"]), text(&d["reservedRewardSompi"])));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_response_cannot_change_the_pinned_parent_or_claim_availability() {
        let tip = Hash64::from_u64_word(1);
        let doc = serde_json::json!({"version":1,"selectedBlock":tip,"state":null}).to_string();
        assert!(checked_document(true, &doc, tip).is_ok());
        assert!(checked_document(false, &doc, tip).is_err());
        assert!(checked_document(true, &doc, Hash64::from_u64_word(2)).is_err());
        assert!(checked_document(true, "{}", tip).is_err());
    }
}
