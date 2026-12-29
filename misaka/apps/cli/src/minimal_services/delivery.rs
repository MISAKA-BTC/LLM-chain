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
    /// Original mounted meter per owner. Repeat for every site in the plan.
    #[arg(long, requires = "delivery_plan", value_name = "FILE")]
    delivery_site: Vec<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args, Debug)]
pub(crate) struct Consent {
    /// Local inventory for cold delivery and concurrent duties. Use review-job-delivery first.
    #[arg(long, requires = "delivery_plan_sha256")]
    delivery_plan: Option<PathBuf>,
    /// SHA-256 of the reviewed inventory bytes, lowercase hexadecimal.
    #[arg(long, requires = "delivery_plan")]
    delivery_plan_sha256: Option<String>,
    /// Original mounted meter per owner, as used by review-job-delivery.
    #[arg(long, requires_all = ["delivery_plan", "delivery_sites_sha256"], value_name = "FILE")]
    delivery_site: Vec<PathBuf>,
    /// SHA-256 of the full reviewed site set and its original meter identities.
    #[arg(long, requires = "delivery_site")]
    delivery_sites_sha256: Option<String>,
}

#[cfg(unix)]
#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum Binding<'a, T> {
    Existing(T),
    Planned { funding: T, delivery_plan_sha256: &'a str },
    Mounted { funding: T, delivery_plan_sha256: &'a str, delivery_sites_sha256: &'a str },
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

mod observation;

type MeterGuard = Option<Box<dyn Send>>;

#[cfg(unix)]
fn fingerprint(offer: &str, plan: &str, sites: &(String, std::collections::BTreeMap<String, String>)) -> Result<String, CliError> {
    let bytes = serde_json::to_vec(&("review-job-delivery-sites-v1", offer, plan, sites)).map_err(fail)?;
    Ok(faster_hex::hex_string(&Sha256::digest(bytes)))
}

fn meters(paths: &[PathBuf], offer: &str, bytes: &[u8], plan: &str) -> Result<(Option<String>, MeterGuard), CliError> {
    if paths.is_empty() {
        return Ok((None, None));
    }
    #[cfg(unix)]
    {
        let (owners, guard) = misaka_palw_remote::delivery::DeliveryRun::guard_external_sites(paths, offer, bytes).map_err(fail)?;
        Ok((Some(fingerprint(offer, plan, &owners)?), Some(Box::new(guard))))
    }
    #[cfg(not(unix))]
    {
        let _ = (offer, bytes, plan);
        Err(fail("mounted site review requires original Unix meters"))
    }
}

fn assess(nv: &NodeView, observation: &Value, offer: &JobOfferV1, path: Option<&Path>, paths: &[PathBuf]) -> Result<Check, CliError> {
    let daa = observation["candidateDaa"].as_u64().ok_or_else(|| fail("missing Job admission DAA"))?;
    let s = Schedule::new(&nv.params, daa, offer).map_err(fail)?;
    let mut doc = json!({"scope":s.scope(),"job":s.job(),"candidateDaa":daa.to_string(),"clock":"consensus-ms",
        "firstReleaseMs":s.first_release_ms().to_string(),"responseMs":s.response_ms().to_string(),
        "turnCount":s.turn_count(),"startupMs":s.startup_ms().to_string(),"originalDeadlineMs":s.deadline_ms().to_string(),
        "status":"unconfigured","deliveryConfirmed":false});
    let Some(path) = path else {
        if !paths.is_empty() {
            return Err(fail("site review requires the original plan"));
        }
        return Ok(Check { document: doc, sufficient: false });
    };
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
    let (sites, _) = meters(paths, s.job(), &bytes, &hash)?;
    doc["planSha256"] = json!(hash);
    doc["sitesSha256"] = json!(sites);
    doc["meterOwners"] = json!(paths.len());
    doc["insufficient"] = json!(report.insufficient);
    doc["missingLimits"] = json!(report.missing_limits);
    doc["missingObservations"] = json!(report.missing_observations);
    doc["requiredPeakBps"] = json!(report.demand.iter().map(|d| d.critical.necessary_bps).max().map(|n| n.to_string()));
    Ok(Check { document: doc, sufficient })
}

impl Consent {
    #[cfg(unix)]
    pub(super) fn mounted(&self) -> bool {
        !self.delivery_site.is_empty()
    }

    fn path(&self) -> Result<Option<&Path>, CliError> {
        let mounted = !self.delivery_site.is_empty();
        if mounted != self.delivery_sites_sha256.is_some()
            || (mounted && self.delivery_plan.is_none())
            || self
                .delivery_sites_sha256
                .as_ref()
                .is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
        {
            return Err(fail("supply every mounted delivery site and the original lowercase sites SHA-256"));
        }
        match (&self.delivery_plan, &self.delivery_plan_sha256) {
            (None, None) => Ok(None),
            (Some(path), Some(hash)) if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) => {
                Ok(Some(path))
            }
            _ => Err(fail("supply both delivery plan and lowercase SHA-256 from review-job-delivery")),
        }
    }
    pub(super) fn check(&self, nv: &NodeView, observation: &Value, offer: &JobOfferV1) -> Result<Check, CliError> {
        let Some(path) = self.path()? else {
            return Ok(Check { document: json!({"status":"unconfigured","deliveryConfirmed":false}), sufficient: false });
        };
        let result = assess(nv, observation, offer, Some(path), &self.delivery_site)?;
        if result.document["planSha256"].as_str() != self.delivery_plan_sha256.as_deref()
            || result.document["sitesSha256"].as_str() != self.delivery_sites_sha256.as_deref()
        {
            return Err(fail("delivery inventory differs from the reviewed bytes"));
        }
        if !result.sufficient {
            return Err(fail(format!("delivery plan is {}. Inspect it with review-job-delivery before consent", result.label())));
        }
        Ok(result)
    }
    // Reopening verifies the exact bytes already evaluated at this candidate.
    pub(super) fn recheck(&self, offer: &str) -> Result<MeterGuard, CliError> {
        let Some(path) = self.path()? else { return Ok(None) };
        let (bytes, hash) = read_plan(path)?;
        if Some(&hash) != self.delivery_plan_sha256.as_ref() {
            return Err(fail("delivery inventory changed since review, retain any signed packet"));
        }
        let (sites, guard) = meters(&self.delivery_site, offer, &bytes, &hash)?;
        if sites != self.delivery_sites_sha256 {
            return Err(fail("delivery meter set changed since review, retain any signed packet"));
        }
        Ok(guard)
    }
    #[cfg(unix)]
    pub(super) fn bind<T>(&self, funding: T) -> Binding<'_, T> {
        match self.delivery_plan_sha256.as_deref() {
            None => Binding::Existing(funding),
            Some(delivery_plan_sha256) => match self.delivery_sites_sha256.as_deref() {
                None => Binding::Planned { funding, delivery_plan_sha256 },
                Some(delivery_sites_sha256) => Binding::Mounted { funding, delivery_plan_sha256, delivery_sites_sha256 },
            },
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
        let check = assess(&nv, &observed, &offer, a.delivery_plan.as_deref(), &a.delivery_site)?;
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
                "Scope: {}\nJob: {}\nFirst release: {} consensus ms\nTurns: {} at {} ms each\nStartup: {} ms\nOriginal deadline: {} ms\nLocal capacity: {}\nPlan SHA-256: {}\nMounted sites SHA-256: {}\nNo delivery or acceptance confirmed.\n",
                text(&d["scope"]),
                text(&d["job"]),
                text(&d["firstReleaseMs"]),
                d["turnCount"],
                text(&d["responseMs"]),
                text(&d["startupMs"]),
                text(&d["originalDeadlineMs"]),
                text(&d["status"]),
                text(&d["planSha256"]),
                text(&d["sitesSha256"])
            )
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_site_set_cannot_be_rebound_or_partly_configured() {
        let mut a = Consent {
            delivery_plan: Some(PathBuf::from("plan")),
            delivery_plan_sha256: Some("1".repeat(64)),
            delivery_site: vec![PathBuf::from("a")],
            delivery_sites_sha256: None,
        };
        assert!(a.path().is_err());
        a.delivery_sites_sha256 = Some("A".repeat(64));
        assert!(a.path().is_err());
        a.delivery_sites_sha256 = Some("a".repeat(64));
        assert!(a.path().is_ok());
        a.delivery_site.clear();
        assert!(a.path().is_err());
        #[cfg(unix)]
        {
            let mut sites = ("shared".to_owned(), std::collections::BTreeMap::from([("a".to_owned(), "meter".to_owned())]));
            let stamp = fingerprint("offer", "plan", &sites).unwrap();
            assert_ne!(stamp, fingerprint("offer2", "plan", &sites).unwrap());
            assert_ne!(stamp, fingerprint("offer", "plan2", &sites).unwrap());
            sites.1.insert("a".into(), "replacement".into());
            assert_ne!(stamp, fingerprint("offer", "plan", &sites).unwrap());
        }
    }
    #[test]
    fn reviewed_inventory_cannot_be_swapped_or_partly_configured() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inventory");
        std::fs::write(&file, b"one").unwrap();
        let mut a = Consent {
            delivery_plan: Some(file.clone()),
            delivery_plan_sha256: None,
            delivery_site: vec![],
            delivery_sites_sha256: None,
        };
        assert!(a.recheck("offer").is_err());
        a.delivery_plan_sha256 = Some(read_plan(&file).unwrap().1);
        a.recheck("offer").unwrap();
        std::fs::write(&file, b"two").unwrap();
        assert!(a.recheck("offer").is_err());
        a.delivery_plan = None;
        assert!(a.recheck("offer").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn planned_consent_is_distinct_but_unconfigured_recovery_keeps_original_bytes() {
        let mut a = Consent { delivery_plan: None, delivery_plan_sha256: None, delivery_site: vec![], delivery_sites_sha256: None };
        let terms = (7, "original");
        let encode = |a: &Consent| serde_json::to_vec(&a.bind(terms)).unwrap();
        let legacy = serde_json::to_vec(&terms).unwrap();
        assert_eq!(encode(&a), legacy);
        a.delivery_plan_sha256 = Some("1".repeat(64));
        let first = encode(&a);
        assert_ne!(first, legacy);
        a.delivery_plan_sha256 = Some("2".repeat(64));
        assert_ne!(first, encode(&a));
        a.delivery_plan_sha256 = Some("1".repeat(64));
        a.delivery_sites_sha256 = Some("3".repeat(64));
        let pinned = encode(&a);
        assert_ne!(pinned, first);
        a.delivery_sites_sha256 = Some("4".repeat(64));
        assert_ne!(pinned, encode(&a));
    }
}
