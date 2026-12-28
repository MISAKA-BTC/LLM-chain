//! One read-only projection per review. A claim earns a share; one indivisible
//! output may cover several shares, including ones outside this miner series.
use super::{CliError, CliResult, Hash64, Value, error, json, wallet, worker_sink};
use kaspa_consensus_core::{
    palw_autonomous_income::ServiceIncomeEventV1, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::PalwChainStateV2,
};
use misaka_palw_sdk::service_income::{Income, Query, read_service_income, unique_live_payments};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) struct Review {
    recipient: Hash64,
    successors: BTreeMap<Hash64, Hash64>,
    awards: BTreeMap<Hash64, Option<Allocation>>,
    deferred: HashSet<Hash64>,
    // Recipient is fixed by this review. Each allocation block drains to
    // one indivisible output, including across different model classes.
    origins: HashMap<Hash64, Origin>,
}

#[derive(Default)]
struct Origin {
    local_shares: usize,
    awaiting_source: bool,
}

#[derive(Clone, Copy)]
struct Allocation {
    event: ServiceIncomeEventV1,
    model: Hash64,
    reservation: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Covered {
    income: Hash64,
    live: bool,
    // A pooled output can cover multiple models. Only a nominated offer
    // with this specific Claim's class can prove its direct reinvestment.
    verified_successor: Option<Hash64>,
}

type Coverage = HashMap<Hash64, Covered>;

enum Publication {
    Observed(Value, Option<Box<Income>>),
    Changed,
}

// The award header can survive replacement of a later payment or spend.
// Check the award first, then re-read the exact payment generation and
// the service tip before exposing any payment or successor.
async fn close_attempt(
    successor: CliResult,
    confirm_award: impl std::future::Future<Output = CliResult>,
    confirm_payment: impl std::future::Future<Output = bool>,
    same_publication: impl std::future::Future<Output = Result<bool, CliError>>,
) -> Result<Option<&'static str>, CliError> {
    confirm_award.await?;
    let verified = confirm_payment.await;
    if !same_publication.await? { return Ok(Some("publicationChanged")); }
    if !verified { return Ok(Some("publicationUnverified")); }
    // An inconsistent offer on an abandoned payment cut cannot invalidate
    // this award. Only a stable projection may surface a binding error.
    successor?;
    Ok(None)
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
        Ok(Some(Self { recipient, successors, awards: BTreeMap::new(), deferred: HashSet::new(), origins: HashMap::new() }))
    }

    pub(super) fn defer_source(&mut self, state: &PalwChainStateV2, claim: Hash64) -> CliResult {
        // A selected service event may survive the source body. Use the
        // origin only to withhold its pool, never as proof of a payment.
        let event = state.moe3_service_income_event(claim, self.recipient).map_err(error)?;
        if let Some(event) = event {
            self.origins.entry(event.allocated_at).or_default().awaiting_source = true;
        }
        self.deferred.insert(claim);
        Ok(())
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
        self.record(claim, event.map(|event| Allocation { event, model, reservation }))
    }

    fn record(&mut self, claim: Hash64, allocation: Option<Allocation>) -> CliResult {
        if self.awards.contains_key(&claim) || self.deferred.contains(&claim) {
            return Err(error("duplicate service Claim in the selected miner series"));
        }
        if let Some(a) = allocation {
            self.origins.entry(a.event.allocated_at).or_default().local_shares += 1;
        }
        self.awards.insert(claim, allocation);
        Ok(())
    }

    fn query(&self, tip: Hash64, claim: Hash64, direct: bool, covered: &Coverage) -> Option<Query> {
        if covered.contains_key(&claim) {
            return None;
        }
        // Nominating a Job is not evidence the payment was consumed.
        // The live pass also checks failed or not-yet-accepted nominations.
        let successor = if direct { Some(*self.successors.get(&claim)?) } else { None };
        Some(Query { tip, claim, recipient: self.recipient, successor })
    }

    fn unresolved(&self, covered: &Coverage) -> Vec<Value> {
        self.successors.iter().filter_map(|(claim, offer)| {
            (covered.get(claim).and_then(|row| row.verified_successor) != Some(*offer))
                .then(|| json!({"claim":claim,"offer":offer}))
        }).collect()
    }

    pub(super) async fn inspect<Check: std::future::Future<Output = CliResult>>(
        &self,
        node: &wallet::NodeView,
        award_tip: Hash64,
        award_daa: u64,
        view: &PalwStateCarriageVerifiedV1,
        import: Option<u64>,
        award_generation: Option<u64>,
        confirm_award: impl Fn() -> Check,
    ) -> Result<Value, CliError> {
        let mut status = "publicationChanged";
        for _ in 0..2 {
            let session = node.client.read_session();
            let epoch = crate::palw_position::publication_epoch(node).await?;
            let tip = worker_sink(node).await?;
            // The signed awards are pinned to an older committed state. A
            // fresher payment publication may only extend that same branch.
            super::super::super::selected_carriage_header(node, award_tip, view.parent, view.committed_root).await?;
            let mut result = self.publication(node, tip).await;
            // Stage only SDK-checked spends. A later payment needs its
            // own authenticated parent and cannot inherit award phases.
            // Keep the exact payment guard even if the local join fails.
            let successor = match &mut result {
                Ok(Publication::Observed(report, Some(_))) if super::compatible_payment_cut(award_tip, award_generation, report) => {
                    super::successor::attach(node, report, view, award_tip, award_daa, import, award_generation).await
                }
                _ => Ok(()),
            };
            let retry = close_attempt(
                successor,
                confirm_award(),
                async {
                    match &result {
                        Ok(Publication::Observed(_, Some(guard))) => current(node, guard, import).await,
                        _ => true,
                    }
                },
                async {
                    Ok(worker_sink(node).await? == tip && crate::palw_position::publication_epoch(node).await? == epoch
                        && node.client.same_read_session(&session))
                },
            ).await?;
            if let Some(reason) = retry {
                status = reason;
                continue;
            }
            // Discard the entire attempt on a same-tip publication change.
            // Binding conflicts remain errors even if other awards succeed.
            status = match result? {
                Publication::Observed(report, Some(_)) if !super::compatible_payment_cut(award_tip, award_generation, &report) => {
                    "publicationChanged"
                }
                Publication::Observed(report, _) => return Ok(report),
                Publication::Changed => "publicationChanged",
            };
        }
        // Never discard a verified award or emit stale UTXOs just because
        // several EXEC blocks advanced while walking the service history.
        confirm_award().await?;
        Ok(self.pending(status))
    }

    fn pending(&self, status: &str) -> Value {
        json!({"recipient":self.recipient,"status":status,"selectedBlock":null,
            "unverifiedSuccessors":self.unresolved(&Coverage::new()),
            "verifiedPayments":null,"verifiedLivePaymentIds":null,"verifiedCarrierFeesSompi":null,
            "claims":null,"readOnly":true,
            "spendingAuthorized":false,"resumeCondition":"repeat-service-review"})
    }

    async fn publication(&self, node: &wallet::NodeView, tip: Hash64) -> Result<Publication, CliError> {
        // Query explicit spends first. A single accepted carrier can spend a
        // whole pool. Its fee and change must be reported once for the pool.
        let mut incomes: Vec<Income> = vec![];
        let mut covered = Coverage::new();
        let mut withheld = Coverage::new();
        let mut withheld_points = HashSet::new();
        for direct in [true, false] {
            for (&claim, &allocation) in &self.awards {
                let Some(allocation) = allocation else { continue };
                if withheld.contains_key(&claim) { continue; }
                let Some(q) = self.query(tip, claim, direct, &covered) else { continue };
                // Missing history, an outstanding debit, a spent payment with
                // no nominated offer and invalid RPC evidence all remain
                // unverified. None is evidence that the recipient earned zero.
                let Ok(income) = read_service_income(&node.client, &node.params, q).await else {
                    if worker_sink(node).await? != tip {
                        return Ok(Publication::Changed);
                    }
                    continue;
                };
                if incomes.first().is_some_and(|first| !first.same_publication(&income)) {
                    return Ok(Publication::Changed);
                }
                let row = &income.document()["state"];
                if row["claim"] != json!(claim)
                    || row["reservation"] != json!(allocation.reservation)
                    || row["class"] != json!(allocation.model)
                {
                    return Err(error("service payment refers to a different selected reservation or model"));
                }
                if !self.bind_pool(row, q.successor, &mut covered, &mut withheld)? {
                    withheld_points.insert(income.source().point);
                }
                incomes.push(income);
            }
        }
        let live: HashSet<_> = unique_live_payments(&incomes).map_err(error)?.into_iter().map(|row| row.point).collect();
        // Do not depend on the availability of a withheld pool to publish
        // independent payments. All rows already share epoch, generation,
        // DAA and root. A failed publication guard still invalidates the cut.
        let all = incomes;
        // Check *all* source outpoints, successors and contributions for
        // overlap in one publication before filtering indivisible pools.
        let incomes = all.iter().filter(|income| !withheld_points.contains(&income.source().point)).collect::<Vec<_>>();
        let mut claims = Vec::new();
        for (&claim, &allocation) in &self.awards {
            let verified = covered.get(&claim);
            claims.push(json!({"claim":claim,
                "status":if verified.is_some() {"paymentVerified"} else if allocation.is_some() {"paymentUnverified"} else {"allocationUnobserved"},
                "poolAwaitingSourceBodies":withheld.contains_key(&claim),
                "allocatedSompi":allocation.map(|a|a.event.sompi.to_string()),"incomeId":verified.map(|v|v.income),
                "sourceLive":verified.map(|v|v.live),"requestedSuccessor":self.successors.get(&claim),
                "verifiedSuccessor":verified.and_then(|v|v.verified_successor)}));
        }
        // A withheld pool still has an authenticated publication. An
        // allocation-only review has none and cannot expose a payment.
        let publication = all.first().map(|i| i.document()).unwrap_or(&Value::Null);
        let outputs = incomes.iter().copied().map(payment).collect::<Vec<_>>();
        let fees = carrier_fees(incomes.iter().filter_map(|income| income.change().map(|c| (income.source().amount, c.amount))))?;
        let report = json!({"recipient":self.recipient,"status":"observed","selectedBlock":tip,"claims":claims,
            "importEpoch":publication["importEpoch"], "virtualGeneration":publication["virtualGeneration"],
            "nativePostStateRoot":publication["nativePostStateRoot"],"selectedDaa":publication["selectedDaa"],
            "verifiedPayments":outputs,"verifiedCarrierFeesSompi":fees,"successorCut":null,
            "unverifiedSuccessors":self.unresolved(&covered),"readOnly":true,"spendingAuthorized":false,
            "verifiedLivePaymentIds":incomes.iter().filter(|i|live.contains(&i.source().point))
                .map(|i|&i.document()["state"]["incomeId"]).collect::<Vec<_>>()});
        let guard = all.into_iter().min_by_key(|i| withheld_points.contains(&i.source().point)).map(Box::new);
        Ok(Publication::Observed(report, guard))
    }

    // A pruned local Claim cannot be treated as an unrelated external
    // contributor. Even a verified sibling cannot credit this whole output
    // or prove the successor spend until all local sources are available.
    fn bind_pool(&self, row: &Value, requested: Option<Hash64>, covered: &mut Coverage, withheld: &mut Coverage) -> Result<bool, CliError> {
        let block = id(row["allocationBlock"].as_str().unwrap_or_default())?;
        if self.origins.get(&block).is_some_and(|origin| origin.awaiting_source) {
            self.bind(row, requested, withheld)?;
            return Ok(false);
        }
        if !self.deferred.is_empty() {
            for item in row["contributions"].as_array().ok_or_else(|| error("missing service contributions"))? {
                if self.deferred.contains(&id(item["claim"].as_str().unwrap_or_default())?) {
                    self.bind(row, requested, withheld)?;
                    return Ok(false);
                }
            }
        }
        self.bind(row, requested, covered)?;
        Ok(true)
    }

    // Reconcile every local contribution, including pooled ones for which a
    // separate RPC read would otherwise fail once their output was spent.
    fn bind(&self, row: &Value, requested: Option<Hash64>, covered: &mut Coverage) -> CliResult {
        let income = id(row["incomeId"].as_str().unwrap_or_default())?;
        let subject = id(row["claim"].as_str().unwrap_or_default())?;
        let spend = &row["directSpend"];
        if row["sourceLive"] != requested.is_none() || spend.is_null() != requested.is_none() {
            return Err(error("service payment disposition differs from its query"));
        }
        let mut additions = Coverage::new();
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
            {
                return Err(error("pooled payment differs from the selected service allocation"));
            }
            let verified_successor = requested.filter(|offer| {
                self.successors.get(&claim) == Some(offer)
                    && spend["offer"] == json!(offer)
                    && spend["acceptedOffer"]["class"] == json!(a.model)
            });
            if claim == subject && requested != verified_successor {
                return Err(error("service payment differs from the queried successor Job"));
            }
            let proof = Covered { income, live: requested.is_none(), verified_successor };
            if covered.contains_key(&claim) || additions.insert(claim, proof).is_some() {
                return Err(error("duplicate service contribution in the miner series"));
            }
        }
        if !additions.contains_key(&subject) {
            return Err(error("requested Claim missing from the selected payment"));
        }
        // Every addition is unique and has already matched this exact
        // allocation block. Checking the reverse direction excludes an
        // omitted local share even when external shares fill the amount.
        let block = id(row["allocationBlock"].as_str().unwrap_or_default())?;
        if self.origins.get(&block).is_none_or(|origin| origin.local_shares != additions.len()) {
            return Err(error("service payment omits a selected local allocation"));
        }
        covered.extend(additions);
        Ok(())
    }
}

// Awards use an immutable committed ancestor. The payment cut may be
// newer but may not be re-labelled with a newer generation on the same tip.
pub(super) fn same_cut(doc: &Value, tip: Hash64, epoch: Option<u64>, generation: Option<u64>, daa: Option<u64>) -> bool {
    doc["selectedBlock"] == json!(tip)
        && epoch.is_some_and(|v| doc["importEpoch"] == v.to_string())
        && generation.is_none_or(|v| doc["virtualGeneration"] == v.to_string())
        && daa.is_none_or(|v| doc["selectedDaa"] == v.to_string())
}

/// The checkpoint and peer checks can themselves span another publication.
/// Recheck one exact income from the common cut before joining any payments.
/// Old readers without the cheap generation view still compare the entire
/// authenticated payment document, including its import, root and generation.
async fn current(node: &wallet::NodeView, income: &Income, import: Option<u64>) -> bool {
    let Ok(tip) = worker_sink(node).await else { return false };
    let doc = income.document();
    if !same_cut(doc, tip, import, None, None) || income.recheck(&node.client, &node.params).await.is_err() {
        return false;
    }
    let Ok(now) = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await else { return false };
    now.import_epoch() == import
        && same_cut(doc, tip, import, now.virtual_generation(), now.selected_daa())
        && worker_sink(node).await.ok() == Some(tip)
}

// Input and change are SDK-checked amounts for one accepted Job carrier
// per distinct spent output. No fee is attributed to individual shares.
// No verified spend means unknown, not a zero-cost successor.
fn carrier_fees(payments: impl Iterator<Item = (u64, u64)>) -> Result<Option<String>, CliError> {
    let mut total = 0u128;
    for (input, change) in payments {
        if change == 0 || change >= input {
            return Err(error("invalid direct service payment change"));
        }
        total = total.checked_add(u128::from(input - change)).ok_or_else(|| error("service carrier fee total overflow"))?;
    }
    Ok((total != 0).then(|| total.to_string()))
}

fn payment(income: &Income) -> Value {
    let doc = income.document();
    let row = &doc["state"];
    let spend = &row["directSpend"];
    let progress = income.progress();
    json!({"coinbaseMaturityDaa":progress["coinbaseMaturityDaa"],"maturityFloorReached":progress["maturityFloorReached"],
        "incomeId":row["incomeId"], "allocationBlock":row["allocationBlock"], "allocationRoot":row["allocationRoot"],
        "paymentBlock":row["paymentBlock"],"paymentAcceptingBlock":row["paymentAcceptingBlock"],
        "transactionId":row["transactionId"], "index":row["index"],"outputSompi":income.source().amount.to_string(),
        "sourceLive":income.source().live, "contributions":row["contributions"],
        "nativePostStateRoot":doc["nativePostStateRoot"],"importEpoch":doc["importEpoch"],"virtualGeneration":doc["virtualGeneration"],
        "directSpend":income.change().map(|change|json!({"successorTerms":progress["successor"],"offer":spend["offer"],"job":spend["job"],
            "class":spend["acceptedOffer"]["class"],"rewardReservation":spend["acceptedOffer"]["rewardReservation"],
            "carrierBlock":spend["carrierBlock"],"carrierDaa":spend["acceptedOffer"]["accepted"]["daa"],
            "acceptingBlock":spend["acceptingBlock"],"acceptingDaa":spend["acceptingDaa"],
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

    #[tokio::test]
    async fn unchanged_award_does_not_certify_a_replaced_service_generation() {
        let generation = std::cell::Cell::new(41);
        let result = close_attempt(
            Ok(()),
            async { generation.set(42); Ok(()) },
            async { generation.get() == 41 },
            async { Ok(true) }, // identical sink, import epoch and connection
        ).await.unwrap();
        assert_eq!(result, Some("publicationUnverified"));
        let retry = close_attempt(
            Ok(()),
            async { Ok(()) },
            async { generation.get() == 42 },
            async { Ok(true) },
        ).await.unwrap();
        assert_eq!(retry, None);
    }

    #[tokio::test]
    async fn a_descendant_reorg_retries_but_a_lost_award_stops_the_review() {
        let tip = std::cell::Cell::new(h(5));
        let changed = close_attempt(
            Ok(()),
            async { Ok(()) },
            async { tip.set(h(6)); true },
            async { Ok(tip.get() == h(5)) },
        ).await.unwrap();
        assert_eq!(changed, Some("publicationChanged"));
        let lost = close_attempt(
            Ok(()),
            async { Err(error("award detached")) },
            async { panic!("payment must not rescue an unselected award") },
            async { Ok(true) },
        ).await;
        assert_eq!(lost.unwrap_err().msg, "award detached");
    }

    #[tokio::test]
    async fn successor_binding_error_is_reported_only_for_a_stable_payment() {
        for (payment_current, session_current, retry) in [
            (false, true, Some("publicationUnverified")),
            (true, false, Some("publicationChanged")),
            (true, true, None),
        ] {
            let result = close_attempt(
                Err(error("offer differs")),
                async { Ok(()) },
                async { payment_current },
                async { Ok(session_current) },
            ).await;
            if retry.is_some() {
                assert_eq!(result.unwrap(), retry);
            } else {
                assert_eq!(result.unwrap_err().msg, "offer differs");
            }
        }
    }

    #[test]
    fn inconclusive_service_review_restores_nominations_without_stale_outputs_or_fees() {
        let (review, row) = pool();
        let mut covered = Coverage::new();
        review.bind(&row, Some(h(4)), &mut covered).unwrap();
        assert!(review.unresolved(&covered).is_empty());
        for reason in ["publicationChanged", "publicationUnverified"] {
            let report = review.pending(reason);
            assert_eq!(report["status"], reason);
            assert_eq!(report["unverifiedSuccessors"], json!([{"claim":h(1),"offer":h(4)}]));
            for key in ["claims", "verifiedPayments", "verifiedLivePaymentIds", "verifiedCarrierFeesSompi", "selectedBlock"] {
                assert!(report[key].is_null(), "{key}");
            }
            assert_eq!(report["spendingAuthorized"], false);
            assert_eq!(report["resumeCondition"], "repeat-service-review");
        }
    }

    #[test]
    fn a_service_payment_cannot_carry_a_prior_generation_through_the_final_anchor_check() {
        let doc = json!({"selectedBlock":h(2),"importEpoch":"7","selectedDaa":"22","virtualGeneration":"9007199254740993"});
        let generation = Some(9_007_199_254_740_993);
        assert!(same_cut(&doc,h(2),Some(7),generation,Some(22)));
        assert!(same_cut(&doc,h(2),Some(7),None,None));
        assert!(!same_cut(&doc,h(2),Some(7),Some(9_007_199_254_740_992),Some(22)));
        assert!(!same_cut(&doc,h(2),Some(8),generation,Some(22)));
        assert!(!same_cut(&doc,h(3),Some(7),generation,Some(22)));
        assert!(!same_cut(&doc,h(2),Some(7),generation,Some(21)));
        assert!(!same_cut(&doc,h(2),None,None,None));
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

    fn pool() -> (Review, Value) {
        pool_with_extra(false, false)
    }

    fn pool_with_extra(extra_local: bool, separate_second: bool) -> (Review, Value) {
        let mut review = Review::new(Some(h(3)), &[format!("{}={}", h(1), h(4))], 2).unwrap().unwrap();
        let mut parts = vec![];
        for n in [1, 2, 20] {
            let event = ServiceIncomeEventV1 {
                claim: h(n),
                recipient: h(3),
                work: h(n + 10),
                award: h(n + 20),
                protocol_profile: h(31),
                allocated_at: if n == 2 && separate_second { h(33) } else { h(32) },
                allocated_daa: 9007199254740994,
                original_funding: TransactionOutpoint::new(h(n + 40), 0),
                sompi: n + 100,
            };
            if n != 20 || extra_local {
                review.record(event.claim, Some(Allocation { event, model: h(5), reservation: h(n + 60) })).unwrap();
            }
            parts.push(json!({"claim":event.claim,"awardBlock":event.award,"work":event.work,
                "serviceSompi":event.sompi.to_string(),"fundingIndex":0,"fundingTransactionId":event.original_funding.transaction_id}));
        }
        let row = json!({"incomeId":h(90),"recipient":h(3),"protocolProfile":h(31),
            "allocationBlock":h(32),"allocationDaa":"9007199254740994","claim":h(1),
            "sourceLive":false,"directSpend":{"offer":h(4),"acceptedOffer":{"class":h(5)}},"contributions":parts});
        (review, row)
    }

    #[test]
    fn unpaid_successor_does_not_hide_a_confirmed_live_pool() {
        let (review, mut row) = pool();
        let mut covered = Coverage::new();
        assert_eq!(review.query(h(10), h(1), true, &covered).unwrap().successor, Some(h(4)));
        assert!(review.query(h(10), h(2), true, &covered).is_none());
        assert!(review.query(h(10), h(1), false, &covered).unwrap().successor.is_none());
        row["sourceLive"] = json!(true);
        row["directSpend"] = Value::Null;
        review.bind(&row, None, &mut covered).unwrap();
        assert!(covered[&h(1)].live);
        assert!(covered[&h(1)].verified_successor.is_none());
        assert!(review.query(h(10), h(2), false, &covered).is_none());
        assert_eq!(review.unresolved(&covered), vec![json!({"claim":h(1),"offer":h(4)})]);
    }

    #[test]
    fn pooled_claims_need_the_same_nominated_offer_and_class_for_direct_reinvestment() {
        let (mut review, row) = pool();
        for (offer, model, matched) in [(4, 5, true), (4, 6, false), (8, 5, false)] {
            review.successors.insert(h(2), h(offer));
            review.awards.get_mut(&h(2)).unwrap().as_mut().unwrap().model = h(model);
            let mut covered = Coverage::new();
            review.bind(&row, Some(h(4)), &mut covered).unwrap();
            assert_eq!(covered[&h(2)].income, h(90));
            assert_eq!(covered[&h(2)].verified_successor, matched.then_some(h(4)));
            assert_eq!(review.unresolved(&covered).is_empty(), matched);
            assert_eq!(covered[&h(1)].verified_successor, Some(h(4)));
        }
    }

    #[test]
    fn header_only_local_contribution_holds_its_pool_but_not_an_independent_payment() {
        let (mut review, row) = pool_with_extra(false, true);
        let mut covered = Coverage::new();
        let mut withheld = Coverage::new();
        review.defer_source(&PalwChainStateV2::genesis(), h(20)).unwrap();
        let mut blocked = row.clone();
        blocked["contributions"].as_array_mut().unwrap().remove(1);
        assert!(!review.bind_pool(&blocked, Some(h(4)), &mut covered, &mut withheld).unwrap());
        assert!(covered.is_empty());
        assert!(withheld.contains_key(&h(1)));
        assert_eq!(review.unresolved(&covered), vec![json!({"claim":h(1),"offer":h(4)})]);

        let mut other = row.clone();
        other["incomeId"] = json!(h(91));
        other["allocationBlock"] = json!(h(33));
        other["claim"] = json!(h(2));
        other["sourceLive"] = json!(true);
        other["directSpend"] = Value::Null;
        other["contributions"] = json!([row["contributions"][1]]);
        assert!(review.bind_pool(&other, None, &mut covered, &mut withheld).unwrap());
        assert!(covered[&h(2)].live);
        assert!(!covered.contains_key(&h(1)));

        // Rebuild from scratch at the next selected view, now with the
        // restored Claim's own selected allocation.
        let (restored, _) = pool_with_extra(true, true);
        let mut fresh = Coverage::new();
        assert!(restored.bind_pool(&blocked, Some(h(4)), &mut fresh, &mut Coverage::new()).unwrap());
        assert_eq!(fresh[&h(1)].verified_successor, Some(h(4)));
        assert_eq!(fresh[&h(20)].income, fresh[&h(1)].income);
        assert!(!fresh.contains_key(&h(2)));
    }

    #[test]
    fn direct_or_live_payment_cannot_omit_a_known_local_share_even_across_models() {
        let (mut review, mut row) = pool();
        review.awards.get_mut(&h(2)).unwrap().as_mut().unwrap().model = h(7);
        let mut covered = Coverage::new();
        row["contributions"].as_array_mut().unwrap().remove(1);
        assert!(review.bind(&row, Some(h(4)), &mut covered).is_err());
        assert!(covered.is_empty());
        assert_eq!(review.unresolved(&covered).len(), 1);
        row["sourceLive"] = json!(true);
        row["directSpend"] = Value::Null;
        assert!(review.bind(&row, None, &mut covered).is_err());
        assert!(covered.is_empty());
    }

    #[test]
    fn deferred_origin_blocks_credit_even_when_rpc_omits_the_deferred_share() {
        let (mut review, mut row) = pool();
        review.deferred.insert(h(20));
        review.origins.get_mut(&h(32)).unwrap().awaiting_source = true;
        row["contributions"].as_array_mut().unwrap().remove(2);
        let mut covered = Coverage::new();
        let mut withheld = Coverage::new();
        assert!(!review.bind_pool(&row, Some(h(4)), &mut covered, &mut withheld).unwrap());
        assert!(covered.is_empty());
        assert_eq!(withheld.len(), 2);
        assert_eq!(review.unresolved(&covered).len(), 1);
    }

    #[test]
    fn direct_fees_count_only_net_change_once_per_payment_and_reset_on_reorg() {
        let payments = [(100, 94), (40, 31)];
        assert_eq!(carrier_fees(payments.into_iter()).unwrap().as_deref(), Some("15"));
        assert!(carrier_fees(std::iter::empty()).unwrap().is_none());
        assert_eq!(carrier_fees([(u64::MAX, 1), (100, 98)].into_iter()).unwrap().unwrap(), (u128::from(u64::MAX) + 1).to_string());
        for change in [0, 100, 101] {
            assert!(carrier_fees([(100, change)].into_iter()).is_err());
        }
    }

    #[test]
    fn malformed_pool_cannot_leave_partial_coverage() {
        let (review, mut row) = pool();
        let mut covered = Coverage::new();
        row["contributions"][1]["fundingIndex"] = json!(3);
        assert!(review.bind(&row, Some(h(4)), &mut covered).is_err());
        assert!(covered.is_empty());
    }

    #[test]
    fn one_spent_pool_binds_both_local_awards_and_one_offer_without_carrying_receipts_across_reorg() {
        let (mut review, row) = pool();
        let mut covered = HashMap::new();
        review.bind(&row, Some(h(4)), &mut covered).unwrap();
        assert_eq!(covered.len(), 2);
        assert_eq!(covered[&h(1)], Covered { income: h(90), live: false, verified_successor: Some(h(4)) });
        assert_eq!(covered[&h(2)], Covered { income: h(90), live: false, verified_successor: None });
        assert!(review.bind(&row, Some(h(4)), &mut covered).is_err());
        for field in ["work", "awardBlock", "serviceSompi", "fundingIndex", "fundingTransactionId"] {
            let mut changed = row.clone();
            changed["contributions"][1][field] = json!(null);
            assert!(review.bind(&changed, Some(h(4)), &mut HashMap::new()).is_err());
        }
        let mut changed = row.clone();
        changed["directSpend"]["offer"] = json!(h(6));
        assert!(review.bind(&changed, Some(h(4)), &mut HashMap::new()).is_err());
        review.awards.insert(h(2), None);
        assert!(review.bind(&row, Some(h(4)), &mut HashMap::new()).is_err());
    }
}
