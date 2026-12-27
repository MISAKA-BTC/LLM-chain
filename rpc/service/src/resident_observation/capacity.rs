//! One selected market replay, optionally paired with the permit budget
//! of one exact Claim. Never fall back to a different branch or a live-only list.
use super::{ConsensusApi, Params, Value, bad, pending};
use kaspa_rpc_core::market_capacity::{Observation, Query, document};
use std::io::{self, ErrorKind};
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::exec_carrier::tx_budget::{BudgetView, permit_budget_id, permit_id},
    palw_unified_carrier_and_eligibility_v1::ExecCreditLifecycleStateV1 as Stage,
};
use serde_json::json;

fn sample(api: &dyn ConsensusApi, daa: u64, q: Query) -> io::Result<Observation> {
    let first @ (generation, tip, prefix) = api.palw_order_publication_v1()?;
    if tip != q.tip {
        return Err(pending("market publication moved"));
    }
    let result = (|| {
        let capacity = api.palw_market_capacity_v1(first)?;
        if capacity.checkpoint.block != prefix {
            return Err(bad("different protected market checkpoint"));
        }
        let budget = match q.claim {
            Some(claim) => {
                let (at, b) = api.palw_exec_tx_budget(tip, claim)?;
                if at != daa {
                    return Err(bad("different market permit observation"));
                }
                b
            }
            None => None,
        };
        Ok(Observation::Observed { generation, capacity, budget })
    })();
    if api.palw_order_publication_v1()? != first {
        return Err(pending("market publication changed during replay"));
    }
    result
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Value> {
    let observation = match sample(api, daa, q) {
        Ok(v) => v,
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => Observation::Pending,
        Err(e) if e.kind() == ErrorKind::InvalidData => Observation::SafetyStop,
        Err(e) => return Err(e),
    };
    document(params, daa, q, observation)
}

fn budget_status(b: Option<&BudgetView>, candidate_daa: u64) -> &'static str {
    match b {
        None => "no-budget",
        Some(b) if b.consumed == b.issued => "consumed",
        Some(b) if b.invalidated != 0 && b.reserved == 0 && b.unreserved == 0 => "invalidated",
        Some(b) if candidate_daa > b.expiry_daa => "expired",
        Some(b) if b.reserved > 0 => "reserved",
        Some(b) if b.unreserved > 0 => "awaiting-reservation",
        Some(_) => "exhausted",
    }
}

fn child_index(b: &BudgetView, work: Hash64, allocation: Hash64) -> io::Result<Option<u16>> {
    if permit_budget_id(work) != b.budget { return Ok(None); }
    let index = u16::from_be_bytes([work.as_byte_slice()[62], work.as_byte_slice()[63]]);
    if index >= b.issued
        || kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id(b.issued, b.provisional) != Some(allocation)
        || permit_id(b.budget, index, allocation) != Some(work)
    {
        return Err(bad("invalid EXEC_TX child of the selected budget"));
    }
    Ok(Some(index))
}

fn require_reservation(b: &BudgetView, candidate_daa: u64, used: bool, stage: Option<Stage>) -> io::Result<()> {
    if used || stage != Some(Stage::Reserved) || b.reserved == 0 || candidate_daa < b.issued_daa || candidate_daa > b.expiry_daa {
        return Err(bad("producer permit contradicts selected reservation"));
    }
    Ok(())
}

// The native producer applies the actual signing window, template anchor,
// owner eligibility and reservation. A count alone cannot do that. The
// signed round is genesis-relative and is not the schedule's clock slot.
fn producer_round(
    api: &dyn ConsensusApi, params: &Params, tip: Hash64, daa: u64, candidate_daa: u64, round: u64, budget: Option<&BudgetView>,
) -> io::Result<Value> {
    let profile = params.palw_tx_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    if candidate_daa < daa || params.palw_tx_profile_at(candidate_daa) != Some(profile) {
        return Err(pending("producer profile or clock moved"));
    }
    let Some(lane) = api.palw_round_lane_status_v1(round) else {
        return Ok(json!({"status":"lane-unobserved","claimPermit":null}));
    };
    let view = lane.view;
    if view.round != round || view.genesis_timestamp_ms != params.genesis.timestamp {
        return Err(bad("producer round or genesis mismatch"));
    }
    let Some(plan) = view.scheduled else {
        return Ok(json!({"status":"no-scheduled-permit","claimPermit":false}));
    };
    if plan.selected_parent != tip || plan.signed_round != round {
        return Err(pending("producer parent or round moved"));
    }
    if plan.tx_binding().is_none() {
        return Ok(json!({"status":"other-purpose","claimPermit":false}));
    }
    let [permit] = view.permits.as_slice() else { return Err(bad("ambiguous EXEC_TX round")); };
    if permit.index != plan.index || permit.bond != plan.producer || permit.quantum_id != plan.work
        || permit.domain != profile.id() || plan.hold.freeze.purpose_domain != profile.id()
        || plan.template_anchor == Hash64::default() || plan.schedule_id == Hash64::default()
    {
        return Err(bad("producer permit differs from the selected schedule"));
    }
    let Some(b) = budget else { return Ok(json!({"status":"no-claim-budget","claimPermit":false})); };
    let Some(index) = child_index(b, plan.work, plan.hold.freeze.allocation_policy)? else {
        return Ok(json!({"status":"different-budget","claimPermit":false}));
    };
    let (at, stage) = api.palw_exec_credit_state(tip, plan.work)?;
    if at != daa { return Err(pending("permit observation moved")); }
    require_reservation(b, candidate_daa, view.used.contains(&permit.index), stage)?;
    Ok(json!({"status":"candidate-permit","claimPermit":true,"permitId":plan.work,
        "childIndex":index,"permitIndex":permit.index,"scheduleId":plan.schedule_id,
        "templateAnchor":plan.template_anchor,"clockSlot":plan.slot.to_string(),
        "scheduleGeneration":plan.hold.freeze.generation.to_string(),"scheduleRound":plan.hold.freeze.round.to_string(),
        "reservation":plan.hold.freeze.reservation}))
}

// Project only the global dimensions used by the canonical template ceiling.
// Physical Mass, the particular account/model and payout are still checked
// on the actual order. A permit alone is never a successful admission.
fn global_shortfalls(sample: &Value) -> io::Result<Vec<&'static str>> {
    let amount = |v: &Value| v.as_str().and_then(|s|s.parse::<u64>().ok()).ok_or_else(||bad("missing capacity dimension"));
    let bytes = amount(&sample["reserveBytesPerOrder"])?;
    let keys = amount(&sample["reserveKeysPerOrder"])?;
    let mut missing = Vec::new();
    for (name, needed) in [("suffixBlocks",1), ("orders",1), ("deltaBytes",bytes), ("diskBytes",bytes), ("changedKeys",keys)] {
        if amount(&sample[name]["remaining"])? < needed { missing.push(name); }
    }
    if missing.is_empty() != (amount(&sample["nextTemplateGlobalOrderCeiling"])? > 0) {
        return Err(bad("market template capacity differs from global dimensions"));
    }
    Ok(missing)
}

pub(super) fn round_supply(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query, round: u64) -> io::Result<Value> {
    let mut doc = json!({"kind":"moe3-market-round-supply-v1","version":1,"tip":q.tip,"claim":q.claim,
        "signedRound":round.to_string(),"readOnly":true,"admissionGuaranteed":false,
        "signingAuthorized":false,"externalWithdrawalAuthorized":false,"sample":null});
    let read = || -> io::Result<Value> {
        let obs = sample(api, daa, q)?;
        let Observation::Observed { generation, ref capacity, ref budget } = obs else {
            return Err(pending("market sample unavailable"));
        };
        let publication = (generation, q.tip, capacity.checkpoint.block);
        let candidate = api.get_virtual_daa_score();
        let lane = producer_round(api, params, q.tip, daa, candidate, round, budget.as_ref());
        // Discard all partial observations on a same-tip republication,
        // including any transient conflict seen while reading the producer.
        if api.palw_order_publication_v1()? != publication || api.palw_producer_read_generation_v1() != Some(generation)
            || api.get_virtual_daa_score() != candidate
        {
            return Err(pending("producer and market publication changed"));
        }
        let lane = lane?;
        let status = budget_status(budget.as_ref(), candidate);
        let market = document(params, daa, q, obs)?;
        let shortfalls = global_shortfalls(&market["sample"])?;
        Ok(json!({"market":market,"candidateDaa":candidate.to_string(),"reservationStatus":status,
            "globalOrderCapacityExhausted":!shortfalls.is_empty(),"globalOrderShortfalls":shortfalls,"producer":lane}))
    };
    let status = match read() {
        Ok(sample) => { doc["sample"] = sample; "observed" }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => "pending",
        Err(e) if e.kind() == ErrorKind::InvalidData => "safety-stop",
        Err(e) => return Err(e),
    };
    doc["status"] = json!(status);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        palw_state_v2::moe3_order::provisional::{MarketCapacityV1, MarketCheckpointV1},
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    struct Reader(AtomicU64, bool);
    impl ConsensusApi for Reader {
        fn palw_order_publication_v1(&self) -> io::Result<(u64, Hash64, Hash64)> {
            Ok((self.0.fetch_add(u64::from(self.1), Ordering::Relaxed), h(1), h(2)))
        }
        fn palw_market_capacity_v1(&self, expected: (u64, Hash64, Hash64)) -> io::Result<MarketCapacityV1> {
            assert_eq!(expected, (7, h(1), h(2)));
            Ok(MarketCapacityV1 {
                checkpoint: MarketCheckpointV1 {
                    profile: h(5),
                    block: h(2),
                    state_root: h(3),
                    utxo_root: h(6),
                    evm_root: h(7),
                    accounting: h(8),
                },
                latest_root: h(4),
                suffix_blocks: 1,
                market_blocks: 0,
                orders: 0,
                cash_flows: 0,
                delta_bytes: 0,
                changed_keys: 0,
                disk_bytes: 0,
                peak_account_bucket: 0,
                peak_model_bucket: 0,
                carriers: None,
            })
        }
    }
    #[test]
    fn child_number_is_not_the_producer_index_and_does_not_cross_claim_budgets() {
        use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id;
        let allocation = tx_policy_id(100, true).unwrap();
        let mut other = [0; 64];
        other[0] = 1;
        let b = budget();
        let id = permit_id(b.budget, 99, allocation).unwrap();
        assert_eq!(child_index(&b, id, allocation).unwrap(), Some(99));
        assert_eq!(child_index(&b, Hash64::from_bytes(other), allocation).unwrap(), None);
        assert!(child_index(&b, b.budget, allocation).is_err());
        assert!(child_index(&b, id, tx_policy_id(100, false).unwrap()).is_err());
    }

    fn budget() -> BudgetView {
        BudgetView { budget: permit_budget_id(Hash64::default()), final_id: h(1), issued: 100, issued_daa: 5, expiry_daa: 10,
            reserved: 0, consumed: 0, expired: 0, invalidated: 0, unreserved: 100, provisional: true }
    }

    #[test]
    fn unreserved_or_expired_budget_is_not_a_producer_permit() {
        let mut b = budget();
        assert_eq!(budget_status(None, 10), "no-budget");
        assert_eq!(budget_status(Some(&b), 10), "awaiting-reservation");
        b.unreserved = 99;
        b.reserved = 1;
        assert_eq!(budget_status(Some(&b), 10), "reserved");
        assert_eq!(budget_status(Some(&b), 11), "expired");
        b.reserved = 0;
        b.unreserved = 0;
        b.consumed = 100;
        assert_eq!(budget_status(Some(&b), 11), "consumed");
        b.consumed = 99;
        b.invalidated = 1;
        assert_eq!(budget_status(Some(&b), 10), "invalidated");
    }

    #[test]
    fn a_sibling_reservation_never_covers_a_missing_or_terminal_child() {
        let mut b = budget();
        assert!(require_reservation(&b, 10, false, Some(Stage::Reserved)).is_err());
        b.reserved = 1;
        b.unreserved = 99;
        for stage in [None, Some(Stage::Active), Some(Stage::Consumed), Some(Stage::Invalidated), Some(Stage::Expired)] {
            assert!(require_reservation(&b, 10, false, stage).is_err());
        }
        assert!(require_reservation(&b, 10, true, Some(Stage::Reserved)).is_err());
        assert!(require_reservation(&b, 11, false, Some(Stage::Reserved)).is_err());
        assert!(require_reservation(&b, 10, false, Some(Stage::Reserved)).is_ok());
    }

    #[test]
    fn global_shortfalls_require_one_full_order_reserve_in_each_dimension() {
        let mut sample = json!({"orders":{"remaining":"1"},"suffixBlocks":{"remaining":"1"},
            "deltaBytes":{"remaining":"10"},"diskBytes":{"remaining":"10"},"changedKeys":{"remaining":"2"},
            "reserveBytesPerOrder":"10","reserveKeysPerOrder":"2","nextTemplateGlobalOrderCeiling":"1"});
        assert!(global_shortfalls(&sample).unwrap().is_empty());
        sample["diskBytes"]["remaining"] = json!("9");
        sample["changedKeys"]["remaining"] = json!("1");
        assert!(global_shortfalls(&sample).is_err());
        sample["nextTemplateGlobalOrderCeiling"] = json!("0");
        assert_eq!(global_shortfalls(&sample).unwrap(), vec!["diskBytes","changedKeys"]);
        sample["orders"]["remaining"] = Value::Null;
        assert!(global_shortfalls(&sample).is_err());
    }

    #[test]
    fn same_tip_republication_discards_the_complete_sample() {
        let q = Query { tip: h(1), claim: None };
        assert!(matches!(sample(&Reader(AtomicU64::new(7), false), 3, q), Ok(Observation::Observed { generation: 7, .. })));
        assert!(matches!(sample(&Reader(AtomicU64::new(7),true),3,q),Err(e) if e.kind()==ErrorKind::WouldBlock));
    }
}
