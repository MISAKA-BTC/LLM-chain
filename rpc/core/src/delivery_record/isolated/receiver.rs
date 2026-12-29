//! A CLI export is a historical observation. Reopen only the public chain
//! coordinates. Neither copied bytes nor this comparison authenticates a
//! provider to the wallet or permits another handoff.
use super::super::{DeliveryScope, MAX_BYTES, invalid};
use super::{Check, Read};
use kaspa_consensus_core::market_external_v1::isolated_receipt_reference;
use serde_json::{Value, json};
use std::io;

impl Read {
    pub fn compare_receiver_export(&self, scope: &DeliveryScope, saved: &str, export: &str) -> io::Result<Value> {
        let q = self.query;
        if export.len() > MAX_BYTES || scope.isolated_query(saved, q.tip, q.output_index)? != Some(q) {
            return Err(invalid());
        }
        // The CLI emits one compact document. Reject duplicate fields,
        // including in nested objects, rather than taking the last value.
        let mut doc: Value = serde_json::from_str(export).map_err(|_| invalid())?;
        if doc.to_string() != export.trim() {
            return Err(invalid());
        }
        let review = doc.as_object_mut().and_then(|o| o.remove("isolatedReview")).ok_or_else(invalid)?;
        let original: Value = serde_json::from_str(saved).map_err(|_| invalid())?;
        if doc != original {
            return Err(invalid());
        }
        let current = self.coordinates();
        let status = review["status"].as_str().ok_or_else(invalid)?;
        let ledger = &review["ledger"];
        let recorded = &original["recordedReceipt"];
        let mut matched = Value::Null;
        if ledger.is_null() {
            if !matches!(status, "safety-stop" | "held" | "missing-original") {
                return Err(invalid());
            }
        } else {
            if *ledger != current {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            match (self.check, status) {
                (Check::SafetyStop, "safety-stop") | (Check::Held, "held") => (),
                (Check::Protected { .. }, "provider-unknown" | "safety-stop") => (),
                (Check::Protected { .. }, "receipt-absent" | "reconcile-receipt") if recorded.is_null() => (),
                (Check::Protected { .. }, "receipt-matched") => {
                    matched = json!(isolated_receipt_reference(q.request));
                    if recorded["externalReference"] != matched {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        }
        if review
            != json!({"kind":"isolated-receiver-review-v1","readOnly":true,"resendAuthorized":false,
            "currentFulfillment":null,"status":status,"ledger":ledger,"matchedReference":matched})
        {
            return Err(invalid());
        }
        let stop = self.check == Check::SafetyStop || status == "safety-stop";
        Ok(json!({
            "kind":"isolated-receiver-export-comparison-v1","readOnly":true,"resendAuthorized":false,
            "currentFulfillment":null,"providerRechecked":false,"savedReceiverStatus":status,
            "samePublication":!ledger.is_null(),"ledger":current,"safetyStop":stop,
            "resumeCondition": if stop { "reconcile-safety-stop" } else { "recheck-original-receiver" },
        }))
    }
}
