//! Device-local RFC-0019 observation continuity. Checkpoints bind what the
//! client displayed. They confer no finality, signing or withdrawal rights.
use super::{Anchor, Check, Hash64, INVALID, OrderContract, Value, check, id, native_contract};
use crate::config::params::Params;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderCheckpoint {
    anchor: Anchor,
    scope: Hash64,
    primary: Hash64,
    replaced: Option<Hash64>,
}

impl OrderCheckpoint {
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Check caller configuration and requested IDs before issuing any read.
    pub fn check_scope(&self, contract: &OrderContract, order: Hash64, replaced: Option<Hash64>) -> Check {
        check(self.scope == scope(contract, order, replaced)? && self.replaced.is_some() == replaced.is_some())?;
        check(super::valid_query(self.anchor.0, order, Some(self.anchor)))
    }
}

fn fingerprint(domain: &[u8], bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
}

fn scope(contract: &OrderContract, order: Hash64, replaced: Option<Hash64>) -> Check<Hash64> {
    check(order != Hash64::default() && replaced != Some(order) && replaced != Some(Hash64::default()))?;
    let data = serde_json::to_vec(&(contract.encode()?, order, replaced)).map_err(|_| INVALID)?;
    Ok(fingerprint(b"MISAKA/order-observation/scope/v1", &data))
}

// Both snapshots have already passed the exact schema and accounting checks.
// Only the observer's settlement annotations change as protection advances.
fn snapshot(point: &Value) -> Check<Hash64> {
    let mut saved = point.clone();
    let row = saved["row"].as_object_mut().ok_or(INVALID)?;
    row.remove("settlement");
    if let Some(entries) = row.get_mut("fills") {
        for leg in entries.as_array_mut().ok_or(INVALID)? {
            leg.as_object_mut().ok_or(INVALID)?.remove("settlement");
        }
    }
    saved.sort_all_objects();
    Ok(fingerprint(b"MISAKA/order-observation/point/v1", &serde_json::to_vec(&saved).map_err(|_| INVALID)?))
}

fn complete(doc: &Value, previous: Option<Anchor>, expected: Option<Hash64>) -> Check<bool> {
    if doc.get("generation").is_none() {
        return Ok(false);
    }
    if let Some(expected) = expected {
        let old = &doc["comparison"]["previous"];
        if old.is_null() {
            return Ok(false);
        }
        if snapshot(old)? != expected {
            return Err("market history differs from the saved order observation");
        }
    }
    Ok(doc["latest"]["row"]["fillsTruncated"] != true
        && doc["settled"]["row"]["fillsTruncated"] != true
        && (previous.is_none() || doc["comparison"]["fillComparisonComplete"] == true))
}

/// Compare the publication of two individually validated order reads. The
/// caller may retry a moving pair, but must discard both original reports.
pub fn check_order_publication(a: &Value, b: &Value) -> Check {
    if [
        "network",
        "genesis",
        "consensusParamsId",
        "consensusScheduleId",
        "profileId",
        "tip",
        "previousAnchor",
        "generation",
        "daa",
        "safe",
    ]
    .iter()
    .any(|&k| a[k] != b[k])
        || ["root", "elapsedMs"].iter().any(|&k| a["latest"][k] != b["latest"][k])
        || ["daa", "elapsedMs"].iter().any(|&k| a["settled"][k] != b["settled"][k])
        || a["comparison"]["relation"] != b["comparison"]["relation"]
        || ["daa", "elapsedMs"].iter().any(|&k| a["comparison"]["previous"][k] != b["comparison"]["previous"][k])
        || (a.get("generation").is_none() && a["status"] != b["status"])
    {
        return Err("replacement orders have different market publications");
    }
    Ok(())
}

impl OrderContract {
    /// An anchor without a checkpoint is a one-time legacy comparison, not
    /// a verified prior display. None means keep the previous point intact.
    pub fn next_checkpoint(
        &self,
        tip: Hash64,
        previous: Option<Anchor>,
        saved: Option<&OrderCheckpoint>,
        order: Hash64,
        doc: &Value,
        replaced: Option<(Hash64, &Value)>,
    ) -> Check<Option<OrderCheckpoint>> {
        let scope = scope(self, order, replaced.map(|(id, _)| id))?;
        if let Some(prior) = saved {
            check(previous == Some(prior.anchor) && prior.scope == scope && prior.replaced.is_some() == replaced.is_some())?;
        }
        self.check_result(doc, tip, order, previous)?;
        let mut advance = complete(doc, previous, saved.map(|p| p.primary))?;
        if let Some((old, other)) = replaced {
            self.check_result(other, tip, old, previous)?;
            check_order_publication(doc, other)?;
            advance &= complete(other, previous, saved.and_then(|p| p.replaced))?;
        }
        if !advance {
            return Ok(None);
        }
        Ok(Some(OrderCheckpoint {
            anchor: (tip, id(&doc["latest"]["root"])?),
            scope,
            primary: snapshot(&doc["latest"])?,
            replaced: replaced.map(|(_, other)| snapshot(&other["latest"])).transpose()?,
        }))
    }
}

/// Native clients additionally check the active profile at every coordinate.
pub fn next_order_checkpoint(
    params: &Params,
    tip: Hash64,
    previous: Option<Anchor>,
    saved: Option<&OrderCheckpoint>,
    order: Hash64,
    doc: &Value,
    replaced: Option<(Hash64, &Value)>,
) -> Check<Option<OrderCheckpoint>> {
    let contract = native_contract(doc, params)?;
    if let Some((_, other)) = replaced {
        // Both documents must be from the same selected DAA. Revalidate
        // the additional historical coordinates against local adoption.
        check(doc["daa"] == other["daa"])?;
        native_contract(other, params)?;
    }
    contract.next_checkpoint(tip, previous, saved, order, doc, replaced)
}
