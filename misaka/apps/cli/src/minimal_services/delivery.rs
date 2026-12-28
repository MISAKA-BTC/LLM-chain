//! External Job cold-delivery check. Only a reviewed digest enters the
//! signing journal. Host names, measurement evidence and paths stay local.
use super::*;
use kaspa_consensus_core::palw_fast_final600::offer::{JobOfferV1, MAX_BODY_BYTES};
use misaka_palw_remote::review_delivery::{MAX_PLAN_BYTES, Schedule};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(clap::Args, Debug)]
pub(crate) struct InspectArgs {
    #[arg(long)]
    pinned_block: Hash64,
    #[arg(long)]
    offer: PathBuf,
    /// Omit to print the time windows and identity for this prepared offer.
    #[arg(long)]
    delivery_plan: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args, Debug)]
pub(super) struct Consent {
    /// Local inventory for cold delivery and concurrent duties. Use review-job-delivery first.
    #[arg(long, requires = "delivery_plan_sha256")]
    delivery_plan: Option<PathBuf>,
    /// SHA-256 of the reviewed inventory bytes, lowercase hexadecimal.
    #[arg(long, requires = "delivery_plan")]
    delivery_plan_sha256: Option<String>,
}

#[cfg(unix)]
#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum Binding<'a, T> {
    Existing(T),
    Planned { funding: T, delivery_plan_sha256: &'a str },
}

pub(super) struct Check {
    document: Value,
    sufficient: bool,
}

impl Check {
    pub(super) fn document(&self) -> Value {
        self.document.clone()
    }
    pub(super) fn label(&self) -> String {
        text(&self.document["status"])
    }
}

fn read_plan(path: &Path) -> Result<(Vec<u8>, String), CliError> {
    let bytes = crate::natural_target::read_bounded(path, MAX_PLAN_BYTES)?;
    let hash = faster_hex::hex_string(&Sha256::digest(&bytes));
    Ok((bytes, hash))
}

fn assess(nv: &NodeView, observation: &Value, offer: &JobOfferV1, path: Option<&Path>) -> Result<Check, CliError> {
    let daa = observation["candidateDaa"].as_u64().ok_or_else(|| fail("missing Job admission DAA"))?;
    let s = Schedule::new(&nv.params, daa, offer).map_err(fail)?;
    let mut doc = json!({"scope":s.scope(),"job":s.job(),"candidateDaa":daa.to_string(),"clock":"consensus-ms",
        "firstReleaseMs":s.first_release_ms().to_string(),"responseMs":s.response_ms().to_string(),
        "turnCount":s.turn_count(),"startupMs":s.startup_ms().to_string(),"originalDeadlineMs":s.deadline_ms().to_string(),
        "status":"unconfigured","deliveryConfirmed":false});
    let Some(path) = path else { return Ok(Check { document: doc, sufficient: false }) };
    let (bytes, hash) = read_plan(path)?;
    let report = s.assess(&bytes).map_err(fail)?;
    let sufficient = !report.insufficient && !report.missing_limits;
    doc["status"] = json!(if report.insufficient {
        "insufficient"
    } else if report.missing_limits {
        "missing-limits"
    } else if report.missing_observations {
        "within-limits-unmeasured"
    } else {
        "within-limits"
    });
    doc["planSha256"] = json!(hash);
    doc["insufficient"] = json!(report.insufficient);
    doc["missingLimits"] = json!(report.missing_limits);
    doc["missingObservations"] = json!(report.missing_observations);
    doc["requiredPeakBps"] = json!(report.demand.iter().map(|d| d.critical.necessary_bps).max().map(|n| n.to_string()));
    Ok(Check { document: doc, sufficient })
}

impl Consent {
    fn path(&self) -> Result<Option<&Path>, CliError> {
        match (&self.delivery_plan, &self.delivery_plan_sha256) {
            (None, None) => Ok(None),
            (Some(path), Some(hash))
                if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) =>
            {
                Ok(Some(path))
            }
            _ => Err(fail("supply both delivery plan and lowercase SHA-256 from review-job-delivery")),
        }
    }
    pub(super) fn check(&self, nv: &NodeView, observation: &Value, offer: &JobOfferV1) -> Result<Check, CliError> {
        let Some(path) = self.path()? else {
            return Ok(Check { document: json!({"status":"unconfigured","deliveryConfirmed":false}), sufficient: false });
        };
        let result = assess(nv, observation, offer, Some(path))?;
        if result.document["planSha256"].as_str() != self.delivery_plan_sha256.as_deref() {
            return Err(fail("delivery inventory differs from the reviewed bytes"));
        }
        if !result.sufficient {
            return Err(fail(format!("delivery plan is {}. Inspect it with review-job-delivery before consent", result.label())));
        }
        Ok(result)
    }
    // Reopening verifies the exact bytes already evaluated at this candidate.
    pub(super) fn recheck(&self) -> CliResult {
        if let Some(path) = self.path()? {
            let (_, hash) = read_plan(path)?;
            if Some(&hash) != self.delivery_plan_sha256.as_ref() {
                return Err(fail("delivery inventory changed since review, retain any signed packet"));
            }
        }
        Ok(())
    }
    #[cfg(unix)]
    pub(super) fn bind<T>(&self, funding: T) -> Binding<'_, T> {
        match self.delivery_plan_sha256.as_deref() {
            None => Binding::Existing(funding),
            Some(delivery_plan_sha256) => Binding::Planned { funding, delivery_plan_sha256 },
        }
    }
}

pub(crate) async fn inspect(ctx: &Ctx, a: InspectArgs) -> CliResult {
    let bytes = crate::natural_target::read_bounded(&a.offer, MAX_BODY_BYTES)?;
    let offer: JobOfferV1 = decode(&bytes)?;
    if offer.version != 2 || offer.source_anchor != a.pinned_block {
        return Err(fail("expected prepared v2 Job on the pinned parent"));
    }
    let nv = crate::wallet::connect(ctx).await?;
    let session = nv.client.read_session();
    let result = async {
        let observed = job::prepared(ctx, Some(&nv), a.pinned_block, &bytes, &offer).await?;
        let check = assess(&nv, &observed, &offer, a.delivery_plan.as_deref())?;
        if job::prepared(ctx, Some(&nv), a.pinned_block, &bytes, &offer).await? != observed
            || nv.client.get_sink().await.map_err(fail)?.sink != a.pinned_block
            || !nv.client.same_read_session(&session)
        {
            return Err(fail("Job selection changed during delivery planning"));
        }
        Ok(check)
    }
    .await;
    let _ = nv.client.disconnect().await;
    let check = result?;
    emit(
        ctx,
        a.json,
        json!({"version":1,"kind":"review-job-delivery","selectedBlock":a.pinned_block,
        "delivery":check.document,"acceptanceConfirmed":false}),
        |doc| {
            let d = &doc["delivery"];
            format!(
                "Scope: {}\nJob: {}\nFirst release: {} consensus ms\nTurns: {} at {} ms each\nStartup: {} ms\nOriginal deadline: {} ms\nLocal capacity: {}\nPlan SHA-256: {}\nNo delivery or acceptance confirmed.\n",
                text(&d["scope"]),
                text(&d["job"]),
                text(&d["firstReleaseMs"]),
                d["turnCount"],
                text(&d["responseMs"]),
                text(&d["startupMs"]),
                text(&d["originalDeadlineMs"]),
                text(&d["status"]),
                text(&d["planSha256"])
            )
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_inventory_cannot_be_swapped_or_partly_configured() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inventory");
        std::fs::write(&file, b"one").unwrap();
        let mut a = Consent { delivery_plan: Some(file.clone()), delivery_plan_sha256: None };
        assert!(a.recheck().is_err());
        a.delivery_plan_sha256 = Some(read_plan(&file).unwrap().1);
        a.recheck().unwrap();
        std::fs::write(&file, b"two").unwrap();
        assert!(a.recheck().is_err());
        a.delivery_plan = None;
        assert!(a.recheck().is_err());
    }
    #[cfg(unix)]
    #[test]
    fn planned_consent_is_distinct_but_unconfigured_recovery_keeps_original_bytes() {
        let mut a = Consent { delivery_plan: None, delivery_plan_sha256: None };
        let terms = (7, "original");
        let encode = |a: &Consent| serde_json::to_vec(&a.bind(terms)).unwrap();
        let legacy = serde_json::to_vec(&terms).unwrap();
        assert_eq!(encode(&a), legacy);
        a.delivery_plan_sha256 = Some("1".repeat(64));
        let first = encode(&a);
        assert_ne!(first, legacy);
        a.delivery_plan_sha256 = Some("2".repeat(64));
        assert_ne!(first, encode(&a));
    }
}
