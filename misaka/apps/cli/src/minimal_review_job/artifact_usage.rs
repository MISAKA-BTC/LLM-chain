//! Join the accepted Job to the worker's artifact acquisition. A template
//! booking for replay under a consensus clock is a different inventory.
use super::*;
use kaspa_consensus_core::{config::params::Params, palw_attempt_v2::palw_network_domain_v2_for};
use misaka_palw_remote::delivery::{DeliveryRun, DeliveryTarget};
use serde_json::json;

pub(super) struct Target {
    domain: Hash64,
    class: Hash64,
    root: Hash64,
    kernel: Option<Hash64>,
    offer: Hash64,
}

impl Target {
    pub(super) fn new(params: &Params, offer: &JobOfferV1, kernel: Option<Hash64>) -> Self {
        Self {
            domain: palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)),
            class: offer.job.class_id,
            root: offer.job.model_root,
            kernel,
            offer: offer.id(),
        }
    }
    pub(super) fn inspect(&self, path: Option<&Path>) -> Result<Value, CliError> {
        let scope = format!("external-review-artifact-v1/{}", self.offer);
        let mut result = json!({"scope":scope,"networkDomain":self.domain,"class":self.class,"artifactRoot":self.root,
            "localKernelPin":self.kernel,"clock":"unix-ms","status":"unobserved","currentAvailability":null,
            "reviewMaterialsConfirmed":false,"retryAuthorized":false});
        if let Some(path) = path {
            let target = DeliveryTarget::Artifact(self.domain, self.class, self.root, self.kernel);
            let usage = DeliveryRun::inspect(path, target).map_err(fail)?;
            if usage.scope != scope {
                return Err(fail("artifact inventory belongs to another Job or scope"));
            }
            result["status"] = json!(if usage.validated_fetch_observed {
                "previously-verified-local-fetch"
            } else if usage.charged_attempts == "0" {
                "no-charges-observed"
            } else {
                "charged-verification-unknown"
            });
            result["usage"] = json!(usage);
        }
        Ok(result)
    }
}

pub(super) fn resident(
    path: &Path,
    params: &Params,
    offer: &JobOfferV1,
    block: Hash64,
    lane: Option<u32>,
    kernel: Option<Hash64>,
) -> Result<Value, CliError> {
    #[cfg(not(unix))]
    {
        let _ = (path, params, offer, block, lane, kernel);
        Err(fail("resident delivery requires the original Unix inventory"))
    }
    #[cfg(unix)]
    {
        let usage = DeliveryRun::inspect_selected_job(path, params.genesis.hash, offer, block, lane, kernel).map_err(fail)?;
        let status = if usage.verified_container_digest.is_some() {
            "previously-verified-local-container"
        } else if usage.validated_fetch_observed {
            "previously-verified-local-fetch"
        } else if usage.charged_attempts == "0" {
            "no-charges-observed"
        } else {
            "charged-verification-unknown"
        };
        Ok(json!({"scope":"resident-job-delivery-v1","networkDomain":offer.network,"class":offer.job.class_id,
            "artifactRoot":offer.job.model_root,"localKernelPin":kernel,"offer":offer.id(),"executionChild":block,
            "clock":"unix-ms","status":status,"currentAvailability":null,"reviewMaterialsConfirmed":false,
            "retryAuthorized":false,"usage":usage}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_model_without_the_original_offer_scope_does_not_attribute_attempts() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("plan");
        let h = Hash64::from_u64_word;
        let mut target = Target { domain: h(1), class: h(2), root: h(3), kernel: None, offer: h(4) };
        let unobserved = target.inspect(None).unwrap();
        assert_eq!(unobserved["status"], "unobserved");
        let peak = json!({"connections":1,"ranges":1,"in_flight":5,"ram":5,"io_bytes":1});
        let rates = [json!({"out":"a"}), json!({"in":"b"})].map(|axis| json!({"axis":axis,"cap_bps":1000,"evidence":"local"}));
        let limits = [json!({"host":"a"}), json!({"host":"b"}), json!({"job":h(3)}), json!({"peer":["a","b"]})]
            .map(|resource| json!({"resource":resource,"peak":peak,"wire_bytes":6}));
        let plan = json!({"scope":unobserved["scope"],"transfers":[{"job":h(3),"from":"a","to":"b","links":[],
            "release_ms":10,"deadline_ms":100,"tail_ms":10,"canonical_bytes":5,"framing_and_openings":1,"attempts":1,"peak":peak}],
            "rates":rates,"limits":limits});
        std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        assert!(target.inspect(Some(&path)).is_err());
        DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
        let current = target.inspect(Some(&path)).unwrap();
        assert_eq!(current["status"], "no-charges-observed");
        assert_eq!(current["retryAuthorized"], false);
        target.offer = h(5);
        assert!(target.inspect(Some(&path)).is_err());
    }
}
