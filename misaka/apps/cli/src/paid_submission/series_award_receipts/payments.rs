//! One read-only projection per review. A claim earns a share; one indivisible
//! output may cover several shares, including ones outside this miner series.
use super::{CliError, CliResult, Hash64, Value, error, json, wallet, worker_sink};
use kaspa_consensus_core::{palw_autonomous_income::ServiceIncomeEventV1, palw_state_v2::PalwChainStateV2};
use misaka_palw_sdk::service_income::{Income, Query, read_service_income, unique_live_payments};
use std::collections::{BTreeMap, HashMap};

pub(super) struct Review {
    recipient: Hash64,
    successors: BTreeMap<Hash64, Hash64>,
    awards: BTreeMap<Hash64, Option<Allocation>>,
}

#[derive(Clone, Copy)]
struct Allocation {
    event: ServiceIncomeEventV1,
    model: Hash64,
    reservation: Hash64,
}

fn id(raw: &str) -> Result<Hash64, CliError> {
    raw.parse::<Hash64>()
        .ok()
        .filter(|id| *id != Hash64::default() && id.to_string() == raw)
        .ok_or_else(|| error("expected a nonzero canonical service Claim or offer ID"))
}

impl Review {
    pub(super) fn new(recipient: Option<Hash64>, raw: &[String], jobs: usize) -> Result<Option<Self>, CliError> {
        if raw.len() > jobs || (recipient.is_none() && !raw.is_empty()) {
            return Err(error("service successors require a recipient and at most one reference per Claim"));
        }
        let Some(recipient) = recipient else { return Ok(None) };
        if recipient == Hash64::default() {
            return Err(error("empty service recipient"));
        }
        let mut successors = BTreeMap::new();
        for pair in raw {
            let (claim, offer) = pair.split_once('=').ok_or_else(|| error("expected CLAIM=OFFER"))?;
            let (claim, offer) = (id(claim)?, id(offer)?);
            if claim == offer || successors.insert(claim, offer).is_some() {
                return Err(error("duplicate or self-referential service Claim"));
            }
        }
        Ok(Some(Self { recipient, successors, awards: BTreeMap::new() }))
    }

    pub(super) fn award(
        &mut self,
        state: &PalwChainStateV2,
        claim: Hash64,
        model: Hash64,
        reservation: Hash64,
        work: Hash64,
        block: Hash64,
    ) -> CliResult {
        let event = state.moe3_service_income_event(claim, self.recipient).map_err(error)?;
        if let Some(e) = event
            && (e.claim != claim
                || e.recipient != self.recipient
                || e.work != work
                || e.award != block
                || state.moe3_issued_funding(claim).is_none_or(|f| f.outpoint != e.original_funding))
        {
            return Err(error("service allocation differs from the selected award or its funding"));
        }
        self.awards.insert(claim, event.map(|event| Allocation { event, model, reservation }));
        Ok(())
    }

    pub(super) async fn inspect(
        &self,
        node: &wallet::NodeView,
        award_tip: Hash64,
        parent: Hash64,
        root: Hash64,
    ) -> Result<Value, CliError> {
        for _ in 0..2 {
            let tip = worker_sink(node).await?;
            // The signed awards are pinned to an older committed state. A
            // fresher payment publication may only extend that same branch.
            super::super::super::selected_carriage_header(node, award_tip, parent, root).await?;
            let result = self.publication(node, tip).await;
            if worker_sink(node).await? == tip {
                return result;
            }
        }
        // Never discard a verified award or emit stale UTXOs just because
        // several EXEC blocks advanced while walking the service history.
        Ok(json!({"recipient":self.recipient,"status":"publicationChanged","selectedBlock":null,
            "verifiedPayments":null,"verifiedLivePaymentIds":null,"claims":null,"readOnly":true,
            "spendingAuthorized":false,"resumeCondition":"repeat-service-review"}))
    }

    async fn publication(&self, node: &wallet::NodeView, tip: Hash64) -> Result<Value, CliError> {
        // Query explicit spends first. A single accepted carrier can spend a
        // whole pool. Its fee and change must be reported once for the pool.
        let mut incomes: Vec<Income> = vec![];
        let mut covered = HashMap::new();
        for spent in [true, false] {
            for (&claim, &allocation) in &self.awards {
                let Some(allocation) = allocation else { continue };
                let successor = self.successors.get(&claim).copied();
                if spent != successor.is_some() || covered.contains_key(&claim) {
                    continue;
                }
                let q = Query { tip, claim, recipient: self.recipient, successor };
                // Missing history, an outstanding debit, a spent payment with
                // no nominated offer and invalid RPC evidence all remain
                // unverified. None is evidence that the recipient earned zero.
                let Ok(income) = read_service_income(&node.client, &node.params, q).await else {
                    if worker_sink(node).await? != tip {
                        return Err(error("service income publication moved"));
                    }
                    continue;
                };
                let row = &income.document()["state"];
                if row["claim"] != json!(claim)
                    || row["reservation"] != json!(allocation.reservation)
                    || row["class"] != json!(allocation.model)
                {
                    return Err(error("service payment refers to a different selected reservation or model"));
                }
                self.bind(row, &mut covered)?;
                incomes.push(income);
            }
        }
        let live = unique_live_payments(&incomes).map_err(error)?;
        if let Some(first) = incomes.first() {
            // unique_live_payments already requires the same import epoch,
            // generation, DAA and native root for the entire group.
            first.recheck(&node.client, &node.params).await.map_err(error)?;
        }
        let mut claims = Vec::new();
        for (&claim, &allocation) in &self.awards {
            let verified = covered.get(&claim);
            claims.push(json!({"claim":claim,
                "status":if verified.is_some() {"paymentVerified"} else if allocation.is_some() {"paymentUnverified"} else {"allocationUnobserved"},
                "allocatedSompi":allocation.map(|a|a.event.sompi.to_string()),"incomeId":verified}));
        }
        let outputs = incomes.iter().map(payment).collect::<Vec<_>>();
        let unresolved = self
            .successors
            .iter()
            .filter(|(claim, _)| !covered.contains_key(*claim))
            .map(|(claim, offer)| json!({"claim":claim,"offer":offer}))
            .collect::<Vec<_>>();
        Ok(json!({"recipient":self.recipient,"status":"observed","selectedBlock":tip,"claims":claims,"verifiedPayments":outputs,
            "unverifiedSuccessors":unresolved,"readOnly":true,"spendingAuthorized":false,
            "verifiedLivePaymentIds":incomes.iter().filter(|i|live.contains(&i.source()))
                .map(|i|&i.document()["state"]["incomeId"]).collect::<Vec<_>>()}))
    }

    // Reconcile every local contribution, including pooled ones for which a
    // separate RPC read would otherwise fail once their output was spent.
    fn bind(&self, row: &Value, covered: &mut HashMap<Hash64, Hash64>) -> CliResult {
        let income = id(row["incomeId"].as_str().unwrap_or_default())?;
        let mut matched = false;
        for item in row["contributions"].as_array().ok_or_else(|| error("missing service contributions"))? {
            let claim = id(item["claim"].as_str().unwrap_or_default())?;
            let Some(allocation) = self.awards.get(&claim) else { continue };
            let a = allocation.ok_or_else(|| error("payment precedes this Claim's selected allocation"))?;
            let e = a.event;
            if row["recipient"] != json!(e.recipient)
                || row["protocolProfile"] != json!(e.protocol_profile)
                || row["allocationBlock"] != json!(e.allocated_at)
                || row["allocationDaa"] != e.allocated_daa.to_string()
                || item["work"] != json!(e.work)
                || item["awardBlock"] != json!(e.award)
                || item["serviceSompi"] != e.sompi.to_string()
                || item["fundingTransactionId"] != json!(e.original_funding.transaction_id)
                || item["fundingIndex"] != e.original_funding.index
                || self.successors.get(&claim).is_some_and(|offer| {
                    row["directSpend"]["offer"] != json!(offer) || row["directSpend"]["acceptedOffer"]["class"] != json!(a.model)
                })
            {
                return Err(error("pooled payment differs from the selected service allocation or nominated Job"));
            }
            if covered.insert(claim, income).is_some() {
                return Err(error("duplicate service contribution in the miner series"));
            }
            matched |= row["claim"] == json!(claim);
        }
        if !matched {
            return Err(error("requested Claim missing from the selected payment"));
        }
        Ok(())
    }
}

fn payment(income: &Income) -> Value {
    let doc = income.document();
    let row = &doc["state"];
    let spend = &row["directSpend"];
    json!({"incomeId":row["incomeId"], "allocationBlock":row["allocationBlock"], "allocationRoot":row["allocationRoot"],
        "paymentBlock":row["paymentBlock"],"paymentAcceptingBlock":row["paymentAcceptingBlock"],
        "transactionId":row["transactionId"], "index":row["index"],"outputSompi":income.source().amount.to_string(),
        "sourceLive":income.source().live, "contributions":row["contributions"],
        "nativePostStateRoot":doc["nativePostStateRoot"],"importEpoch":doc["importEpoch"],"virtualGeneration":doc["virtualGeneration"],
        "directSpend":income.change().map(|change|json!({"offer":spend["offer"],"job":spend["job"],
            "class":spend["acceptedOffer"]["class"],"carrierBlock":spend["carrierBlock"],"acceptingBlock":spend["acceptingBlock"],
            "transactionId":change.point.transaction_id,"changeIndex":change.point.index,
            "changeSompi":change.amount.to_string(),"changeLive":change.live,"feeSompi":spend["feeSompi"]}))})
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;
    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    #[test]
    fn successor_requests_are_explicit_bounded_and_claim_scoped() {
        let pair = format!("{}={}", h(1), h(2));
        assert!(Review::new(None, &[], 2).unwrap().is_none());
        assert!(Review::new(None, std::slice::from_ref(&pair), 1).is_err());
        assert!(Review::new(Some(h(3)), std::slice::from_ref(&pair), 0).is_err());
        for bad in ["".into(), format!("{}={}", h(2), h(2)), format!("{}={}", h(1), h(4)), format!("{}=0", h(5))] {
            assert!(Review::new(Some(h(3)), &[pair.clone(), bad], 2).is_err());
        }
    }

    #[test]
    fn one_spent_pool_binds_both_local_awards_and_one_offer_without_carrying_receipts_across_reorg() {
        let mut review = Review::new(Some(h(3)), &[format!("{}={}", h(1), h(4))], 2).unwrap().unwrap();
        let mut parts = vec![];
        for n in [1, 2, 20] {
            let event = ServiceIncomeEventV1 {
                claim: h(n),
                recipient: h(3),
                work: h(n + 10),
                award: h(n + 20),
                protocol_profile: h(31),
                allocated_at: h(32),
                allocated_daa: 9007199254740994,
                original_funding: TransactionOutpoint::new(h(n + 40), 0),
                sompi: n + 100,
            };
            if n != 20 {
                review.awards.insert(event.claim, Some(Allocation { event, model: h(5), reservation: h(n + 60) }));
            }
            parts.push(json!({"claim":event.claim,"awardBlock":event.award,"work":event.work,
                "serviceSompi":event.sompi.to_string(),"fundingIndex":0,"fundingTransactionId":event.original_funding.transaction_id}));
        }
        let row = json!({"incomeId":h(90),"recipient":h(3),"protocolProfile":h(31),
            "allocationBlock":h(32),"allocationDaa":"9007199254740994","claim":h(1),
            "directSpend":{"offer":h(4),"acceptedOffer":{"class":h(5)}},"contributions":parts});
        let mut covered = HashMap::new();
        review.bind(&row, &mut covered).unwrap();
        assert_eq!(covered, HashMap::from([(h(1), h(90)), (h(2), h(90))]));
        assert!(review.bind(&row, &mut covered).is_err());
        for field in ["work", "awardBlock", "serviceSompi", "fundingIndex", "fundingTransactionId"] {
            let mut changed = row.clone();
            changed["contributions"][1][field] = json!(null);
            assert!(review.bind(&changed, &mut HashMap::new()).is_err());
        }
        let mut changed = row.clone();
        changed["directSpend"]["offer"] = json!(h(6));
        assert!(review.bind(&changed, &mut HashMap::new()).is_err());
        review.awards.insert(h(2), None);
        assert!(review.bind(&row, &mut HashMap::new()).is_err());
    }
}
