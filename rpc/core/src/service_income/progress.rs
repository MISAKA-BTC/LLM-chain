//! Local, read-only projection of a checked service payment and optional
//! direct successor. Never copy deadlines from one Job onto another.
use super::{bad, number, receipt::Output};
use kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1;
use serde_json::{Value, json};
use std::io;

pub fn successor_terms(offer: &JobOfferV1) -> io::Result<Value> {
    let review = offer.review.as_ref().ok_or_else(bad)?;
    Ok(json!({
        "offer":offer.id(), "job":offer.job.job, "staticJobId":offer.job.id(),
        "reservation":offer.reward_reservation(), "candidateSnapshot":review.candidate_snapshot,
        "originalDeadlineDaa":review.original_deadline_daa.to_string(),
        "originalDeadlineMs":review.original_deadline_ms.to_string(),
        "feeFinalizationDaa":review.fee_finalization_daa.to_string(),
        "deadlineExclusiveDaa":offer.job.deadline_exclusive_daa.to_string(),
        "quoteDeadlineDaa":offer.job.quote.deadline.to_string()
    }))
}

pub(super) fn selected(doc: &Value, source: Output, age: u64, terms: Value) -> io::Result<Value> {
    let row = &doc["state"];
    let d = &row["directSpend"];
    let selected = number(&doc["selectedDaa"])?;
    let eligible = source.daa.checked_add(age);
    let reached = eligible.map(|floor| selected >= floor);
    if source.live != terms.is_null()
        || source.live != d.is_null()
        || (!source.live
            && (terms["job"] != d["job"]
                || terms["offer"] != d["offer"]
                || terms["reservation"] != d["acceptedOffer"]["rewardReservation"]))
    {
        return Err(bad());
    }
    let (reason, resume) = if !source.live {
        ("successor-accepted", "observe-same-successor-original")
    } else if reached.is_none() {
        ("payment-maturity-unknown", "verify-original-maturity-contract")
    } else if reached == Some(false) {
        ("payment-maturity", "recheck-same-output-at-maturity")
    } else {
        ("wallet-unobserved", "review-same-output-in-wallet")
    };
    Ok(json!({"version":1,"claim":row["claim"],"work":row["work"],"reservation":row["reservation"],
        "awardBlock":row["awardBlock"],"allocationBlock":row["allocationBlock"],"incomeId":row["incomeId"],
        "serviceSompi":row["serviceSompi"],"paymentAcceptingBlock":row["paymentAcceptingBlock"],
        "recipient":row["recipient"], "transactionId":source.point.transaction_id, "index":source.point.index,
        "outputSompi":source.amount.to_string(),"paymentUtxoDaa":source.daa.to_string(),"coinbaseMaturityDaa":eligible.map(|n|n.to_string()),
        "maturityFloorReached":reached,"sourceLive":source.live,"sourceSelectable":null,
        "reinvestmentTransaction":d["transactionId"],"successor":terms,
        "successorAcceptingBlock":d["acceptingBlock"],"successorAcceptingDaa":d["acceptingDaa"],
        "waitReason":reason,"resumeCondition":resume,"spendingAuthorized":false}))
}

/// A browser's ordinary selectability cannot authorize Job funding. Only
/// include a native selection verdict if that exact wallet provided it.
pub fn wallet(progress: &mut Value, review: &Value) {
    if progress["sourceLive"] != true {
        return;
    }
    let coin = &review["sourceWallet"];
    let (reason, resume) = if coin["pendingSpend"] == true || coin["walletOutgoing"] == true {
        ("payment-spend-pending", "reconcile-original-spend")
    } else if coin["bonded"] == true || coin["reserved"] == true || coin["palwLockedOrReserved"] == true {
        ("payment-reserved", "reconcile-original-reservation")
    } else if progress["maturityFloorReached"].is_null() {
        ("payment-maturity-unknown", "verify-original-maturity-contract")
    } else if coin["mature"] == false || progress["maturityFloorReached"] == false {
        ("payment-maturity", "recheck-same-output-at-maturity")
    } else if review["sourceSelectable"] == true {
        ("job-review-required", "review-funding-and-signed-successor-terms")
    } else {
        ("job-funding-unverified", "review-same-output-in-native-wallet")
    };
    progress["sourceSelectable"] = review["sourceSelectable"].clone();
    progress["waitReason"] = json!(reason);
    progress["resumeCondition"] = json!(resume);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};

    fn output(live: bool) -> Output {
        Output {
            point: TransactionOutpoint::new(Hash64::from_u64_word(4), 1),
            amount: 9007199254741000,
            daa: 9007199254740993,
            coinbase: true,
            live,
        }
    }
    #[test]
    fn pooled_income_keeps_share_and_maturity_separate_from_wallet_selection() {
        let mut doc = json!({"selectedDaa":"9007199254740994","state":{"directSpend":null,"serviceSompi":"7"}});
        let mut progress = selected(&doc, output(true), 2, Value::Null).unwrap();
        assert_eq!(progress["serviceSompi"], "7");
        assert_eq!(progress["outputSompi"], "9007199254741000");
        assert_eq!(progress["coinbaseMaturityDaa"], "9007199254740995");
        assert_eq!(progress["waitReason"], "payment-maturity");
        assert!(progress["sourceSelectable"].is_null());
        wallet(&mut progress, &json!({"sourceWallet":{"reserved":true},"sourceSelectable":false}));
        assert_eq!(progress["waitReason"], "payment-reserved");
        doc["selectedDaa"] = json!("9007199254740995");
        let mut progress = selected(&doc, output(true), 2, Value::Null).unwrap();
        wallet(&mut progress, &json!({"sourceWallet":{"mature":true,"ordinaryWalletSelectable":true}}));
        assert!(progress["sourceSelectable"].is_null());
        assert_eq!(progress["waitReason"], "job-funding-unverified");
        assert_eq!(progress["spendingAuthorized"], false);
        let overflow = selected(&doc, output(true), u64::MAX, Value::Null).unwrap();
        assert!(overflow["maturityFloorReached"].is_null());
        assert_eq!(overflow["waitReason"], "payment-maturity-unknown");
    }

    #[test]
    fn direct_spend_requires_same_job_offer_and_reservation() {
        let doc = json!({"selectedDaa":"9007199254741010","state":{"directSpend":{
            "job":"job","offer":"offer","acceptedOffer":{"rewardReservation":"reserve"}}}});
        let mut terms = json!({"job":"job","offer":"offer","reservation":"reserve","originalDeadlineDaa":"9007199254741099"});
        let progress = selected(&doc, output(false), 2, terms.clone()).unwrap();
        assert_eq!(progress["successor"]["originalDeadlineDaa"], "9007199254741099");
        assert_eq!(progress["waitReason"], "successor-accepted");
        assert!(selected(&doc, output(true), 2, terms.clone()).is_err());
        assert!(selected(&doc, output(false), 2, Value::Null).is_err());
        for key in ["job", "offer", "reservation"] {
            let original = terms[key].take();
            terms[key] = json!("other");
            assert!(selected(&doc, output(false), 2, terms.clone()).is_err());
            terms[key] = original;
        }
    }
}
