//! Compare two observations. The file is never a bootstrap input, a source
//! of local state, or evidence authorizing either settlement or GC.
use super::{CliError, Value, exit, valid_gc2_sync};
use std::{fs, io::Read, path::Path};

const MAX_REPORT: u64 = 1 << 20;
const FIELDS: [&str; 12] = [
    "network",
    "genesis",
    "profile",
    "tip",
    "secureHead",
    "confirmedHead",
    "certifiedIndex",
    "effectiveOrder",
    "virtualBinding",
    "palw",
    "utxo",
    "evm",
];

pub(super) fn read(path: &Path) -> Result<Value, CliError> {
    let error = |why| CliError::new(exit::GENERIC, format!("reading archival GC2 observation: {why}"));
    let info = fs::symlink_metadata(path).map_err(error)?;
    if !info.is_file() || !(1..=MAX_REPORT).contains(&info.len()) {
        return Err(CliError::new(exit::GENERIC, "expected a regular GC2 report up to 1 MiB"));
    }
    let file = fs::File::open(path).map_err(error)?;
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(MAX_REPORT + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 != info.len() {
        return Err(CliError::new(exit::GENERIC, "GC2 report size changed during read"));
    }
    serde_json::from_slice(&bytes).map_err(|_| CliError::new(exit::GENERIC, "invalid archival GC2 JSON"))
}

fn comparable(doc: &Value, archival: bool) -> bool {
    let publication = &doc["publication"];
    valid_gc2_sync(doc)
        && kaspa_rpc_core::gc2_protection::published(doc)
        && doc["archival"].as_bool() == Some(archival)
        && doc["phase"] == "published"
        && doc["resume"] == "none"
        && doc["creditPublicationPending"] == false
        && doc["target"] == Value::Null
        && doc.get("target").is_some()
        && doc.get("holdReason").is_some()
        && doc["materialRecovery"]["held"] == false
        && doc["checkpoint"]["audited"] == true
        && doc["checkpoint"]["profile"] == publication["profile"]
        && publication["generation"].as_u64().is_some_and(|g| g > 0)
        && FIELDS.iter().all(|&name| {
            publication[name].as_str().is_some_and(|s| {
                s.len() == 128
                    && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    && (name == "evm" || s.bytes().any(|b| b != b'0'))
            })
        })
}

pub(super) fn compare(local: &Value, archive: &Value) -> Result<Value, CliError> {
    if !comparable(local, false) || !comparable(archive, true) {
        return Err(CliError::new(exit::GENERIC, "need a published pruned node and a complete published archival observation"));
    }
    let mut fields: Vec<_> = FIELDS.into_iter().filter(|&key| local["publication"][key] != archive["publication"][key]).collect();
    // Different local virtual generations are expected. An independently
    // pinned origin is a separate coordinate, even at an identical tip.
    for key in ["generation", "digest"] {
        if local["trustAnchor"][key] != archive["trustAnchor"][key] {
            fields.push(if key == "generation" { "trustAnchor.generation" } else { "trustAnchor.digest" });
        }
    }
    let same_cut = local["virtualDaa"] == archive["virtualDaa"]
        && !fields.iter().any(|&field| matches!(field, "network" | "genesis" | "profile" | "tip"));
    Ok(serde_json::json!({
        "scope":"publicationObservationsOnly",
        "archivalTip":archive["publication"]["tip"],"archivalVirtualDaa":archive["virtualDaa"],
        "result":if !same_cut {"differentView"} else if fields.is_empty() {"equal"} else {"differentPublication"},
        "differentFields":fields,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report(archival: bool) -> Value {
        let mut doc = serde_json::json!({
            "version":1, "archival":archival, "phase":"published", "resume":"none",
            "virtualDaa":10,"importEpoch":if archival {0}else{4},"stable":true,
            "target":null,"holdReason":null,"utxosStarted":false,"utxosImported":false,
            "anticoneSynced":true,"creditPublicationPending":false,
            "checkpoint":{"profile":"a".repeat(128),"block":"b".repeat(128),"audited":true},
            "materialRecovery":{"held":false,"missingOnPage":0,"reason":null},
            "publication":{"generation":if archival {92}else{3}}
        });
        for key in FIELDS {
            doc["publication"][key] = Value::from("a".repeat(128));
        }
        doc["publication"]["evm"] = Value::from("0".repeat(128));
        doc
    }
    #[test]
    fn compares_every_publication_commitment_independently_of_local_generation() {
        let local = report(false);
        let archive = report(true);
        assert_eq!(compare(&local, &archive).unwrap()["result"], "equal");
        for field in FIELDS {
            let mut changed = archive.clone();
            changed["publication"][field] = Value::from("c".repeat(128));
            if field == "profile" {
                changed["checkpoint"]["profile"] = Value::from("c".repeat(128));
            }
            let result = compare(&local, &changed).unwrap();
            assert_ne!(result["result"], "equal");
            assert_eq!(result["differentFields"], serde_json::json!([field]));
            changed["publication"][field] = Value::Null;
            assert!(compare(&local, &changed).is_err());
        }
    }
    #[test]
    fn comparison_preserves_anchor_conflicts_and_cannot_clear_a_fault() {
        let mut local = report(false);
        let mut archive = report(true);
        local["trustAnchor"] = serde_json::json!({"generation":4,"digest":"a".repeat(128),
            "protectionHold":false,"distributionMatches":true,"stagedRecoveryDigest":null,
            "unverifiedSuccessorDigest":null,"recovery":null});
        assert!(compare(&local, &archive).is_err());
        local["publication"]["profileFault"] = Value::from(false);
        archive["publication"]["profileFault"] = Value::from(false);
        assert_ne!(compare(&local, &archive).unwrap()["result"], "equal");
        archive["trustAnchor"] = local["trustAnchor"].clone();
        assert_eq!(compare(&local, &archive).unwrap()["result"], "equal");
        archive["trustAnchor"]["digest"] = Value::from("b".repeat(128));
        assert_eq!(compare(&local, &archive).unwrap()["differentFields"], serde_json::json!(["trustAnchor.digest"]));
        archive["publication"]["profileFault"] = Value::from(true);
        assert!(compare(&local, &archive).is_err());
    }

    #[test]
    fn refuses_unconfirmed_incomplete_and_same_role_observations() {
        let local = report(false);
        assert!(compare(&local, &local).is_err());
        let mut other = report(true);
        other["virtualDaa"] = Value::from(11);
        assert_eq!(compare(&local, &other).unwrap()["result"], "differentView");
        for (key, value) in [
            ("phase", Value::from("materialHold")),
            ("stable", Value::from(false)),
            ("creditPublicationPending", Value::from(true)),
            ("target", Value::from("x")),
        ] {
            let mut archive = report(true);
            archive[key] = value;
            assert!(compare(&local, &archive).is_err());
        }
    }
}
