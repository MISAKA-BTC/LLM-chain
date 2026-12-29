//! Strict, offline comparison of the original V1 operator records.
//! No transport, journal mutations or current-provider assertions.
//! Only a complete export can be kept as an immutable recovery copy.
use kaspa_consensus_core::{Hash64, market_external_v1::Request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{Error, ErrorKind, Result};

pub const MAX_BYTES: usize = 16_384;

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid local external delivery evidence")
}

fn id(raw: &str) -> Result<Hash64> {
    raw.parse::<Hash64>().ok().filter(|n| *n != Hash64::default() && n.to_string() == raw).ok_or_else(invalid)
}

// A missing reservation has no field at all. Reject an explicit null or
// a malformed object instead of treating either as an empty journal.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Original>, D::Error> {
    Original::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    kind: String,
    genesis: String,
    policy: String,
    source: String,
    request: String,
    read_only: bool,
    resend_authorized: bool,
    safety_stop: bool,
    status: String,
    current_fulfillment: (),
    #[serde(deserialize_with = "Option::deserialize")]
    recorded_receipt: Option<Receipt>,
    #[serde(default, deserialize_with = "present")]
    reservation: Option<Original>,
    journal_evidence: Evidence,
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Receipt {
    request: String,
    external_reference: String,
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Original {
    network: String,
    owner: String,
    asset: String,
    amount: String,
    nonce: String,
    destination: String,
    protected_block: String,
    protected_root: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Evidence {
    #[serde(deserialize_with = "Option::deserialize")]
    stop_request: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    handoff: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    original_acceptance: Option<Acceptance>,
    #[serde(deserialize_with = "Option::deserialize")]
    frontier: Option<Frontier>,
    resume_condition: String,
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Frontier {
    block: String,
    root: String,
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Acceptance {
    source: Accepted,
    intent: Accepted,
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Accepted {
    block: String,
    transaction: String,
}

fn difference<T: Eq>(left: &Option<T>, right: &Option<T>) -> &'static str {
    match (left, right) {
        (None, None) => "unobserved",
        (Some(_), None) => "left-only",
        (None, Some(_)) => "right-only",
        (Some(a), Some(b)) if a == b => "same",
        _ => "conflict",
    }
}

// Both records were restored under the same scope. There is no authenticated
// temporal ordering between copies. A stop can apply to another request.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Comparison {
    same_reservation: bool,
    recorded_receipt: &'static str,
    original_acceptance: &'static str,
    frontier: &'static str,
    #[serde(skip)]
    mismatch: bool,
}

fn differences(a: &Record, b: &Record) -> Result<Comparison> {
    let left = a.reservation.as_ref().ok_or_else(invalid)?;
    let right = b.reservation.as_ref().ok_or_else(invalid)?;
    let (x, y) = (&a.journal_evidence, &b.journal_evidence);
    let first = x.frontier.as_ref().ok_or_else(invalid)?;
    let second = y.frontier.as_ref().ok_or_else(invalid)?;
    let origin_matches = left == right;
    let receipt = difference(&a.recorded_receipt, &b.recorded_receipt);
    let acceptance = difference(&x.original_acceptance, &y.original_acceptance);
    let frontier = if first == second {
        "same"
    } else if first.block == second.block {
        "conflict"
    } else {
        "different"
    };
    let mismatch = !origin_matches
        || [receipt, acceptance, frontier].contains(&"conflict")
        || [first, second]
            .iter()
            .any(|f| [left, right].iter().any(|r| r.protected_block == f.block && r.protected_root != f.root));
    Ok(Comparison {
        same_reservation: origin_matches,
        recorded_receipt: receipt,
        original_acceptance: acceptance,
        frontier,
        mismatch,
    })
}

fn compare(a: &Record, b: &Record) -> Result<Value> {
    let (x, y) = (&a.journal_evidence, &b.journal_evidence);
    let Comparison { same_reservation, recorded_receipt: receipt, original_acceptance: acceptance, frontier, mismatch } =
        differences(a, b)?;
    let stop = a.safety_stop || b.safety_stop;
    let resume = if stop {
        "reconcile-safety-stop"
    } else if mismatch {
        "reconcile-original-records"
    } else if receipt == "unobserved" {
        "lookup-original-request"
    } else {
        "recheck-recorded-receipt"
    };
    Ok(serde_json::json!({
        "kind":"external-delivery-comparison-v1","genesis":a.genesis,"policy":a.policy,"source":a.source,"request":a.request,
        "readOnly":true,"resendAuthorized":false,"currentFulfillment":null,"chronology":null,
        "sameReservation":same_reservation,"originalAcceptance":acceptance,"recordedReceipt":receipt,"frontier":frontier,
        "leftHandoff":x.handoff,"rightHandoff":y.handoff,"leftStop":x.stop_request,"rightStop":y.stop_request,
        "stopObserved":stop,"conflictingEvidence":mismatch,"resumeCondition":resume
    }))
}

/// The four coordinates come from the original operation, independently
/// of the pasted copy. A policy includes the provider and contract version.
#[derive(Clone, Copy)]
pub struct DeliveryScope {
    pub genesis: Hash64,
    pub policy: Hash64,
    pub source: Hash64,
    pub request: Hash64,
}

impl DeliveryScope {
    fn parse(&self, raw: &str, allow_missing: bool) -> Result<Record> {
        // V1 has no arrays or free-form text. Serde also accepts positional
        // arrays for named structs, which would bypass the field-name contract.
        if raw.len() > MAX_BYTES || raw.contains('[') {
            return Err(invalid());
        }
        let record: Record = serde_json::from_str(raw).map_err(|_| invalid())?;
        let () = record.current_fulfillment;
        if record.kind != "recorded-external-delivery-v1"
            || !record.read_only
            || record.resend_authorized
            || (id(&record.genesis)?, id(&record.policy)?, id(&record.source)?, id(&record.request)?)
                != (self.genesis, self.policy, self.source, self.request)
        {
            return Err(invalid());
        }
        let evidence = &record.journal_evidence;
        let frontier = evidence.frontier.as_ref().map(|f| -> Result<_> { Ok((id(&f.block)?, id(&f.root)?)) }).transpose()?;
        let Some(row) = &record.reservation else {
            let stopped = evidence.stop_request.as_deref().map(id).transpose()?.is_some();
            let (status, resume) =
                if stopped { ("safety-stop", "reconcile-safety-stop") } else { ("unobserved", "restore-original-reservation") };
            if !allow_missing
                || stopped != record.safety_stop
                || record.status != status
                || evidence.resume_condition != resume
                || record.recorded_receipt.is_some()
                || evidence.original_acceptance.is_some()
                || evidence.handoff.is_some()
            {
                return Err(invalid());
            }
            return Ok(record);
        };
        let original = Request {
            network: id(&row.network)?,
            genesis: self.genesis,
            owner: id(&row.owner)?,
            asset: id(&row.asset)?,
            amount: row.amount.parse().map_err(|_| invalid())?,
            destination: id(&row.destination)?,
            nonce: row.nonce.parse().map_err(|_| invalid())?,
            source: self.source,
            policy: self.policy,
        };
        if original.amount.to_string() != row.amount
            || original.nonce.to_string() != row.nonce
            || original.id().map_err(|_| invalid())? != self.request
        {
            return Err(invalid());
        }
        let origin = (id(&row.protected_block)?, id(&row.protected_root)?);
        let frontier = frontier.ok_or_else(invalid)?;
        if origin.0 == frontier.0 && origin.1 != frontier.1 {
            return Err(invalid());
        }
        let received = record.recorded_receipt.is_some();
        if let Some(receipt) = &record.recorded_receipt {
            if id(&receipt.request)? != self.request {
                return Err(invalid());
            }
            id(&receipt.external_reference)?;
        }
        match (evidence.handoff.as_deref(), &evidence.original_acceptance) {
            (None, None) => {} // Legacy journal without independent handoff evidence.
            (Some(phase), Some(pair)) => {
                match phase {
                    "receipt-recorded" if received => {}
                    "before-provider" | "provider-outcome-unknown" if !received => {}
                    _ => return Err(invalid()),
                }
                for item in [&pair.source, &pair.intent] {
                    id(&item.block)?;
                    id(&item.transaction)?;
                }
            }
            _ => return Err(invalid()),
        }
        let (status, resume) = if let Some(stop) = &evidence.stop_request {
            id(stop)?; // A different request may have stopped the entire journal.
            ("safety-stop", "reconcile-safety-stop")
        } else if received {
            ("receipt-recorded", "recheck-recorded-receipt")
        } else {
            ("awaiting-provider-lookup", "lookup-original-request")
        };
        if record.status != status || record.safety_stop != (status == "safety-stop") || evidence.resume_condition != resume {
            return Err(invalid());
        }
        Ok(record)
    }

    pub fn check(&self, raw: &str) -> Result<()> {
        self.parse(raw, false).map(|_| ())
    }

    /// Compare complete, independently retained copies without ordering them.
    pub fn compare(&self, left: &str, right: &str) -> Result<Value> {
        compare(&self.parse(left, false)?, &self.parse(right, false)?)
    }

    /// Compare a complete copy with an explicit local lookup after restart.
    /// Absence can describe missing storage. It cannot clear a prior stop.
    pub fn review(&self, saved: &str, lookup: &str) -> Result<Value> {
        let a = self.parse(saved, false)?;
        let b = self.parse(lookup, true)?;
        let complete = b.reservation.is_some();
        let comparison = complete.then(|| differences(&a, &b)).transpose()?;
        let origin = a.reservation.as_ref().ok_or_else(invalid)?;
        let (left, right) = (&a.journal_evidence, &b.journal_evidence);
        let frontier_conflict = right.frontier.as_ref().is_some_and(|f| {
            (f.block == origin.protected_block && f.root != origin.protected_root)
                || left.frontier.as_ref().is_some_and(|old| f.block == old.block && f.root != old.root)
        });
        let conflicting = frontier_conflict || comparison.as_ref().is_some_and(|c| c.mismatch);
        let stop = a.safety_stop || b.safety_stop;
        let missing_receipt = a.recorded_receipt.is_some() && b.recorded_receipt.is_none();
        let missing_pair = left.original_acceptance.is_some() && right.original_acceptance.is_none();
        let resume = if stop {
            "reconcile-safety-stop"
        } else if conflicting {
            "reconcile-original-records"
        } else if !complete {
            "restore-original-reservation"
        } else if missing_receipt || missing_pair {
            "restore-original-evidence"
        } else if b.recorded_receipt.is_some() {
            "recheck-recorded-receipt"
        } else {
            "lookup-original-request"
        };
        let summary = |r: &Record| {
            json!({
                "status":r.status,"stopRequest":r.journal_evidence.stop_request,
                "frontier":r.journal_evidence.frontier, "originalAcceptance":r.journal_evidence.original_acceptance,
                "recordedReceipt":r.recorded_receipt,"handoff":r.journal_evidence.handoff,
                "protection":r.reservation.as_ref().map(|v| json!({"block":v.protected_block,"root":v.protected_root})),
            })
        };
        Ok(json!({
            "kind":"external-delivery-review-v1","genesis":self.genesis,"policy":self.policy,"source":self.source,"request":self.request,
            "readOnly":true,"resendAuthorized":false,"currentFulfillment":null,"chronology":null,
            "saved":summary(&a),"lookup":summary(&b),"reservationObserved":complete,
            "comparison":comparison, "stopObserved":stop,"conflictingEvidence":conflicting,
            "receiptMissingFromLookup":missing_receipt,"acceptanceMissingFromLookup":missing_pair,
            "resumeCondition":resume
        }))
    }
}

pub mod isolated;
