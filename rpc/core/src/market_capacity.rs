//! RFC-0019. Bounded diagnostic projection of the selected market suffix.
//! The same encoder validates local reads and canonical client responses.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_state_v2::{
        exec_carrier::{throughput::CarrierCounts, tx_budget::BudgetView},
        moe3_order::provisional::{MarketCapacityV1, MarketCheckpointV1},
    },
};
use serde_json::{Value, json};
use std::io::{self, ErrorKind};

mod client;
pub use client::{CapacityContract, read_capacity};

pub const VIEW: &str = "moe3-market-capacity-v1";
pub const MAX_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Query {
    pub tip: Hash64,
    pub claim: Option<Hash64>,
}

impl Query {
    pub fn encode(self) -> String {
        match self.claim {
            None => self.tip.to_string(),
            Some(claim) => format!("{}/{claim}", self.tip),
        }
    }
    pub fn decode(key: &str) -> io::Result<Self> {
        let invalid = || io::Error::from(ErrorKind::InvalidInput);
        if !matches!(key.len(), 128 | 257) {
            return Err(invalid());
        }
        let mut parts = key.split('/');
        let parse = |s: &str| s.parse::<Hash64>().ok().filter(|h| *h != Hash64::default()).ok_or_else(invalid);
        let q = Self { tip: parse(parts.next().ok_or_else(invalid)?)?, claim: parts.next().map(parse).transpose()? };
        (q.encode() == key).then_some(q).ok_or_else(invalid)
    }
}

fn bad() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "inconsistent selected market capacity")
}
fn dimension(used: u64, limit: u64) -> io::Result<Value> {
    let left = limit.checked_sub(used).ok_or_else(bad)?;
    Ok(json!({"used":used.to_string(),"limit":limit.to_string(),"remaining":left.to_string()}))
}
fn throughput(c: CarrierCounts, suffix: u64) -> io::Result<Value> {
    let carriers = c.carriers().ok_or_else(bad)?;
    let controls = c.controls().ok_or_else(bad)?;
    if suffix == 0 || controls > suffix || suffix > carriers {
        return Err(bad());
    }
    let empty = c.slots.checked_sub(carriers).ok_or_else(bad)?;
    // Integer millionths, floored once. No wall clock and no DAA conversion.
    let ratio = |a: u64, b: u64, scale: u128| (u128::from(a) * scale).checked_div(u128::from(b)).map(|v| v.to_string());
    Ok(json!({"palw":c.palw.to_string(),"heartbeat":c.heartbeat.to_string(),"base":c.base.to_string(),
        "otherControl":c.other_control.to_string(),"controlTotal":controls.to_string(),
        "execTx":c.exec_tx.to_string(),"execSlice":c.exec_slice.to_string(),"acceptedCarriers":carriers.to_string(),
        "elapsedMs":c.elapsed_ms.to_string(),"slotSpan":c.slots.to_string(),"emptySlots":empty.to_string(),
        "acceptedMicroBps":ratio(carriers,c.elapsed_ms,1_000_000_000),
        "execTxMicroBps":ratio(c.exec_tx,c.elapsed_ms,1_000_000_000),
        "heartbeatPpm":ratio(c.heartbeat,carriers,1_000_000)}))
}

pub enum Observation {
    Pending,
    SafetyStop,
    Observed { generation: u64, capacity: MarketCapacityV1, budget: Option<BudgetView> },
}

pub fn document(params: &Params, daa: u64, q: Query, observation: Observation) -> io::Result<Value> {
    let profile = params.palw_tx_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    let book = params.palw_market_book_at(daa).filter(|b| b.listing.is_some()).ok_or(ErrorKind::Unsupported)?;
    let rules = CapacityContract::local(params, profile, profile.activation_daa.max(book.activation_daa));
    render(&rules, daa, q, &observation, |at| params.palw_tx_profile_at(at) == Some(profile))
}

fn render(
    rules: &CapacityContract, daa: u64, q: Query, observation: &Observation, active: impl Fn(u64) -> bool,
) -> io::Result<Value> {
    let profile = rules.profile;
    let mut doc = json!({"kind":VIEW,"version":1,"network":rules.network.to_string(),"genesis":rules.genesis,
        "consensusParamsId":rules.params,"consensusScheduleId":rules.schedule,
        "profileId":profile.id(),"daa":daa.to_string(),"tip":q.tip,"claim":q.claim,
        "admissionGuaranteed":false,"externalWithdrawalAuthorized":false,"sample":null});
    let (generation, c, budget) = match observation {
        Observation::Pending => {
            doc["status"] = json!("pending");
            return Ok(doc);
        }
        Observation::SafetyStop => {
            doc["status"] = json!("safety-stop");
            return Ok(doc);
        }
        Observation::Observed { generation, capacity, budget } => (generation, capacity, budget),
    };
    let p = c.checkpoint;
    let l = profile.market;
    if !l.valid()
        || p.profile != profile.id()
        || [p.block, p.state_root, c.latest_root, q.tip].contains(&Hash64::default())
        || (p.block == q.tip) != (c.suffix_blocks == 0)
        || (p.block == q.tip && p.state_root != c.latest_root)
        || c.market_blocks > c.suffix_blocks
        || c.cash_flows > c.orders
        || c.delta_bytes > c.disk_bytes
        || c.peak_account_bucket > c.orders
        || c.peak_model_bucket > c.orders
        || (c.market_blocks == 0 && (c.orders != 0 || c.delta_bytes != 0 || c.disk_bytes != 0 || c.changed_keys != 0))
        || (c.orders == 0) != (c.peak_model_bucket == 0)
        || (c.orders == 0) != (c.peak_account_bucket == 0)
    {
        return Err(bad());
    }
    let claim_budget = match budget {
        None => Value::Null,
        Some(b) => {
            let total: u32 = [b.reserved, b.consumed, b.invalidated, b.expired, b.unreserved].into_iter().map(u32::from).sum();
            if q.claim.is_none()
                || b.issued != profile.permits
                || b.provisional != profile.provisional
                || u32::from(b.issued) != total
                || b.issued_daa > daa
                || b.expiry_daa < b.issued_daa
                || !active(b.issued_daa)
                || (daa > b.expiry_daa && (b.reserved != 0 || b.unreserved != 0))
            {
                return Err(bad());
            }
            json!({"budget":b.budget,"finalId":b.final_id,"provisional":b.provisional,"issued":b.issued.to_string(),
                "issuedDaa":b.issued_daa.to_string(),"expiryDaa":b.expiry_daa.to_string(),"reserved":b.reserved.to_string(),
                "consumed":b.consumed.to_string(),"invalidated":b.invalidated.to_string(),"expired":b.expired.to_string(),
                "unreserved":b.unreserved.to_string()})
        }
    };
    // Global ceilings only. A candidate still needs an eligible market, exact
    // account/model buckets, payout room, Mass and an unspent signed permit.
    let ceiling = if c.suffix_blocks == l.max_blocks {
        0
    } else {
        l.max_orders
            .checked_sub(c.orders)
            .ok_or_else(bad)?
            .min(l.max_delta_bytes.checked_sub(c.delta_bytes).ok_or_else(bad)? / l.reserve_bytes_per_order)
            .min(l.max_disk_bytes.checked_sub(c.disk_bytes).ok_or_else(bad)? / l.reserve_bytes_per_order)
            .min(l.max_changed_keys.checked_sub(c.changed_keys).ok_or_else(bad)? / l.reserve_keys_per_order)
    };
    doc["status"] = json!("observed");
    doc["sample"] = json!({"generation":generation.to_string(),"latestRoot":c.latest_root,
        "checkpoint":{"block":p.block,"root":p.state_root,"utxoRoot":p.utxo_root,"evmRoot":p.evm_root,"accounting":p.accounting},
        "suffixBlocks":dimension(c.suffix_blocks,l.max_blocks)?,"marketBlocks":c.market_blocks.to_string(),
        "orders":dimension(c.orders,l.max_orders)?,"cashFlows":dimension(c.cash_flows,l.max_cash_flows)?,
        "deltaBytes":dimension(c.delta_bytes,l.max_delta_bytes)?,"changedKeys":dimension(c.changed_keys,l.max_changed_keys)?,
        "diskBytes":dimension(c.disk_bytes,l.max_disk_bytes)?,
        "peakAccountBucket":dimension(c.peak_account_bucket,l.max_account_orders)?,
        "peakModelBucket":dimension(c.peak_model_bucket,l.max_model_orders)?,
        "reserveBytesPerOrder":l.reserve_bytes_per_order.to_string(),"reserveKeysPerOrder":l.reserve_keys_per_order.to_string(),
        "nextTemplateGlobalOrderCeiling":ceiling.to_string(),
        "acceptedRate":c.carriers.map(|x|throughput(x,c.suffix_blocks)).transpose()?,"claimBudget":claim_budget});
    Ok(doc)
}

fn num(v: &Value) -> io::Result<u64> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(bad)
}
fn hash(v: &Value) -> io::Result<Hash64> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(bad)
}

pub fn checked_reply(params: &Params, daa: u64, q: Query, raw: &str) -> io::Result<Value> {
    if raw.len() > MAX_BYTES {
        return Err(bad());
    }
    let crate::market_order::Unique(doc) = serde_json::from_str(raw).map_err(|_| bad())?;
    if document(params, daa, q, observation(&doc)?)? != doc {
        return Err(bad());
    }
    Ok(doc)
}

fn observation(doc: &Value) -> io::Result<Observation> {
    let obs = match doc["status"].as_str() {
        Some("pending") => Observation::Pending,
        Some("safety-stop") => Observation::SafetyStop,
        Some("observed") => {
            let s = &doc["sample"];
            let p = &s["checkpoint"];
            let rate = &s["acceptedRate"];
            let budget = &s["claimBudget"];
            let permits = |k: &str| u16::try_from(num(&budget[k])?).map_err(|_| bad());
            let used = |k: &str| num(&s[k]["used"]);
            Observation::Observed {
                generation: num(&s["generation"])?,
                capacity: MarketCapacityV1 {
                    checkpoint: MarketCheckpointV1 {
                        profile: hash(&doc["profileId"])?,
                        block: hash(&p["block"])?,
                        state_root: hash(&p["root"])?,
                        utxo_root: hash(&p["utxoRoot"])?,
                        evm_root: hash(&p["evmRoot"])?,
                        accounting: hash(&p["accounting"])?,
                    },
                    latest_root: hash(&s["latestRoot"])?,
                    suffix_blocks: used("suffixBlocks")?,
                    market_blocks: num(&s["marketBlocks"])?,
                    orders: used("orders")?,
                    cash_flows: used("cashFlows")?,
                    delta_bytes: used("deltaBytes")?,
                    disk_bytes: used("diskBytes")?,
                    changed_keys: used("changedKeys")?,
                    peak_model_bucket: used("peakModelBucket")?,
                    peak_account_bucket: used("peakAccountBucket")?,
                    carriers: if rate.is_null() {
                        None
                    } else {
                        Some(CarrierCounts {
                            palw: num(&rate["palw"])?,
                            heartbeat: num(&rate["heartbeat"])?,
                            base: num(&rate["base"])?,
                            other_control: num(&rate["otherControl"])?,
                            exec_tx: num(&rate["execTx"])?,
                            exec_slice: num(&rate["execSlice"])?,
                            slots: num(&rate["slotSpan"])?,
                            elapsed_ms: num(&rate["elapsedMs"])?,
                        })
                    },
                },
                budget: if budget.is_null() {
                    None
                } else {
                    Some(BudgetView {
                        budget: hash(&budget["budget"])?,
                        final_id: hash(&budget["finalId"])?,
                        provisional: budget["provisional"].as_bool().ok_or_else(bad)?,
                        issued: permits("issued")?,
                        reserved: permits("reserved")?,
                        issued_daa: num(&budget["issuedDaa"])?,
                        expiry_daa: num(&budget["expiryDaa"])?,
                        consumed: permits("consumed")?,
                        expired: permits("expired")?,
                        invalidated: permits("invalidated")?,
                        unreserved: permits("unreserved")?,
                    })
                },
            }
        }
        _ => return Err(bad()),
    };
    Ok(obs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_is_exact_and_single_source() {
        let tip = Hash64::from_u64_word(13);
        let claim = Hash64::from_u64_word(14);
        for claim in [None, Some(claim)] {
            let q = Query { tip, claim };
            assert_eq!(Query::decode(&q.encode()).unwrap(), q);
        }
        for key in [format!("{tip}/"), format!("{tip}/{claim}/{claim}"), format!("{tip}/{}", Hash64::default()), "A".repeat(128)] {
            assert!(Query::decode(&key).is_err());
        }
    }
    #[test]
    fn no_synthetic_rate_or_remaining_space() {
        assert_eq!(dimension(u64::MAX, u64::MAX).unwrap()["remaining"], "0");
        assert!(dimension(2, 1).is_err());
        let mut c = CarrierCounts { heartbeat: 1, exec_tx: 2, exec_slice: 1, slots: 5, elapsed_ms: 5000, ..Default::default() };
        let rates = throughput(c, 1).unwrap();
        assert_eq!(rates["acceptedMicroBps"], "800000");
        assert_eq!(rates["execTxMicroBps"], "400000");
        assert_eq!(rates["heartbeatPpm"], "250000");
        assert_eq!(rates["emptySlots"], "1");
        c.elapsed_ms = 0;
        assert!(throughput(c, 1).unwrap()["acceptedMicroBps"].is_null());
        c.slots = 3;
        assert!(throughput(c, 1).is_err());
        c.slots = u64::MAX;
        c.heartbeat = u64::MAX;
        assert!(throughput(c, 1).is_err());
    }
}
