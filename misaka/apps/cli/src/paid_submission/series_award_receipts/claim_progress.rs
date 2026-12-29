//! Per-Claim agreement over three already verified projections, not a vote.
//! The outer caller checks the common award cut. A service read can advance
//! to a descendant. Only its own publication can attest a live payment.
use super::{Value, json, published, without_local_counters};
use std::collections::BTreeSet;

const UNKNOWN: &str = "unobserved";
const SAME: &str = "sameObservation";
const DIFFERENT: &str = "differentObservation";
const MOVED: &str = "differentSnapshot";
const NOT_REQUESTED: &str = "notRequested";

fn one<'a>(rows: &'a Value, field: &str, id: &str) -> Option<&'a Value> {
    let mut matching = rows.as_array()?.iter().filter(|r| r[field] == id);
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

// Null or absent coordinates do not compare equal, even on three old peers.
fn fields<'a>(row: &'a Value, names: &[&str]) -> Option<Vec<&'a Value>> {
    names.iter().map(|&k| row.get(k).filter(|v| !v.is_null())).collect()
}

fn compare<T: PartialEq>(values: [Option<T>; 3]) -> &'static str {
    match values {
        [Some(a), Some(b), Some(c)] if a == b && a == c => SAME,
        [Some(_), Some(_), Some(_)] => DIFFERENT,
        _ => UNKNOWN,
    }
}

#[derive(Clone, Copy)]
struct Selected<'a> {
    job: &'a Value,
    reward: &'a Value,
    service: &'a Value,
}

impl<'a> Selected<'a> {
    fn read(report: &'a Value, claim: &str) -> Option<Self> {
        let job = one(&report["seriesJobs"], "claim", claim)?;
        let reward = one(&report["claims"], "claim", claim)?;
        if job["assignmentReconciled"] != true
            || !job["index"].is_u64()
            || job["status"] != reward["status"]
            || !job["originalBlock"].is_string()
            || job["originalBlock"] != reward["originalBlock"]
            || (!reward["index"].is_null() && job["index"] != reward["index"])
        {
            return None;
        }
        Some(Self { job, reward, service: &report["serviceIncome"] })
    }

    fn original(self) -> Option<Vec<&'a Value>> {
        fields(self.job, &["index", "assignment", "close", "slot", "reservation", "originalBlock", "originalSha256"])
    }

    fn seat(self, report: &'a Value) -> Option<&'a Value> {
        let duty = &self.job["claimDuties"];
        let seat = &duty["reviewSeat"];
        if duty["claim"] != self.job["claim"] || duty["originalBlock"] != self.job["originalBlock"]
            || duty["stateParent"] != report["stateParent"] || duty["stateRoot"] != report["stateRoot"]
            || duty["stateDaa"] != report["stateParentDaa"] || seat["claim"] != duty["claim"]
            || seat["originalBlock"] != duty["originalBlock"] || seat["stateParent"] != duty["stateParent"]
            || seat["selectedVerifierCount"] != 1 || seat["selectedActor"] == seat["excludedMiner"]
            || seat["selectedActor"] == seat["excludedProducer"]
            || !["stateParent","selectedActor","excludedMiner","assignment"].iter().all(|&k| seat[k].is_string())
        {
            return None;
        }
        match seat["kind"].as_str()? {
            "minimalG14" if seat["selectedControl"].is_string() && seat["minerControl"].is_string()
                && seat["selectedControl"] != seat["minerControl"] && seat["selectedPanel"].is_string()
                && self.job["milestones"]["duty"]["g14"]["selectedPanel"] == seat["selectedPanel"]
                && self.job["milestones"]["duty"]["g14"]["allocation"] == seat["assignment"] => Some(seat),
            "g14" if self.job["milestones"]["duty"].is_null() => Some(seat),
            _ => None,
        }
    }

    fn approval(self) -> Option<Vec<&'a Value>> {
        let execution = &self.reward["gc2Execution"];
        let mut values = fields(execution, &["protocolProfile", "modelClass", "workKey"])?;
        // The minimal contract binds its own pair. The historical G14
        // fields can never complete a missing member of that pair.
        let minimal = &execution["minimalApproval"];
        if minimal.is_null() {
            values.extend(fields(execution, &["g14Block", "g14Approval"])?);
        } else {
            values.extend(fields(minimal, &["id", "acceptedBlock", "g14Approval", "gateCApproval"])?);
        }
        Some(values)
    }

    fn final_receipt(self) -> Option<Vec<&'a Value>> {
        fields(self.job, &["finalMarker", "finalDaa"])
    }

    fn award(self) -> Option<Vec<&'a Value>> {
        let e = &self.reward["selectedEconomics"];
        if self.reward["status"] != "awarded"
            || e["claim"] != self.job["claim"]
            || e["reservation"] != self.job["reservation"]
            || e["close"] != self.job["close"]
            || e["slot"] != self.job["slot"]
            || e["awardBlock"] != self.reward["awardBlock"]
        {
            return None;
        }
        let mut values = fields(e, &["model", "work", "awardBlock", "sourceBlock"])?;
        values.extend(fields(self.reward, &["awardSompi", "positionAtoms", "payout"])?);
        Some(values)
    }

    fn custody(self) -> Option<Vec<&'a Value>> {
        let row = &self.reward["selectedEconomics"]["deferredCustody"];
        fields(row, &["phase", "maturityCommitted"])?;
        Some(vec![row])
    }

    fn maturity(self) -> Option<Vec<&'a Value>> {
        let custody = &self.reward["selectedEconomics"]["deferredCustody"];
        // Immediate issuance has its own maturity record, without a lock.
        let row = if custody.is_object() { custody } else { &self.reward["gc2Settlement"] };
        fields(row, &["maturityBlock", "maturityDaa"])
    }

    fn payment(self) -> Option<Payment<'a>> {
        let claim = self.job["claim"].as_str()?;
        let share = one(&self.service["claims"], "claim", claim)?;
        let payment = one(&self.service["verifiedPayments"], "incomeId", share["incomeId"].as_str()?)?;
        let contribution = one(&payment["contributions"], "claim", claim)?;
        let terms = &self.reward["selectedEconomics"];
        if share["status"] != "paymentVerified"
            || share["sourceLive"] != payment["sourceLive"]
            || contribution["work"] != terms["work"]
            || contribution["awardBlock"] != terms["awardBlock"]
            || contribution["serviceSompi"] != share["allocatedSompi"]
            || ["importEpoch", "virtualGeneration", "nativePostStateRoot"].iter().any(|&k| self.service[k] != payment[k])
        {
            return None;
        }
        Some(Payment { share, payment, contribution, terms, service: self.service })
    }
}

#[derive(Clone, Copy)]
struct Payment<'a> {
    share: &'a Value,
    payment: &'a Value,
    contribution: &'a Value,
    terms: &'a Value,
    service: &'a Value,
}

impl<'a> Payment<'a> {
    fn receipt(self) -> Option<Vec<&'a Value>> {
        let mut values = fields(
            self.payment,
            &[
                "incomeId",
                "allocationBlock",
                "allocationRoot",
                "paymentBlock",
                "paymentAcceptingBlock",
                "transactionId",
                "index",
                "outputSompi",
                "sourceLive",
            ],
        )?;
        values.extend(fields(self.contribution, &["serviceSompi", "fundingTransactionId", "fundingIndex"])?);
        Some(values)
    }

    fn spend_window(self) -> Option<Vec<&'a Value>> {
        fields(self.payment, &["coinbaseMaturityDaa", "maturityFloorReached"])
    }

    fn nominated(self) -> Option<&'a Value> {
        let offer = self.share["verifiedSuccessor"].as_str()?;
        let spend = &self.payment["directSpend"];
        (self.payment["sourceLive"] == false
            && self.share["requestedSuccessor"] == offer
            && spend["offer"] == offer
            && spend["class"] == self.terms["model"])
            .then_some(spend)
    }

    fn reinvestment(self) -> Option<Vec<&'a Value>> {
        fields(
            self.nominated()?,
            &[
                "offer",
                "job",
                "rewardReservation",
                "transactionId",
                "carrierBlock",
                "carrierDaa",
                "acceptingBlock",
                "acceptingDaa",
                "feeSompi",
                "changeIndex",
                "changeSompi",
                "changeLive",
            ],
        )
    }

    fn parent(self) -> Option<Vec<&'a Value>> {
        let cut = &self.service["successorCut"];
        if cut["committingBlock"] != self.service["selectedBlock"]
            || cut["selectedDaa"] != self.service["selectedDaa"]
            || cut["importEpoch"] != self.service["importEpoch"]
            || cut["virtualGeneration"] != self.service["virtualGeneration"]
        {
            return None;
        }
        fields(cut, &["observedParent", "observedParentDaa", "committedRoot", "stateRoot"])
    }

    fn successor(self) -> Option<Value> {
        let spend = self.nominated()?;
        let terms = &spend["successorTerms"];
        let next = &spend["successorObservation"];
        let cut = &self.service["successorCut"];
        self.parent()?;
        if [
            "committingBlock",
            "observedParent",
            "observedParentDaa",
            "committedRoot",
            "stateRoot",
            "importEpoch",
            "virtualGeneration",
        ]
        .iter()
        .any(|&k| cut[k].is_null() || next[k] != cut[k])
            || next["offer"] != spend["offer"]
            || next["job"].is_null()
            || next["job"] != terms["staticJobId"]
            || next["rewardReservation"] != spend["rewardReservation"]
            || !next["phase"]["kind"].is_string()
        {
            return None;
        }
        let mut observation = next.clone();
        without_local_counters(&mut observation);
        Some(observation)
    }
}

fn service_cut(report: &Value) -> Option<Vec<&Value>> {
    let s = &report["serviceIncome"];
    if s["status"] != "observed"
        || !published(s)
        || s["importEpoch"] != report["importEpoch"]
        || (s["selectedBlock"] == report["sink"] && s["virtualGeneration"] != report["virtualGeneration"])
    {
        return None;
    }
    fields(s, &["recipient", "selectedBlock", "selectedDaa", "nativePostStateRoot"])
}

fn after<T: PartialEq>(previous: &str, rows: [Option<T>; 3]) -> &'static str {
    if previous == SAME { compare(rows) } else { UNKNOWN }
}

pub(super) fn by_claim(reports: [&Value; 3]) -> Vec<Value> {
    let claims: BTreeSet<_> = reports
        .iter()
        .flat_map(|r| r["seriesJobs"].as_array().into_iter().flatten())
        .filter_map(|job| job["claim"].as_str())
        .collect();
    let cut = if reports.iter().all(|r| r["serviceIncome"].is_null()) {
        NOT_REQUESTED
    } else {
        match compare(reports.map(service_cut)) {
            DIFFERENT => MOVED,
            status => status,
        }
    };
    claims
        .into_iter()
        .map(|claim| {
            let selected = reports.map(|r| Selected::read(r, claim));
            let original = compare(selected.map(|row| row.and_then(Selected::original)));
            let seat = after(original, std::array::from_fn(|i| selected[i].and_then(|row| row.seat(reports[i]))));
            let approval = after(original, selected.map(|row| row.and_then(Selected::approval)));
            let final_receipt = after(original, selected.map(|row| row.and_then(Selected::final_receipt)));
            let award = after(final_receipt, selected.map(|row| row.and_then(Selected::award)));
            let custody = after(award, selected.map(|row| row.and_then(Selected::custody)));
            let maturity = after(award, selected.map(|row| row.and_then(Selected::maturity)));
            let payments = selected.map(|row| row.and_then(Selected::payment));
            let payment = if cut != SAME { cut } else { after(award, payments.map(|p| p.and_then(Payment::receipt))) };
            let window = after(payment, payments.map(|p| p.and_then(Payment::spend_window)));
            let reinvestment = after(payment, payments.map(|p| p.and_then(Payment::reinvestment)));
            let next = match after(reinvestment, payments.map(|p| p.and_then(Payment::parent))) {
                SAME => compare(payments.map(|p| p.and_then(Payment::successor))),
                DIFFERENT => MOVED,
                _ => UNKNOWN,
            };
            let states = [original, seat, approval, final_receipt, award, custody, maturity, payment, window, reinvestment, next];
            let retry = if states.contains(&DIFFERENT) {
                Some("reconcile-same-claim-and-original-receipts")
            } else if states.contains(&MOVED) {
                Some("repeat-three-pinned-reads")
            } else if original == UNKNOWN {
                Some("recheck-original-and-selected-assignment")
            } else if award == SAME && payment == UNKNOWN {
                Some("repeat-service-review")
            } else if reinvestment == SAME && next == UNKNOWN {
                Some("observe-same-successor-original")
            } else {
                None
            };
            json!({"claim":claim,"original":original,"reviewSeat":seat,"selectedVerifierCount":(seat == SAME).then_some(1),
                "approval":approval,"final":final_receipt,"award":award,
                "deferredCustody":custody,"maturity":maturity,"servicePayment":payment,"paymentMaturity":window,
                "directReinvestment":reinvestment,"successorProgress":next,"comparisonResumeCondition":retry})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::super::progress;
    use super::*;

    // Use the normal join before entering the three-reader comparison.
    fn observed(clock: u64) -> Value {
        let epoch = clock.to_string();
        let version = (clock + 5).to_string();
        let mut jobs = Vec::new();
        let mut rewards = Vec::new();
        let mut shares = Vec::new();
        let mut contributions = Vec::new();
        for (index, claim) in ["a", "b"].into_iter().enumerate() {
            let nominated = (index == 0).then_some("offer");
            jobs.push(json!({"index":index,"assignment":claim,"assignmentReconciled":true,
                "claim":claim,"originalBlock":"orig","originalSha256":claim,"status":"awarded",
                "close":"close","slot":index,"reservation":claim,"finalMarker":claim,"finalDaa":"10"}));
            rewards.push(json!({"claim":claim,"index":index,"originalBlock":"orig","status":"awarded",
                "awardBlock":"award","awardSompi":"9007199254740993","positionAtoms":"8","payout":"miner",
                "gc2Execution":{"protocolProfile":"profile","modelClass":claim,"workKey":claim,
                    "minimalApproval":{"id":"approval","acceptedBlock":"approved","g14Approval":"one","gateCApproval":"two"}},
                "selectedEconomics":{"claim":claim,"reward":claim,"close":"close","slot":index,
                    "reservation":claim,"work":claim,"model":claim,"awardBlock":"award","sourceBlock":"source",
                    "deferredCustody":{"phase":"matured","maturityBlock":"maturity","maturityDaa":"19","maturityCommitted":true}}}));
            shares.push(json!({"claim":claim,"status":"paymentVerified","allocatedSompi":"11",
                "incomeId":"pool","sourceLive":false,"requestedSuccessor":nominated,"verifiedSuccessor":nominated}));
            contributions.push(json!({"claim":claim,"work":claim,"awardBlock":"award","serviceSompi":"11",
                "fundingTransactionId":claim,"fundingIndex":0}));
        }
        let cut = json!({"committingBlock":"later","selectedDaa":"35","observedParent":"previous","observedParentDaa":"34",
            "committedRoot":"header","stateRoot":"inner","importEpoch":epoch,"virtualGeneration":version});
        let mut next = cut.clone();
        next.as_object_mut().unwrap().extend(
            json!({"job":"static","offer":"offer","rewardReservation":"next",
            "phase":{"kind":"queued"},"waitReason":"job-queued"})
            .as_object()
            .unwrap()
            .clone(),
        );
        let spend = json!({"offer":"offer","job":"job","class":"a","rewardReservation":"next","carrierBlock":"carrier","carrierDaa":"29",
            "acceptingBlock":"accept","acceptingDaa":"30","transactionId":"spend","feeSompi":"1","changeIndex":0,"changeSompi":"2",
            "changeLive":true,"successorTerms":{"offer":"offer","job":"job","staticJobId":"static","reservation":"next"},
            "successorObservation":next});
        let service = json!({"status":"observed","claims":shares,"recipient":"recipient","selectedBlock":"later",
            "selectedDaa":"35","nativePostStateRoot":"native","importEpoch":epoch,"virtualGeneration":version,
            "successorCut":cut,"verifiedPayments":[{"incomeId":"pool","contributions":contributions,"transactionId":"payment",
                "index":1,"paymentAcceptingBlock":"paid","paymentBlock":"block","allocationBlock":"allocation","allocationRoot":"root",
                "outputSompi":"22","sourceLive":false,"coinbaseMaturityDaa":"25","maturityFloorReached":true,"directSpend":spend,
                "nativePostStateRoot":"native","importEpoch":epoch,"virtualGeneration":version}]});
        progress::attach(&mut jobs, &rewards, Some(&service)).unwrap();
        json!({"profileChecked":true,"genesis":"chain","seriesManifest":"manifest","activeInputProfile":"paid",
            "sink":"tip","stateParent":"parent","stateParentDaa":"22","stateRoot":"header","innerStateRoot":"inner",
            "importEpoch":epoch,"virtualGeneration":clock.to_string(),"seriesJobs":jobs,"claims":rewards,"serviceIncome":service})
    }

    #[test]
    fn three_readers_of_one_seat_are_never_three_verifiers() {
        let mut a = observed(1);
        a["seriesJobs"][0]["claimDuties"] = json!({"stateParent":"parent","stateRoot":"header","stateDaa":"22",
            "claim":"a","originalBlock":"orig","reviewSeat":{"kind":"g14","stateParent":"parent","claim":"a",
            "originalBlock":"orig","assignment":"draw","selectedActor":"reviewer","excludedMiner":"miner",
            "selectedVerifierCount":1}});
        let rows = by_claim([&a,&a,&a]);
        assert_eq!(rows[0]["reviewSeat"], SAME);
        assert_eq!(rows[0]["selectedVerifierCount"], 1);
        assert!(rows[1]["selectedVerifierCount"].is_null());
        let mut m = a.clone();
        let job = &mut m["seriesJobs"][0];
        job["claimDuties"]["reviewSeat"] = json!({"kind":"minimalG14","stateParent":"parent","claim":"a",
            "originalBlock":"orig","assignment":"draw","selectedActor":"reviewer","excludedMiner":"miner",
            "selectedVerifierCount":1,"selectedControl":"other","minerControl":"group","selectedPanel":"panel"});
        job["milestones"]["duty"] = json!({"g14":{"selectedPanel":"panel","allocation":"draw"}});
        assert_eq!(by_claim([&m,&m,&m])[0]["selectedVerifierCount"], 1);
        m["seriesJobs"][0]["milestones"]["duty"]["g14"]["allocation"] = json!("replaced");
        assert!(by_claim([&m,&m,&m])[0]["selectedVerifierCount"].is_null());
        for (key,value,status) in [("selectedActor","other",DIFFERENT),("selectedActor","miner",UNKNOWN),
            ("claim","b",UNKNOWN),("stateParent","another",UNKNOWN)] {
            let mut c = a.clone();
            c["seriesJobs"][0]["claimDuties"]["reviewSeat"][key] = json!(value);
            let result = by_claim([&a,&a,&c]);
            assert_eq!(result[0]["reviewSeat"], status);
            assert!(result[0]["selectedVerifierCount"].is_null());
        }
    }

    fn comparison(c: &Value) -> Value {
        super::super::compare([&observed(1), &observed(2), c])
    }

    #[test]
    fn three_readers_bind_the_shared_payment_but_only_the_nominated_successor() {
        let mut c = observed(3);
        c["serviceIncome"]["claims"].as_array_mut().unwrap().reverse();
        c["claims"].as_array_mut().unwrap().reverse();
        c["seriesJobs"].as_array_mut().unwrap().reverse();
        c["serviceIncome"]["verifiedPayments"][0]["contributions"].as_array_mut().unwrap().reverse();
        let result = comparison(&c);
        let rows = &result["claimProgress"];
        for row in rows.as_array().unwrap() {
            for key in ["original", "approval", "final", "award", "deferredCustody", "maturity", "servicePayment"] {
                assert_eq!(row[key], SAME, "{key}");
            }
        }
        assert_eq!(rows[0]["claim"], "a");
        assert_eq!(rows[0]["paymentMaturity"], SAME);
        assert_eq!(rows[0]["directReinvestment"], SAME);
        assert_eq!(rows[0]["successorProgress"], SAME);
        assert_eq!(rows[1]["claim"], "b");
        assert_eq!(rows[1]["directReinvestment"], UNKNOWN);
        assert_eq!(rows[1]["successorProgress"], UNKNOWN);
        let payment = &mut c["serviceIncome"]["verifiedPayments"][0];
        payment["directSpend"]["successorObservation"]["phase"]["kind"] = json!("unexecuted");
        let result = comparison(&c);
        assert_eq!(result["claimProgress"][0]["successorProgress"], DIFFERENT);
        assert_eq!(result["claimProgress"][0]["directReinvestment"], SAME);
        assert_eq!(result["claimProgress"][1]["successorProgress"], UNKNOWN);
    }

    #[test]
    fn claim_comparison_separates_dropped_bodies_moving_service_and_legacy_issuance() {
        let mut c = observed(3);
        c["claims"][0]["selectedEconomics"]["deferredCustody"] = Value::Null;
        c["claims"][0]["gc2Settlement"] = json!({"maturityBlock":"maturity","maturityDaa":"19"});
        c["claims"][1]["awardSompi"] = json!("9007199254740992");
        let result = comparison(&c);
        let rows = &result["claimProgress"];
        assert_eq!(rows[0]["deferredCustody"], UNKNOWN);
        assert_eq!(rows[0]["maturity"], SAME);
        assert_eq!(rows[1]["award"], DIFFERENT);
        assert_eq!(rows[1]["maturity"], UNKNOWN);
        assert_eq!(rows[1]["servicePayment"], UNKNOWN);
        c["serviceIncome"]["selectedBlock"] = json!("descendant");
        let result = comparison(&c);
        assert_eq!(result["claimProgress"][0]["servicePayment"], MOVED);
        assert_eq!(result["claimProgress"][0]["award"], SAME);
        c["stateRoot"] = json!("other");
        assert!(comparison(&c).get("claimProgress").is_none());
        let mut c = observed(3);
        c["seriesJobs"][0]["assignmentReconciled"] = json!(false);
        assert_eq!(comparison(&c)["claimProgress"][0]["original"], UNKNOWN);
        assert_eq!(comparison(&c)["claimProgress"][1]["original"], SAME);
    }

    #[test]
    fn missing_maturity_or_successor_parent_never_erases_an_independent_receipt() {
        let mut c = observed(3);
        c["serviceIncome"]["verifiedPayments"][0]["coinbaseMaturityDaa"] = Value::Null;
        c["serviceIncome"]["successorCut"] = Value::Null;
        let result = comparison(&c);
        let row = &result["claimProgress"][0];
        assert_eq!(row["maturity"], SAME);
        assert_eq!(row["paymentMaturity"], UNKNOWN);
        assert_eq!(row["servicePayment"], SAME);
        assert_eq!(row["directReinvestment"], SAME);
        assert_eq!(row["successorProgress"], UNKNOWN);
        assert_eq!(row["comparisonResumeCondition"], "observe-same-successor-original");
        c["serviceIncome"] = Value::Null;
        let reports = [&c; 3];
        let rows = by_claim(reports);
        assert_eq!(rows[0]["servicePayment"], NOT_REQUESTED);
        assert!(rows[0]["comparisonResumeCondition"].is_null());
    }

    #[test]
    fn claim_comparison_never_combines_partial_peers_or_reuses_a_prior_clock() {
        for pointer in [
            "/serviceIncome/importEpoch",
            "/serviceIncome/verifiedPayments/0/virtualGeneration",
            "/serviceIncome/verifiedPayments/0/contributions/0/fundingTransactionId",
        ] {
            let mut c = observed(3);
            *c.pointer_mut(pointer).unwrap() = Value::Null;
            assert_eq!(comparison(&c)["claimProgress"][0]["servicePayment"], UNKNOWN, "{pointer}");
        }
        let mut c = observed(3);
        c["serviceIncome"]["successorCut"]["stateRoot"] = json!("other");
        assert_eq!(comparison(&c)["claimProgress"][0]["successorProgress"], MOVED);
        let mut c = observed(3);
        c["serviceIncome"]["verifiedPayments"][0]["directSpend"]["successorObservation"]["importEpoch"] = json!("2");
        assert_eq!(comparison(&c)["claimProgress"][0]["successorProgress"], UNKNOWN);
        let mut c = observed(3);
        let duplicate = c["serviceIncome"]["claims"][0].clone();
        c["serviceIncome"]["claims"].as_array_mut().unwrap().push(duplicate);
        assert_eq!(comparison(&c)["claimProgress"][0]["servicePayment"], UNKNOWN);
        let mut c = observed(3);
        c["claims"][0]["gc2Execution"]["minimalApproval"]["gateCApproval"] = Value::Null;
        assert_eq!(comparison(&c)["claimProgress"][0]["approval"], UNKNOWN);
        let mut d = observed(1);
        d["claims"][0]["originalBlock"] = Value::Null;
        assert_eq!(by_claim([&c, &d, &observed(2)])[0]["award"], UNKNOWN);
    }
}
