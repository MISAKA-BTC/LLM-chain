//! A local snapshot of the selected offer/lane or the local site's
//! container routes. No peer is contacted and no attempt is allocated.
use super::*;
use serde_json::{Value, json};

impl DeliveryRun {
    pub fn model_sources(&self, network: Hash64, class: Hash64, root: Hash64) -> io::Result<Value> {
        self.check_asset(network, class, root)?;
        let inv = &self.0;
        let (job, expected) = match &inv.selected {
            Some(s) => {
                if inv.lane != booking::PRODUCER {
                    self.check_reader(inv.lane)?;
                }
                (s.original.job(), s.binding())
            }
            None => {
                let (id, binding) = inv.site.as_ref().ok_or_else(invalid)?.container(&root.to_string())?;
                (id.to_owned(), binding)
            }
        };
        let mut routes = BTreeMap::new();
        for (i, row) in inv.transfers.iter().enumerate() {
            if row.job != job || (!inv.lanes.is_empty() && inv.lanes[i] != inv.lane) {
                continue;
            }
            let context = if let Some(site) = &inv.site {
                let Some(context) = site.model_source(i, expected)? else { continue };
                context
            } else {
                json!({"lane":inv.lane,"job":job})
            };
            routes.insert(
                i,
                json!({
                    "index":i,"context":context,"from":row.from,"to":row.to,"links":row.links,
                    "release_ms":row.release_ms,"end_ms":row.deadline_ms-row.tail_ms,
                    "canonical_bytes":row.canonical_bytes,"framing_and_openings":row.framing_and_openings,
                    "attempts":row.attempts,"charged_attempts":0,"remaining_attempts":row.attempts,"repeated_attempts":0,
                    "unknown":0,"observed":[],"reserved_bytes":"0",
                }),
            );
        }
        if routes.is_empty() {
            return Err(invalid());
        }
        // Only the requested routes take measurement locks. An unrelated
        // live Job or another review turn cannot shadow this snapshot.
        let mut snapshot = self.usage_for(|i| routes.contains_key(&i))?;
        let binding = faster_hex::hex_string(&expected);
        for sample in snapshot["rows"].as_array().ok_or_else(invalid)? {
            let index = sample["index"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(invalid)?;
            let route = routes.get_mut(&index).ok_or_else(invalid)?;
            if sample["binding"].as_str() != Some(binding.as_str())
                || sample["from"] != route["from"]
                || sample["to"] != route["to"]
                || sample["links"] != route["links"]
            {
                return Err(invalid());
            }
            let charged = sample["charged_attempts"].as_u64().ok_or_else(invalid)?;
            route["repeated_attempts"] = json!(charged.checked_sub(1).ok_or_else(invalid)?);
            for field in [
                "charged_attempts",
                "remaining_attempts",
                "unknown",
                "observed",
                "reserved_bytes",
                "first_ms",
                "last_ms",
                "last_recorded_attempt",
            ] {
                route[field] = sample[field].clone();
            }
        }
        // These are the original endpoints and observations per request.
        // A partial transfer or a cache hit cannot identify a sole publisher.
        snapshot["rows"] = Value::Array(routes.into_values().collect());
        snapshot["model"] = json!({"network":network,"class":class,"root":root,"binding":binding});
        snapshot["readOnly"] = json!(true);
        snapshot["retryAuthorized"] = json!(false);
        snapshot["currentAvailability"] = Value::Null;
        Ok(snapshot)
    }
}
