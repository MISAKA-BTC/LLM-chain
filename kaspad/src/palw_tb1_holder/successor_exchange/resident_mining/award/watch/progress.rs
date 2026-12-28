//! Worker observations only. A previous read is a diagnostic for a
//! failed lookup, never a substitute for current selected quantities.
use super::{Hash64, Value, Watch, digest, io, json};
use kaspa_consensus_core::palw_state_v2::moe3_award::FundingError;

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Point {
    pub parent: Hash64,
    pub root: Hash64,
    pub selected_daa: u64,
    pub selected_blue: u64,
    pub candidate_daa: u64,
    pub epoch: u64,
    pub generation: u64,
}

pub(super) struct Seen {
    key: Hash64,
    point: Option<Point>,
}

impl Watch {
    // Retain only the most recent notification per signed claim. Include
    // branch identity even when all monetary facts are unchanged at a fork.
    pub(super) fn changed(&mut self, claim: Hash64, point: Option<Point>, facts: &mut Value) -> io::Result<bool> {
        let previous = self.last.get(&claim);
        let last = point.or_else(|| previous.and_then(|seen| seen.point));
        facts["selectedRead"] = json!(point);
        if point.is_none() {
            facts["lastSuccessfulRead"] = json!(last);
        } else if let Some(row) = facts.as_object_mut() {
            row.remove("lastSuccessfulRead");
        }
        let key = digest(&serde_json::to_vec(facts)?);
        Ok(self.last.insert(claim, Seen { key, point: last }).is_none_or(|prior| prior.key != key))
    }
}

pub(super) fn retry_for_funding(error: &FundingError) -> &'static str {
    use FundingError::*;
    match error {
        Halted | Reservation(io::ErrorKind::PermissionDenied, _) => "selectedModelAndMarketAuthorized",
        Refuted(_) | Reservation(io::ErrorKind::TimedOut | io::ErrorKind::AlreadyExists, _) => {
            "originalRevalidatedOnSelectedHistoryChange"
        }
        Reservation(io::ErrorKind::WouldBlock, _) => "recheckSelectedCourtApprovalAndFees",
        SourceMismatch | Reservation(_, _) => "restoreMatchingOriginalAndReservation",
    }
}

fn after_issuance(economics: &Value) -> &'static str {
    let custody = &economics["minimalIssuance"];
    if custody["coinbasePending"] == true || custody["serviceDebitPending"] == true || custody["marketReserveDebitPending"] == true {
        return "recheckSelectedSourceDebits";
    }
    match economics["status"].as_str() {
        Some("matured") => "recheckSelectedMarketTerminal",
        Some("marketFilled" | "marketExpired") => "reconcileSelectedSettlementAndPayout",
        _ => "recheckSelectedCustody",
    }
}

// Only an applicable native Shortfall or a completed Ready lookup can
// quantify pre-issuance confirmation needs. Unread, stale, or post-award
// rows do not carry a zero deficit. Keep in-flight estimates separate.
pub(super) fn annotate(facts: &mut Value, missing: Option<(u64, Hash64)>) {
    facts["missingSelectedConfirmations"] = json!(missing.map(|(depth, work)| json!({"depth":depth,"workLe":work})));
    let resume = match facts["phase"].as_str() {
        Some("originalAbsent") => "restoreSelectedOriginal",
        Some("awaitingFinal") => "selectedFinalAndCourt",
        Some("held") if facts["resumeWhen"].is_string() => return,
        Some("expired") => "originalRevalidatedOnSelectedHistoryChange",
        Some("issued") => after_issuance(&facts["economics"]),
        Some("zeroIssuance") => "recheckSelectedQuoteWithoutSpending",
        Some("sourceReady") => "selectedSourceAndMatchingAward",
        Some("awaitingProducerOrSource") => "producerAvailableOrSelectedSource",
        Some("awaitingOriginalContractOrCertificate") => "originalContractAndSelectedCertificate",
        Some("scanningConfirmations") => "continueSelectedConfirmationPage",
        Some("awaitingMatchingUnissuedReservation") => "matchingUnissuedReservationBeforeExpiry",
        Some("awaitingSourceRecheck") => "repeatNativeSourceCheck",
        Some("needsIndependentAuthorizedWork") => "authorizedJobWithIndependentResources",
        Some("awaitingSelectedJobCertification") => "selectedWorkCertificationOrProjectionChange",
        _ => "retrySelectedHistoryAndCapacity",
    };
    facts["resumeWhen"] = json!(resume);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn unchanged_reward_phase_is_reannounced_on_fork_import_and_read_recovery() {
        let mut watch = Watch::default();
        let p = Point { parent: h(1), root: h(2), selected_daa: 5, selected_blue: 7, candidate_daa: 6, epoch: 0, generation: 4 };
        let q = Point { parent: h(3), ..p };
        let mut row = json!({"phase":"held"});
        for (point, notify) in [
            (p, true),
            (p, false),
            (q, true),
            (p, true),
            (Point { root: h(9), ..p }, true),
            (Point { generation: 8, ..p }, true),
            (Point { generation: 8, epoch: 9, ..p }, true),
            (p, true),
        ] {
            assert_eq!(watch.changed(h(10), Some(point), &mut row).unwrap(), notify);
            assert_eq!(row["selectedRead"]["parent"], json!(point.parent));
        }
        let mut unavailable = json!({"phase":"selectedReadUnavailable"});
        assert!(watch.changed(h(10), None, &mut unavailable).unwrap());
        assert!(unavailable["selectedRead"].is_null());
        assert_eq!(unavailable["lastSuccessfulRead"], json!(p));
        assert!(!watch.changed(h(10), None, &mut unavailable).unwrap());
        assert!(watch.changed(h(10), Some(p), &mut row).unwrap());
        // Restart restores the scan cursor only, never the last observation.
        assert!(Watch::default().changed(h(10), None, &mut unavailable).unwrap());
        assert!(unavailable["lastSuccessfulRead"].is_null());
    }

    #[test]
    fn pending_projection_never_erases_the_selected_work_gap_or_fills_an_unknown_read() {
        let mut facts = json!({
            "phase":"awaitingSelectedJobCertification",
            "purchaseEstimate":{"projectedGap":{"depth":0,"workLeHex":Hash64::default()}}
        });
        annotate(&mut facts, Some((0, h(7))));
        assert_eq!(facts["missingSelectedConfirmations"], json!({"depth":0,"workLe":h(7)}));
        assert_eq!(facts["resumeWhen"], "selectedWorkCertificationOrProjectionChange");
        facts["phase"] = json!("scanningConfirmations");
        annotate(&mut facts, None);
        assert!(facts["missingSelectedConfirmations"].is_null());
        assert_eq!(facts["resumeWhen"], "continueSelectedConfirmationPage");
        facts["phase"] = json!("sourceReady");
        annotate(&mut facts, Some((0, Hash64::default())));
        assert_eq!(facts["missingSelectedConfirmations"]["depth"], 0);
        assert_eq!(facts["resumeWhen"], "selectedSourceAndMatchingAward");
    }

    #[test]
    fn funding_refusal_and_outstanding_debits_reopen_different_checks() {
        assert_eq!(retry_for_funding(&FundingError::Halted), "selectedModelAndMarketAuthorized");
        assert_eq!(
            retry_for_funding(&FundingError::Reservation(io::ErrorKind::TimedOut, "expired")),
            "originalRevalidatedOnSelectedHistoryChange"
        );
        assert_eq!(
            retry_for_funding(&FundingError::Reservation(io::ErrorKind::WouldBlock, "pending")),
            "recheckSelectedCourtApprovalAndFees"
        );
        for key in ["coinbasePending", "serviceDebitPending", "marketReserveDebitPending"] {
            let mut row = json!({"phase":"issued","economics":{"status":"marketFilled","minimalIssuance":{}}});
            row["economics"]["minimalIssuance"][key] = json!(true);
            annotate(&mut row, None);
            assert_eq!(row["resumeWhen"], "recheckSelectedSourceDebits");
            row["economics"]["minimalIssuance"][key] = json!(false);
            annotate(&mut row, None);
            assert_eq!(row["resumeWhen"], "reconcileSelectedSettlementAndPayout");
            assert!(row["missingSelectedConfirmations"].is_null());
        }
    }
}
