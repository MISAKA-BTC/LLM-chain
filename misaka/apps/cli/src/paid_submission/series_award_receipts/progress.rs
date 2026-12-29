//! Join already verified observations for display. Rebuild this projection
//! on every review. No values here authorize a spend or survive a branch change.
use super::{CliError, CliResult, Value, error, json};
use std::collections::BTreeMap;

fn index<'a>(rows: &'a [Value], key: &str) -> Result<BTreeMap<&'a str, &'a Value>, CliError> {
    let mut result = BTreeMap::new();
    for row in rows {
        let id = row[key].as_str().ok_or_else(|| error("missing selected reward identity"))?;
        if result.insert(id, row).is_some() {
            return Err(error("duplicate selected reward observation"));
        }
    }
    Ok(result)
}

// Keep the legacy award stage for older readers. The actual blocking
// duty determines the next observation, especially after a failed review.
pub(super) fn award_wait(duty: &Value, finalized: bool) -> (Option<&str>, &str) {
    if let (Some(reason), Some(resume)) = (duty["waitReason"].as_str(), duty["resumeCondition"].as_str()) {
        return (Some(reason), resume);
    }
    (None, if finalized { "selected-award" } else { "selected-final" })
}

pub(super) fn attach(jobs: &mut [Value], rewards: &[Value], service: Option<&Value>) -> CliResult {
    let mut rewards = index(rewards, "claim")?;
    let review = service.filter(|s| s["status"] == "observed").unwrap_or(&Value::Null);
    let mut shares = index(review["claims"].as_array().map(Vec::as_slice).unwrap_or_default(), "claim")?;
    let payments = index(review["verifiedPayments"].as_array().map(Vec::as_slice).unwrap_or_default(), "incomeId")?;

    for job in jobs {
        if !job.is_object() { return Err(error("invalid series Job observation")); }
        job["milestones"] = Value::Null;
        let Some(claim) = job["claim"].as_str() else { continue };
        let reward = rewards.remove(claim).ok_or_else(|| error("series Claim has no reward observation"))?;
        if job["status"] != reward["status"] {
            return Err(error("series Job and reward status disagree"));
        }
        let duty = &job["reviewDuty"];
        if !duty.is_null() && (duty["claim"] != claim || duty["originalBlock"].is_null()
            || duty["originalBlock"] != job["originalBlock"] || duty["work"] != reward["gc2Execution"]["workKey"]
            || duty["close"] != job["close"] || duty["reservation"] != job["reservation"]
            || duty["slot"] != job["slot"].as_u64().map(|v|json!(v.to_string())).unwrap_or(Value::Null)
            || duty["finalBlock"] != reward["gc2Execution"]["minimalApproval"]["finalBlock"])
        {
            return Err(error("duty differs from the selected Original, work or Final"));
        }
        // A replacement can precede approval. A projected seat from the
        // retained draw must still match the current selected Job history.
        let seat = &job["claimDuties"]["reviewSeat"];
        if !seat.is_null() && (seat["claim"] != claim || seat["originalBlock"] != job["originalBlock"]
            || seat["stateParent"] != job["claimDuties"]["stateParent"] || seat["selectedVerifierCount"] != 1
            || match seat["kind"].as_str() {
                Some("minimalG14") => !seat["assignment"].is_string() || !seat["selectedPanel"].is_string()
                    || duty["g14"]["allocation"] != seat["assignment"] || duty["g14"]["selectedPanel"] != seat["selectedPanel"],
                Some("g14") => !duty.is_null(),
                _ => true,
            })
        {
            return Err(error("observed G14 seat differs from the selected Original or allocation"));
        }
        let economics = &reward["selectedEconomics"];
        if !economics["claim"].is_null() && (economics["claim"] != claim
            || economics["reservation"] != job["reservation"] || economics["slot"] != job["slot"]
            || economics["close"] != job["close"] || economics["awardBlock"] != reward["awardBlock"])
        {
            return Err(error("reward economics differ from the selected Claim, EXEC slot or award"));
        }
        let custody = &economics["deferredCustody"];
        // Minimal immediate issuance has no deferred custody. Historical
        // contracts without either receipt cannot prove a maturity block.
        let maturity = if custody.is_object() { custody } else { &reward["gc2Settlement"] };
        let share = shares.remove(claim).unwrap_or(&Value::Null);
        let payment = match share["incomeId"].as_str() {
            Some(id) => *payments.get(id).ok_or_else(|| error("missing verified payment for service Claim"))?,
            None => &Value::Null,
        };
        if !payment.is_null() && (share["sourceLive"] != payment["sourceLive"] || reward["awardBlock"].is_null()) {
            return Err(error("service payment differs from the selected award or live output"));
        }
        // One indivisible output can serve several models. Only a matched
        // nomination for this Claim attests direct reinvestment by this model.
        let spend = if let Some(offer) = share["verifiedSuccessor"].as_str() {
            let direct = &payment["directSpend"];
            if payment["sourceLive"] != false
                || direct["offer"] != offer
                || direct["class"] != economics["model"]
                || direct["job"].is_null()
                || direct["acceptingBlock"].is_null()
            {
                return Err(error("successor differs from the selected service spend"));
            }
            direct
        } else {
            &Value::Null
        };
        // The original deadline belongs to the nominated successor only.
        // Other shares of the pooled output may use another model entirely.
        let terms = &spend["successorTerms"];
        if !terms.is_null() && (terms["offer"] != spend["offer"] || terms["job"] != spend["job"]
            || terms["reservation"] != spend["rewardReservation"] || terms["reservation"].is_null())
        {
            return Err(error("successor terms do not match the selected Job"));
        }
        let next = &spend["successorObservation"];
        let phase = &next["phase"];
        let duty_after_spend = &next["duty"];
        if !next.is_null() && (next["offer"] != spend["offer"] || next["job"] != terms["staticJobId"]
            || next["rewardReservation"] != spend["rewardReservation"]
            || phase["claim"] == claim || phase["claim"] != duty_after_spend["claim"]
            || (!duty_after_spend.is_null() && (phase["kind"] != "exec-bound"
                || duty_after_spend["originalBlock"].is_null()
                || duty_after_spend["offer"] != next["offer"] || duty_after_spend["job"] != next["job"]
                || duty_after_spend["close"] != phase["close"] || duty_after_spend["slot"] != phase["slot"]
                || duty_after_spend["reservation"] != phase["reservation"])))
        {
            return Err(error("service successor duty differs from the nominated Job or EXEC slot"));
        }
        let wait = if !spend.is_null() {
            Some(("successor-accepted", "observe-same-successor-original"))
        } else if payment["sourceLive"] == false {
            Some(("pool-spent", "verify-nominated-successor-for-claim"))
        } else if payment["sourceLive"] == true && payment["maturityFloorReached"].is_null() {
            Some(("payment-maturity-unknown", "verify-original-maturity-contract"))
        } else if payment["maturityFloorReached"] == false {
            Some(("payment-maturity", "recheck-same-output-at-maturity"))
        } else if payment["sourceLive"] == true && payment["maturityFloorReached"] == true {
            Some(("wallet-unobserved", "review-same-output-in-wallet"))
        } else if share["poolAwaitingSourceBodies"] == true {
            Some(("source-body-unavailable", "restore-retained-payment-and-award-bodies"))
        } else if share["status"] == "paymentUnverified" {
            Some(("payment-unverified", "repeat-service-review"))
        } else if share["status"] == "allocationUnobserved" {
            if reward["gc2Settlement"]["serviceDebitPending"] == true {
                Some(("service-debit-pending", "recheck-selected-service-debit"))
            } else if custody["phase"] == "locked" && reward["gc2Reward"]["status"] != "courtRefuted" {
                Some(("reward-locked", "recheck-selected-maturity"))
            } else {
                // Absence of the recipient event never proves a zero payment.
                Some(("allocation-unobserved", "recheck-claim-recipient-allocation"))
            }
        } else if !reward["awardBlock"].is_null() && service.is_some_and(|s| s["status"] == "publicationChanged") {
            Some(("publication-changed", "repeat-service-review"))
        } else if !reward["awardBlock"].is_null() && service.is_some_and(|s| s["status"] == "publicationUnverified") {
            Some(("publication-unverified", "repeat-service-review"))
        } else {
            None
        };
        // Keep the award cut and the descendant service cut separate. Use
        // receipt identifiers instead of duplicating amounts across shares.
        let milestones = json!({
            "duty":duty,"finalMarker":job["finalMarker"], "finalDaa":job["finalDaa"], "awardBlock":reward["awardBlock"],
            "custodyPhase":custody["phase"], "rewardStatus":reward["gc2Reward"]["status"],
            "maturityBlock":maturity["maturityBlock"], "maturityDaa":maturity["maturityDaa"],
            "quoteDeadlineDaa":economics["quoteDeadlineDaa"], "liabilityUntilDaa":economics["liabilityUntilDaa"],
            "waitReason":reward["waitReason"],"resumeCondition":reward["resumeCondition"],
            "service":{
                "importEpoch":review["importEpoch"],"virtualGeneration":review["virtualGeneration"],
                "nativePostStateRoot":review["nativePostStateRoot"],"selectedBlock":review["selectedBlock"], "recipient":review["recipient"], "status":share["status"],
                "paymentWaitReason":wait.map(|w|w.0), "paymentResumeCondition":wait.map(|w|w.1),
                "coinbaseMaturityDaa":payment["coinbaseMaturityDaa"],"maturityFloorReached":payment["maturityFloorReached"],
                "successorTerms":terms,
                "successorClaim":phase["claim"],"successorOriginalBlock":duty_after_spend["originalBlock"],
                "successorFinalBlock":duty_after_spend["finalBlock"],
                "successorWaitReason":next["waitReason"],"successorResumeCondition":next["resumeCondition"],
                "incomeId":share["incomeId"], "paymentAcceptingBlock":payment["paymentAcceptingBlock"],
                "sourceLive":payment["sourceLive"], "reinvestmentTxid":spend["transactionId"],
                "successorOffer":spend["offer"], "successorJob":spend["job"],
                "successorAcceptingBlock":spend["acceptingBlock"], "successorAcceptingDaa":spend["acceptingDaa"],
                "resumeCondition":service.map(|s| &s["resumeCondition"])
            }
        });
        job.as_object_mut().ok_or_else(|| error("invalid series Job row"))?.remove("reviewDuty");
        job["milestones"] = milestones;
    }
    if !rewards.is_empty() || !shares.is_empty() {
        return Err(error("unmatched selected reward or service Claim"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_service_output_without_a_maturity_floor_carries_the_common_resume_condition() {
        let mut jobs = vec![json!({"claim":"c","status":"awarded"})];
        let rewards = [json!({"claim":"c","awardBlock":"award","status":"awarded"})];
        let review = json!({"status":"observed","selectedBlock":"later","claims":[
            {"claim":"c","incomeId":"pool","sourceLive":true,"status":"paymentVerified"}],
            "verifiedPayments":[{"incomeId":"pool","sourceLive":true,"paymentAcceptingBlock":"payment"}]});
        attach(&mut jobs,&rewards,Some(&review)).unwrap();
        let service = &jobs[0]["milestones"]["service"];
        assert_eq!(service["paymentWaitReason"], "payment-maturity-unknown");
        assert_eq!(service["paymentResumeCondition"], "verify-original-maturity-contract");
        assert!(service["maturityFloorReached"].is_null());
        assert!(service["reinvestmentTxid"].is_null());
    }

    #[test]
    fn one_claim_keeps_distinct_award_and_service_cuts_and_drops_both_after_reorg() {
        let mut jobs = vec![
            json!({"claim":"a","status":"awarded","finalMarker":"final","finalDaa":"9007199254740993"}),
            json!({"claim":"b","status":"awarded"}),
            json!({"status":"notStarted"}),
        ];
        let rewards = ["b", "a"].map(|claim| {
            json!({"claim":claim,"status":"awarded","awardBlock":claim,
            "selectedEconomics":{"model":"m","deferredCustody":{"phase":"matured","maturityBlock":"mature"}}})
        });
        let service = json!({"status":"observed","selectedBlock":"later","claims":[
            {"claim":"a","incomeId":"pool","sourceLive":false,"verifiedSuccessor":"offer"},
            {"claim":"b","incomeId":"pool","sourceLive":false}],
            "verifiedPayments":[{"incomeId":"pool","sourceLive":false,"paymentAcceptingBlock":"paid",
                "directSpend":{"offer":"offer","job":"job","class":"m","transactionId":"tx","acceptingBlock":"accepted"}}]});
        attach(&mut jobs, &rewards, Some(&service)).unwrap();
        let first = &jobs[0]["milestones"];
        assert_eq!(first["finalDaa"], "9007199254740993");
        assert_eq!(first["maturityBlock"], "mature");
        assert_eq!(first["service"]["reinvestmentTxid"], "tx");
        assert_eq!(first["service"]["successorJob"], "job");
        assert_eq!(jobs[1]["milestones"]["service"]["paymentAcceptingBlock"], "paid");
        assert!(jobs[1]["milestones"]["service"]["successorJob"].is_null());
        assert!(jobs[2]["milestones"].is_null());

        let mut with_terms = service.clone();
        let direct = &mut with_terms["verifiedPayments"][0]["directSpend"];
        direct["rewardReservation"] = json!("r");
        direct["successorTerms"] = json!({"job":"job","offer":"offer","reservation":"r",
            "originalDeadlineDaa":"9007199254740997"});
        attach(&mut jobs, &rewards, Some(&with_terms)).unwrap();
        let first = &jobs[0]["milestones"]["service"];
        assert_eq!(first["successorTerms"]["originalDeadlineDaa"], "9007199254740997");
        assert_eq!(first["paymentWaitReason"], "successor-accepted");
        assert!(jobs[1]["milestones"]["service"]["successorTerms"].is_null());
        assert_eq!(jobs[1]["milestones"]["service"]["paymentWaitReason"], "pool-spent");
        for field in ["job", "offer", "reservation"] {
            let mut other = with_terms.clone();
            other["verifiedPayments"][0]["directSpend"]["successorTerms"][field] = json!("other");
            assert!(attach(&mut jobs.clone(), &rewards, Some(&other)).is_err());
        }

        let pending = json!({"status":"publicationChanged","resumeCondition":"repeat-service-review"});
        attach(&mut jobs, &rewards, Some(&pending)).unwrap();
        assert!(jobs[0]["milestones"]["service"]["paymentAcceptingBlock"].is_null());
        assert_eq!(jobs[0]["milestones"]["service"]["resumeCondition"], "repeat-service-review");
        let waiting = ["a", "b"].map(|claim| json!({"claim":claim,"status":"awaitingAward"}));
        jobs[0]["status"] = json!("awaitingAward");
        jobs[1]["status"] = json!("awaitingAward");
        attach(&mut jobs, &waiting, None).unwrap();
        assert!(jobs[0]["milestones"]["maturityBlock"].is_null());
        assert!(jobs[0]["milestones"]["service"]["reinvestmentTxid"].is_null());
        assert!(attach(&mut jobs, &waiting, Some(&service)).is_err());
    }

    #[test]
    fn successor_duty_tracks_only_its_nominated_share_and_disappears_on_reorg() {
        let mut jobs = ["a", "b"].map(|claim| json!({"claim":claim,"status":"awarded"}));
        let rewards = ["a", "b"].map(|claim| json!({"claim":claim,"status":"awarded","awardBlock":claim,
            "selectedEconomics":{"model":"m"}}));
        let mut service = json!({"status":"observed","claims":[
            {"claim":"a","sourceLive":false,"incomeId":"i","verifiedSuccessor":"offer"},
            {"claim":"b","sourceLive":false,"incomeId":"i"}],
            "verifiedPayments":[{"incomeId":"i","sourceLive":false,"directSpend":{
                "class":"m","job":"payload","offer":"offer","rewardReservation":"reward","acceptingBlock":"p",
                "successorTerms":{"offer":"offer","job":"payload","staticJobId":"static","reservation":"reward"},
                "successorObservation":{"offer":"offer","job":"static","rewardReservation":"reward",
                    "phase":{"kind":"exec-bound","claim":"next","close":"close","slot":"7","reservation":"exec"},
                    "waitReason":"public-window","resumeCondition":"recheck-original-public-deadline",
                    "duty":{"offer":"offer","job":"static","close":"close","slot":"7","reservation":"exec",
                        "claim":"next","originalBlock":"original","finalBlock":"final"}}}}]});
        attach(&mut jobs, &rewards, Some(&service)).unwrap();
        let first = &jobs[0]["milestones"]["service"];
        assert_eq!(first["successorClaim"], "next");
        assert_eq!(first["successorOriginalBlock"], "original");
        assert_eq!(first["successorFinalBlock"], "final");
        assert_eq!(first["successorWaitReason"], "public-window");
        assert_eq!(first["successorResumeCondition"], "recheck-original-public-deadline");
        for key in ["successorClaim", "successorOriginalBlock", "successorFinalBlock",
            "successorWaitReason", "successorResumeCondition"] {
            assert!(jobs[1]["milestones"]["service"][key].is_null());
        }
        for key in ["job","offer","claim","close","slot","reservation"] {
            let mut other = service.clone();
            other["verifiedPayments"][0]["directSpend"]["successorObservation"]["duty"][key] = json!("other");
            assert!(attach(&mut jobs.clone(), &rewards, Some(&other)).is_err(), "{key}");
        }
        service["verifiedPayments"][0]["directSpend"]["successorObservation"] = Value::Null;
        attach(&mut jobs, &rewards, Some(&service)).unwrap();
        let first = &jobs[0]["milestones"]["service"];
        assert_eq!(first["successorJob"], "payload");
        assert!(first["successorClaim"].is_null());
        assert!(first["successorFinalBlock"].is_null());
        assert!(first["successorWaitReason"].is_null());
    }

    #[test]
    fn minimal_issuance_needs_no_deferred_lock_and_missing_legacy_maturity_stays_unknown() {
        let mut jobs = vec![json!({"claim":"x","status":"awarded"})];
        let mut row = json!({"claim":"x","status":"awarded","awardBlock":"issued",
            "gc2Settlement":{"maturityBlock":"issued","maturityDaa":"9007199254740995"}});
        attach(&mut jobs, std::slice::from_ref(&row), None).unwrap();
        assert!(jobs[0]["milestones"]["custodyPhase"].is_null());
        assert_eq!(jobs[0]["milestones"]["maturityDaa"], "9007199254740995");
        row["gc2Settlement"] = Value::Null;
        attach(&mut jobs, std::slice::from_ref(&row), None).unwrap();
        assert!(jobs[0]["milestones"]["maturityDaa"].is_null());
        assert!(attach(&mut jobs, &[row.clone(), row], None).is_err());
    }
    #[test]
    fn reorg_drops_the_payment_and_distinguishes_waiting_for_debit_or_for_allocation() {
        let mut jobs = [json!({"claim":"c","status":"awarded","close":"x","slot":1,"reservation":"r"})];
        let mut rewards = [json!({"claim":"c","status":"awarded","awardBlock":"a",
            "selectedEconomics":{"claim":"c","close":"x","slot":1,"reservation":"r","awardBlock":"a"}})];
        let review = json!({"status":"observed","claims":[{"claim":"c","status":"allocationUnobserved"}]});
        for (phase, pending, reason, resume) in [
            (json!("locked"), false, "reward-locked", "recheck-selected-maturity"),
            (Value::Null, true, "service-debit-pending", "recheck-selected-service-debit"),
            (Value::Null, false, "allocation-unobserved", "recheck-claim-recipient-allocation"),
        ] {
            rewards[0]["selectedEconomics"]["deferredCustody"] = json!({"phase":phase});
            rewards[0]["gc2Settlement"] = json!({"serviceDebitPending":pending});
            attach(&mut jobs, &rewards, Some(&review)).unwrap();
            let service = &jobs[0]["milestones"]["service"];
            assert_eq!(service["paymentWaitReason"], reason);
            assert_eq!(service["paymentResumeCondition"], resume);
            assert!(service["sourceLive"].is_null());
        }
        for (status, reason) in [("publicationChanged", "publication-changed"), ("publicationUnverified", "publication-unverified")] {
            attach(&mut jobs, &rewards, Some(&json!({"status":status}))).unwrap();
            assert_eq!(jobs[0]["milestones"]["service"]["paymentWaitReason"], reason);
        }
        for key in ["claim","reservation","slot","close","awardBlock"] {
            let mut other = rewards.clone();
            other[0]["selectedEconomics"][key] = json!("another");
            assert!(attach(&mut jobs, &other, Some(&review)).is_err());
        }
    }

    #[test]
    fn failed_review_never_resumes_at_final_or_another_claim() {
        let released = json!({"waitReason":"review-terminal","resumeCondition":"retain-original-and-reconcile-liabilities"});
        assert_eq!(award_wait(&released, false), (Some("review-terminal"),"retain-original-and-reconcile-liabilities"));
        let missing = json!({"waitReason":"old-incomplete"});
        assert_eq!(award_wait(&missing, false), (None,"selected-final"));
        assert_eq!(award_wait(&Value::Null, true), (None,"selected-award"));
    }

    #[test]
    fn duties_bind_one_original_and_do_not_survive_a_missing_publication() {
        let duty = json!({"claim":"a","work":"work","originalBlock":"source","finalBlock":null,
            "close":"c","slot":"9007199254740993","reservation":"r",
            "originalDeadlineDaa":"18446744073709551615","waitReason":"review-approval"});
        let mut job = json!({"claim":"a","originalBlock":"source","status":"awaitingAward","reviewDuty":duty,
            "close":"c","slot":9007199254740993u64,"reservation":"r"});
        let reward = json!({"claim":"a","status":"awaitingAward","gc2Execution":{"workKey":"work"}});
        let mut replacement = job.clone();
        replacement["reviewDuty"]["g14"] = json!({"allocation":"a2","selectedPanel":"p"});
        replacement["claimDuties"] = json!({"stateParent":"tip","reviewSeat":{"claim":"a","originalBlock":"source",
            "stateParent":"tip","selectedVerifierCount":1,"kind":"minimalG14","assignment":"a1","selectedPanel":"p"}});
        assert!(attach(std::slice::from_mut(&mut replacement),std::slice::from_ref(&reward),None).is_err());
        replacement["claimDuties"]["reviewSeat"]["assignment"] = json!("a2");
        attach(std::slice::from_mut(&mut replacement),std::slice::from_ref(&reward),None).unwrap();
        for key in ["claim","work","originalBlock","finalBlock","close","slot","reservation"] {
            let mut mixed = job.clone();
            mixed["reviewDuty"][key] = json!("other");
            assert!(attach(std::slice::from_mut(&mut mixed),std::slice::from_ref(&reward),None).is_err());
        }
        attach(std::slice::from_mut(&mut job),std::slice::from_ref(&reward),None).unwrap();
        assert_eq!(job["milestones"]["duty"],duty);
        attach(std::slice::from_mut(&mut job),&[reward],None).unwrap();
        assert!(job["milestones"]["duty"].is_null());
    }

}
