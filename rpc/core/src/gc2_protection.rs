//! Read-only GC2 protection observations shared by native and browser clients.
//! A published sample is never a permit to sign, resume or release a payment.
use crate::{
    GetPalwFenceScheduleRequest, GetPalwNodeStatusResponse, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
};
use kaspa_consensus_core::{Hash64, network::NetworkId, pq_accounts::trust_anchor};
use serde_json::Value;

fn canonical_hash(value: &Value) -> Option<Hash64> {
    let s = value.as_str().filter(|s| s.len() == 128)?;
    let id: Hash64 = s.parse().ok()?;
    (s == id.to_string()).then_some(id)
}

fn digest(value: &Value) -> Option<Hash64> {
    canonical_hash(value).filter(|id| *id != Hash64::default())
}

/// Validate the optional trust extension independently of the rest of the
/// diagnostic. A real hold remains readable, even before the first publication.
pub fn valid_diagnostic(doc: &Value) -> bool {
    if doc["publication"]
        .get("profileFault")
        .is_some_and(|fault| !fault.is_boolean() && (doc["phase"] == "published" || !fault.is_null()))
    {
        return false;
    }
    let Some(anchor) = doc.get("trustAnchor") else { return doc.is_object() };
    let Some(held) = anchor["protectionHold"].as_bool() else { return false };
    if !anchor["generation"].is_u64()
        || digest(&anchor["digest"]).is_none()
        || !anchor["distributionMatches"].is_boolean()
        || ["stagedRecoveryDigest", "unverifiedSuccessorDigest"]
            .iter()
            .any(|key| anchor.get(*key).is_none_or(|v| !v.is_null() && (digest(v).is_none() || v == &anchor["digest"])))
        || !anchor["unverifiedSuccessorDigest"].is_null() && anchor["distributionMatches"] != false
    {
        return false;
    }
    let publication = &doc["publication"];
    if doc["phase"] == "published" && (held || !publication["profileFault"].is_boolean()) {
        return false;
    }
    if (held || publication.get("profileFault").is_some_and(|fault| fault.as_bool() != Some(false)))
        && !publication.is_null()
        && ["secureHead", "confirmedHead"].iter().any(|k| publication.get(*k) != Some(&Value::Null))
    {
        return false;
    }
    match anchor.get("recovery") {
        Some(Value::Null) => held || anchor["stagedRecoveryDigest"].is_null(),
        Some(review) if held && review.is_object() => {
            review["protectionHold"] == true
                && review["automaticClearance"] == false
                && review["lastRequiredCheck"].as_str().is_some_and(|s| {
                    s.len() <= 96
                        && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                        && s.bytes().all(|b| b.is_ascii_alphanumeric())
                        && review["requested"].as_bool() == Some(s != "explicitPinnedRecoveryRecord")
                })
        }
        _ => false,
    }
}

/// Distribution changes are evidence for independent review. An unreachable
/// distributor alone must not suspend the still-published original.
pub fn published(doc: &Value) -> bool {
    valid_diagnostic(doc)
        && doc["version"] == 1
        && doc["phase"] == "published"
        && doc["stable"] == true
        && doc["anticoneSynced"] == true
        && doc["target"].is_null()
        && doc["utxosStarted"] == false
        && doc["utxosImported"] == false
        && doc["holdReason"].is_null()
        && doc.get("creditPublicationPending").is_none_or(|p| p.as_bool() == Some(false))
        && doc.get("materialRecovery").is_none_or(|m| m["held"] == false && m["missingOnPage"] == 0 && m["reason"].is_null())
        && doc["publication"]["tip"].is_string()
        && doc["publication"]["profileFault"] != true
        && doc
            .get("trustAnchor")
            .is_none_or(|a| a["protectionHold"] == false && a["recovery"].is_null() && doc["publication"]["profileFault"] == false)
}

/// Volatile equality witness. The checkpoint generation and the physical
/// ledger publication can each change without moving the selected tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    digest: Hash64,
    generation: u64,
    publication: u64,
    epoch: u64,
    tip: Hash64,
    secure: Hash64,
    confirmed: Hash64,
    // Match the installed GC2 sidecar across reads, including a restored
    // publication with reused counters and the same secure frontier.
    virtual_daa: u64,
    network: Hash64,
    profile: Hash64,
    effective_order: Hash64,
    virtual_binding: Hash64,
    certified_index: Hash64,
    palw: Hash64,
    utxo: Hash64,
    evm: Hash64,
}

impl Sample {
    pub(crate) fn virtual_daa(&self) -> u64 {
        self.virtual_daa
    }

    pub fn anchor(&self) -> (Hash64, u64) {
        (self.digest, self.generation)
    }
}

fn sample(doc: &Value, release: &trust_anchor::Release, epoch: u64, expected: Option<Hash64>) -> Option<Sample> {
    let row = &doc["publication"];
    let anchor = &doc["trustAnchor"];
    let tip = digest(&row["tip"])?;
    if !published(doc)
        || digest(&anchor["digest"])? != release.digest
        || digest(&row["genesis"])? != release.genesis
        || doc["importEpoch"].as_u64()? != epoch
        || expected.is_some_and(|block| tip != block)
        || row["secureHead"] != row["observedSecureHead"]
        || row["confirmedHead"] != row["observedConfirmedHead"]
    {
        return None;
    }
    Some(Sample {
        digest: release.digest,
        generation: anchor["generation"].as_u64()?,
        publication: row["generation"].as_u64().filter(|v| *v > 0)?,
        epoch,
        tip,
        secure: digest(&row["secureHead"])?,
        confirmed: digest(&row["confirmedHead"])?,
        virtual_daa: doc["virtualDaa"].as_u64()?,
        network: digest(&row["network"])?,
        profile: digest(&row["profile"])?,
        effective_order: digest(&row["effectiveOrder"])?,
        virtual_binding: digest(&row["virtualBinding"])?,
        certified_index: digest(&row["certifiedIndex"])?,
        palw: digest(&row["palw"])?,
        utxo: digest(&row["utxo"])?,
        // An inactive EVM has an explicit zero root. Absence is different.
        evm: canonical_hash(&row["evm"])?,
    })
}

fn held(tip: Option<Hash64>) -> RpcError {
    let mut diagnostic = RpcDiagnostic::new(
        DiagnosticCode::NativeUnavailable,
        RetryClass::AfterStateChange,
        "waiting for the protected GC2 publication".into(),
    );
    diagnostic.parent = tip;
    RpcError::Diagnostic(Box::new(diagnostic))
}

/// Only a locally approved network needs this extra RPC. A missing or
/// incompatible response on that network cannot downgrade to legacy mode.
pub async fn read(
    rpc: &(impl RpcApi + ?Sized),
    network: NetworkId,
    status: &GetPalwNodeStatusResponse,
    tip: Option<Hash64>,
) -> RpcResult<Option<Sample>> {
    let genesis = status.genesis_hash.parse::<Hash64>().map_err(|_| held(tip))?;
    let Some(release) = trust_anchor::checked_release(network, genesis).map_err(|_| held(tip))? else { return Ok(None) };
    if release.params.to_string() != status.consensus_params_id
        || !status.import_session_available
        || !status.pruning_import_stable
        || !status.import_session_point.is_empty()
        || !matches!(status.import_session_phase.as_str(), "idle" | "legacy-stable")
    {
        return Err(held(tip));
    }
    let reply = rpc.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: "gc2-sync-v1".into(), key: String::new() }).await?;
    if !reply.available || !reply.found {
        return Err(held(tip));
    }
    let crate::market_order::Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| held(tip))?;
    if doc["virtualDaa"].as_u64() != Some(reply.now_daa) {
        return Err(held(tip));
    }
    sample(&doc, &release, status.import_session_epoch, tip).map(Some).ok_or_else(|| held(tip))
}

/// For SDK reads that begin with just a selected parent. The peer cannot
/// install a release, even when its claimed network and genesis agree.
pub async fn selected(rpc: &(impl RpcApi + ?Sized), tip: Hash64, expected_genesis: Option<Hash64>) -> RpcResult<Option<Sample>> {
    let info = rpc.get_server_info().await?;
    let status = rpc.get_palw_node_status().await?;
    if expected_genesis.is_some_and(|g| g.to_string() != status.genesis_hash) {
        return Err(held(Some(tip)));
    }
    let seen = read(rpc, info.network_id, &status, Some(tip)).await?;
    if seen.is_some() && !info.is_synced {
        return Err(held(Some(tip)));
    }
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;
    use serde_json::json;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn publication() -> (Value, trust_anchor::Release) {
        let release = trust_anchor::Release {
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: h(1),
            params: kaspa_consensus_core::Hash::from(2u64),
            verifier: 1,
            digest: h(3),
        };
        (
            json!({
                "version":1, "phase":"published", "importEpoch":4, "virtualDaa":12, "stable":true, "anticoneSynced":true,
                "utxosStarted":false, "utxosImported":false, "target":null, "holdReason":null,
                "trustAnchor":{"generation":0, "digest":h(3), "distributionMatches":false,
                    "stagedRecoveryDigest":null, "unverifiedSuccessorDigest":h(9), "protectionHold":false, "recovery":null},
                "publication":{"tip":h(5), "genesis":h(1), "generation":7, "profileFault":false,
                    "network":h(11), "profile":h(12), "effectiveOrder":h(13), "virtualBinding":h(14),
                    "certifiedIndex":h(15), "palw":h(16), "utxo":h(17), "evm":Hash64::default(),
                    "secureHead":h(6), "confirmedHead":h(8), "observedSecureHead":h(6), "observedConfirmedHead":h(8)}
            }),
            release,
        )
    }

    impl Sample {
        pub(crate) fn position_fixture() -> Self {
            let (doc, release) = publication();
            sample(&doc, &release, 4, Some(h(5))).unwrap()
        }
    }

    #[test]
    fn recovery_is_readable_but_never_a_publication_or_automatic_clearance() {
        let (mut doc, _) = publication();
        doc["phase"] = json!("checkpointHold");
        doc["holdReason"] = json!("protected");
        doc["trustAnchor"]["protectionHold"] = json!(true);
        doc["trustAnchor"]["stagedRecoveryDigest"] = json!(h(10));
        doc["trustAnchor"]["recovery"] = json!({
            "requested":true, "lastRequiredCheck":"externalPaymentsAtStagedExport",
            "automaticClearance":false, "protectionHold":true
        });
        assert!(!valid_diagnostic(&doc));
        doc["publication"]["secureHead"] = Value::Null;
        assert!(!valid_diagnostic(&doc));
        doc["publication"]["confirmedHead"] = Value::Null;
        doc["publication"]["profileFault"] = Value::Null;
        assert!(valid_diagnostic(&doc));
        assert!(!published(&doc));
        for (field, value) in [
            ("automaticClearance", json!(true)),
            ("protectionHold", json!(false)),
            ("requested", json!(false)),
            ("lastRequiredCheck", json!("8invalid")),
            ("lastRequiredCheck", json!("x".repeat(97))),
            ("lastRequiredCheck", json!("explicitPinnedRecoveryRecord")),
        ] {
            let mut bad = doc.clone();
            bad["trustAnchor"]["recovery"][field] = value;
            assert!(!valid_diagnostic(&bad));
        }
        doc["trustAnchor"]["recovery"]["requested"] = json!(false);
        doc["trustAnchor"]["recovery"]["lastRequiredCheck"] = json!("explicitPinnedRecoveryRecord");
        doc["publication"] = Value::Null;
        assert!(valid_diagnostic(&doc));
        doc["phase"] = json!("published");
        assert!(!valid_diagnostic(&doc));
        doc["trustAnchor"]["protectionHold"] = json!(false);
        assert!(!valid_diagnostic(&doc));
    }

    #[test]
    fn pinned_read_distinguishes_legacy_absence_from_hold_and_republication() {
        let (mut doc, release) = publication();
        let read = |v: &Value| sample(v, &release, 4, Some(h(5)));
        let first = read(&doc).unwrap();
        assert_eq!(first.anchor(), (h(3), 0));
        assert!(sample(&doc, &release, 5, Some(h(5))).is_none());
        assert!(sample(&doc, &release, 4, Some(h(6))).is_none());
        for (scope, field, value) in [
            ("trustAnchor", "digest", h(7)),
            ("publication", "genesis", h(8)),
            ("publication", "secureHead", h(7)),
            ("publication", "confirmedHead", h(7)),
        ] {
            let mut changed = doc.clone();
            changed[scope][field] = json!(value);
            assert!(read(&changed).is_none());
        }
        for scope in ["publication", "trustAnchor"] {
            let mut changed = doc.clone();
            changed[scope]["generation"] = json!(9_007_199_254_740_993u64);
            assert_ne!(read(&changed).unwrap(), first);
        }
        doc["trustAnchor"]["unverifiedSuccessorDigest"] = Value::Null;
        assert_eq!(read(&doc).unwrap(), first);
        doc.as_object_mut().unwrap().remove("trustAnchor");
        assert!(published(&doc));
        assert!(read(&doc).is_none());
        doc["trustAnchor"] = Value::Null;
        assert!(!valid_diagnostic(&doc));
    }

    #[test]
    fn protected_recovery_reads_cannot_mix_sidecars_at_the_same_tip_and_generation() {
        let (doc, release) = publication();
        let read = |v: &Value| sample(v, &release, 4, Some(h(5)));
        let first = read(&doc).unwrap();
        for field in ["network", "profile", "effectiveOrder", "virtualBinding", "certifiedIndex", "palw", "utxo", "evm"] {
            let mut other = doc.clone();
            other["publication"][field] = json!(h(99));
            let after = read(&other).unwrap();
            assert_eq!(after.anchor(), first.anchor());
            assert_ne!(after, first, "{field}");
            other["publication"][field] = json!(Hash64::default());
            assert_eq!(read(&other).is_some(), field == "evm");
            other["publication"].as_object_mut().unwrap().remove(field);
            assert!(read(&other).is_none());
        }
        let mut after = doc;
        after["virtualDaa"] = json!(13);
        assert_ne!(read(&after).unwrap(), first);
        after["virtualDaa"] = Value::Null;
        assert!(read(&after).is_none());
    }

    #[test]
    fn distribution_loss_is_not_a_stop_but_inconsistent_evidence_is_rejected() {
        let (doc, _) = publication();
        assert!(published(&doc));
        for field in ["unverifiedSuccessorDigest", "stagedRecoveryDigest"] {
            let mut bad = doc.clone();
            bad["trustAnchor"][field] = json!(h(3));
            assert!(!valid_diagnostic(&bad));
        }
        let mut bad = doc.clone();
        bad["trustAnchor"]["distributionMatches"] = json!(true);
        assert!(!valid_diagnostic(&bad));
    }

    #[test]
    fn protected_publication_requires_a_profile_result_and_hides_faulted_heads() {
        let (mut doc, release) = publication();
        doc["publication"].as_object_mut().unwrap().remove("profileFault");
        assert!(!valid_diagnostic(&doc));
        let mut legacy = doc.clone();
        legacy.as_object_mut().unwrap().remove("trustAnchor");
        assert!(published(&legacy));
        doc["publication"]["profileFault"] = json!(true);
        for key in ["secureHead", "confirmedHead"] {
            let mut stale = doc.clone();
            stale["publication"][key] = Value::Null;
            assert!(!valid_diagnostic(&stale));
        }
        doc["publication"]["secureHead"] = Value::Null;
        doc["publication"]["confirmedHead"] = Value::Null;
        assert!(valid_diagnostic(&doc));
        assert!(!published(&doc));
        assert!(sample(&doc, &release, 4, Some(h(5))).is_none());
        doc["publication"]["profileFault"] = Value::Null;
        assert!(!valid_diagnostic(&doc));
        doc["phase"] = json!("checkpointHold");
        assert!(valid_diagnostic(&doc));
        doc["publication"]["secureHead"] = json!(h(6));
        assert!(!valid_diagnostic(&doc));
    }
}
