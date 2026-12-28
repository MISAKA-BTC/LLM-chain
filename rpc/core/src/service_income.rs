//! RFC-0015/0019. One selected payment can contain several service credits.
//! A view binds a single requested contribution to its entire native output.
use kaspa_consensus_core::{
    Hash64,
    config::{gc2_input::sha256_reader, params::Params},
    palw_autonomous_income::{MAX_BUNDLE_EVENTS, NativeServiceIncomeV1, ServiceIncomeEventV1},
    palw_state_v2::gc2_protocol_profile::MinimalContract,
    tx::TransactionOutpoint,
};
use serde_json::{Value, json};
use std::io;

mod contract;
pub mod progress;
pub mod receipt;
mod wallet;
pub use contract::IncomeContract;
pub use wallet::read_income_json;

pub const VIEW: &str = "resident-service-income-v2";
pub const MAX_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Query {
    pub tip: Hash64,
    pub claim: Hash64,
    pub recipient: Hash64,
    pub successor: Option<Hash64>,
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent native service income observation")
}

fn id(raw: &str) -> io::Result<Hash64> {
    if raw.len() != 128 {
        return Err(bad());
    }
    let value = raw.parse::<Hash64>().map_err(|_| bad())?;
    if value == Hash64::default() || value.to_string() != raw {
        return Err(bad());
    }
    Ok(value)
}

impl Query {
    pub fn encode(self) -> String {
        let key = format!("{}/{}/{}", self.tip, self.claim, self.recipient);
        match self.successor {
            Some(job) => format!("{key}/job/{job}"),
            None => key,
        }
    }

    pub fn decode(key: &str) -> io::Result<Self> {
        if key.len() > 4 * 128 + 7 {
            return Err(bad());
        }
        let mut fields = key.split('/');
        let tip = id(fields.next().ok_or_else(bad)?)?;
        let claim = id(fields.next().ok_or_else(bad)?)?;
        let recipient = id(fields.next().ok_or_else(bad)?)?;
        let successor = match fields.next() {
            None => None,
            Some("job") => Some(id(fields.next().ok_or_else(bad)?)?),
            _ => return Err(bad()),
        };
        if fields.next().is_some() || successor == Some(claim) {
            return Err(bad());
        }
        Ok(Self { tip, claim, recipient, successor })
    }
}

pub fn activation(params: &Params, daa: u64) -> io::Result<Hash64> {
    configured(params, daa)?.id()
}

fn configured(params: &Params, daa: u64) -> io::Result<MinimalContract> {
    let profile = params.isolated_gc2_profile_at(daa).ok_or_else(bad)?;
    use kaspa_consensus_core::network::{NetworkId, NetworkType};
    let contract = MinimalContract::at(profile, daa).ok_or_else(bad)?;
    if profile.manifest().genesis != params.genesis.hash || !params.resident_service_v3_active_at(daa) {
        return Err(bad());
    }
    match (contract, profile.public_activation()) {
        (MinimalContract::Isolated(_), None) if params.is_paid_devnet() => {}
        (MinimalContract::Public(stage), Some(public))
            if !params.is_paid_devnet()
                && (stage.is_mainnet() && params.uses_genesis_contract()
                    || !stage.is_mainnet() && params.net == NetworkId::with_suffix(NetworkType::Testnet, 12)) =>
        {
            stage.validate_for_public(&public)?;
        }
        _ => return Err(bad()),
    }
    if params.palw_fast_final600_at(daa) != Some(contract.profile) || params.palw_exec_schedule != Some(contract.schedule) {
        return Err(bad());
    }
    if contract.base_profile_id != profile.id() || contract.genesis != params.genesis.hash {
        return Err(bad());
    }
    Ok(contract)
}

pub fn contributions(proof: &NativeServiceIncomeV1, event: &ServiceIncomeEventV1) -> io::Result<Value> {
    proof.check_bundle()?;
    let mut work = std::collections::BTreeSet::new();
    if !proof.events.contains(event)
        || proof.events.windows(2).any(|pair| pair[0].claim >= pair[1].claim)
        || proof
            .events
            .iter()
            .any(|e| e.protocol_profile != event.protocol_profile || e.allocated_daa != event.allocated_daa || !work.insert(e.work))
    {
        return Err(bad());
    }
    Ok(Value::Array(
        proof
            .events
            .iter()
            .map(|e| {
                json!({
                    "claim":e.claim,"work":e.work,"awardBlock":e.award,"serviceSompi":e.sompi.to_string(),
                    "fundingTransactionId":e.original_funding.transaction_id,"fundingIndex":e.original_funding.index
                })
            })
            .collect(),
    ))
}

fn hash(v: &Value) -> io::Result<Hash64> {
    id(v.as_str().ok_or_else(bad)?)
}
fn number(v: &Value) -> io::Result<u64> {
    let raw = v.as_str().ok_or_else(bad)?;
    let n = raw.parse::<u64>().map_err(|_| bad())?;
    if n.to_string() != raw {
        return Err(bad());
    }
    Ok(n)
}
fn index(v: &Value) -> io::Result<u32> {
    u32::try_from(v.as_u64().ok_or_else(bad)?).map_err(|_| bad())
}

fn check_payment(q: Query, genesis: Hash64, tip_daa: u64, maturity_floor: u64, row: &Value) -> io::Result<()> {
    let items = row["contributions"].as_array().ok_or_else(bad)?;
    if items.is_empty()
        || items.len() > MAX_BUNDLE_EVENTS
        || hash(&row["recipient"])? != q.recipient
        || hash(&row["claim"])? != q.claim
    {
        return Err(bad());
    }
    let allocation_block = hash(&row["allocationBlock"])?;
    let payment_daa = number(&row["paymentDaa"])?;
    let credit = hash(&row["paymentAcceptingBlock"])?;
    hash(&row["class"])?;
    hash(&row["reservation"])?;
    let event = |item: &Value| -> io::Result<ServiceIncomeEventV1> {
        Ok(ServiceIncomeEventV1 {
            claim: hash(&item["claim"])?,
            work: hash(&item["work"])?,
            award: hash(&item["awardBlock"])?,
            protocol_profile: hash(&row["protocolProfile"])?,
            allocated_at: allocation_block,
            allocated_daa: number(&row["allocationDaa"])?,
            recipient: q.recipient,
            sompi: number(&item["serviceSompi"])?,
            original_funding: TransactionOutpoint::new(hash(&item["fundingTransactionId"])?, index(&item["fundingIndex"])?),
        })
    };
    let proof = NativeServiceIncomeV1 {
        genesis,
        recipient: q.recipient,
        allocation_block,
        allocation_root: hash(&row["allocationRoot"])?,
        payment_block: hash(&row["paymentBlock"])?,
        utxo_daa: number(&row["paymentUtxoDaa"])?,
        outpoint: TransactionOutpoint::new(hash(&row["transactionId"])?, index(&row["index"])?),
        sompi: number(&row["outputSompi"])?,
        events: items.iter().map(event).collect::<io::Result<_>>()?,
    };
    if proof.payment_block == allocation_block
        || [allocation_block, proof.payment_block].contains(&credit)
        || [allocation_block, proof.payment_block].contains(&q.tip)
        || number(&row["allocationDaa"])? > payment_daa
        || payment_daa > proof.utxo_daa
        || proof.utxo_daa > tip_daa
        || (credit == q.tip && proof.utxo_daa != tip_daa)
        || row["contributions"] != contributions(&proof, &event(row)?)?
        || hash(&row["incomeId"])? != proof.id()?
        || row["incomeJournalSha256"] != sha256_reader(borsh::to_vec(&proof)?.as_slice())?
        || row["sourceLive"] != q.successor.is_none()
    {
        return Err(bad());
    }
    let direct = row.get("directSpend").ok_or_else(bad)?;
    let Some(offer) = q.successor else {
        return if direct.is_null() { Ok(()) } else { Err(bad()) };
    };
    let accepted = &direct["acceptedOffer"];
    let carrier = hash(&direct["carrierBlock"])?;
    let accepting = hash(&direct["acceptingBlock"])?;
    let carrier_daa = number(&accepted["accepted"]["daa"])?;
    let spend_daa = number(&direct["acceptingDaa"])?;
    let change = number(&direct["changeSompi"])?;
    let fee = number(&direct["feeSompi"])?;
    if change == 0
        || fee == 0
        || change.checked_add(fee) != Some(proof.sompi)
        || hash(&direct["offer"])? != offer
        || hash(&accepted["id"])? != offer
        || accepted["version"] != 2
        || accepted["minimalReview"] != true
        || hash(&accepted["class"])? != hash(&row["class"])?
        || hash(&accepted["job"])? != hash(&direct["job"])?
        || hash(&accepted["accepted"]["block"])? != carrier
        || [allocation_block, proof.payment_block, q.tip].contains(&carrier)
        || [allocation_block, proof.payment_block, credit, carrier].contains(&accepting)
        || credit == q.tip
        || carrier_daa < proof.utxo_daa
        || (carrier == credit && carrier_daa != proof.utxo_daa)
        || spend_daa < carrier_daa
        || spend_daa > tip_daa
        || (accepting == q.tip && spend_daa != tip_daa)
        || spend_daa.checked_sub(proof.utxo_daa).is_none_or(|age| age < maturity_floor)
        || hash(&direct["transactionId"])? == proof.outpoint.transaction_id
        || index(&direct["changeIndex"])? != 0
        || index(&direct["carrierIndex"])? == 0
        || !direct["changeLive"].is_boolean()
    {
        return Err(bad());
    }
    Ok(())
}

/// Check the response contract and accounting identity. This does not
/// independently authenticate a remote node or grant authority to spend.
pub fn checked_reply(params: &Params, daa: u64, q: Query, raw: &str) -> io::Result<Value> {
    IncomeContract::from_params(params, daa)?.check_reply(daa, q, raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn income_v2_requires_exact_subject_and_optional_offer() {
        let q = Query { tip: h(1), claim: h(2), recipient: h(3), successor: Some(h(4)) };
        assert_eq!(Query::decode(&q.encode()).unwrap(), q);
        let key = Query { successor: None, ..q }.encode();
        assert!(Query::decode(&key).unwrap().successor.is_none());
        for bad in [
            format!("{key}/"),
            format!("{key}/job/{}", q.claim),
            format!("{key}/job/{}", Hash64::default()),
            format!("{key}/{}", h(4)),
            format!("{key}/job/{}/0", h(4)),
            format!("{}/{}", q.tip, q.claim),
        ] {
            assert!(Query::decode(&bad).is_err());
        }
    }

    #[test]
    fn one_outpoint_two_contributions_and_historical_change() {
        let mut q = Query { tip: h(1), claim: h(2), recipient: h(3), successor: None };
        let event = ServiceIncomeEventV1 {
            claim: q.claim,
            work: h(4),
            award: h(5),
            protocol_profile: h(6),
            allocated_at: h(7),
            allocated_daa: 20,
            recipient: q.recipient,
            sompi: 30,
            original_funding: TransactionOutpoint::new(h(8), 1),
        };
        let other = ServiceIncomeEventV1 {
            claim: h(9),
            work: h(10),
            award: h(11),
            sompi: 70,
            original_funding: TransactionOutpoint::new(h(12), 0),
            ..event
        };
        let mut proof = NativeServiceIncomeV1 {
            genesis: h(13),
            recipient: q.recipient,
            allocation_block: h(7),
            allocation_root: h(14),
            payment_block: h(15),
            utxo_daa: 25,
            outpoint: TransactionOutpoint::new(h(16), 2),
            sompi: 100,
            events: vec![event, other],
        };
        proof.events.sort_by_key(|e| e.claim);
        let mut row = json!({"claim":q.claim,"recipient":q.recipient,"class":h(17),"work":event.work,
            "serviceSompi":"30","awardBlock":event.award,"protocolProfile":event.protocol_profile,
            "allocationBlock":event.allocated_at,"allocationDaa":"20","allocationRoot":proof.allocation_root,
            "fundingTransactionId":h(8),"fundingIndex":1,"paymentBlock":proof.payment_block,
            "reservation":h(23),"paymentDaa":"21","paymentAcceptingBlock":h(24),"paymentUtxoDaa":"25",
            "transactionId":h(16),"index":2,"outputSompi":"100",
            "contributions":contributions(&proof,&event).unwrap(),"incomeId":proof.id().unwrap(),
            "incomeJournalSha256":sha256_reader(borsh::to_vec(&proof).unwrap().as_slice()).unwrap(),
            "sourceLive":true,"directSpend":null});
        check_payment(q, proof.genesis, 50, 5, &row).unwrap();
        let mut plateau = row.clone();
        plateau["paymentDaa"] = json!("25");
        check_payment(q, proof.genesis, 25, 5, &plateau).unwrap();
        for (key, value) in [
            ("paymentDaa", json!("26")),
            ("paymentDaa", json!("19")),
            ("paymentUtxoDaa", json!("21")),
            ("paymentUtxoDaa", Value::Null),
            ("paymentAcceptingBlock", json!(h(15))),
            ("paymentAcceptingBlock", json!(q.tip)),
            ("serviceSompi", json!("100")),
            ("outputSompi", json!("30")),
            ("index", json!(3)),
            ("incomeId", json!(h(55))),
            ("allocationDaa", json!("020")),
            ("sourceLive", json!(false)),
        ] {
            let mut corrupted = row.clone();
            corrupted[key] = value;
            assert!(check_payment(q, proof.genesis, 50, 5, &corrupted).is_err());
        }
        q.successor = Some(h(18));
        row["sourceLive"] = json!(false);
        row["directSpend"] = json!({"offer":h(18),"carrierBlock":h(19),"acceptingBlock":h(20),
            "acceptingDaa":"30","carrierIndex":1,"transactionId":h(21),"job":h(22),"changeIndex":0,"changeSompi":"94",
            "feeSompi":"6","changeLive":false,"acceptedOffer":{"id":h(18),"job":h(22),"version":2,
            "class":h(17),"minimalReview":true,"accepted":{"block":h(19),"daa":"28"}}});
        check_payment(q, proof.genesis, 50, 5, &row).unwrap();
        assert!(check_payment(q, proof.genesis, 50, 6, &row).is_err());
        assert!(check_payment(q, proof.genesis, 29, 5, &row).is_err());
        row["directSpend"]["feeSompi"] = json!("7");
        assert!(check_payment(q, proof.genesis, 50, 5, &row).is_err());
        proof.events.reverse();
        assert!(contributions(&proof, &event).is_err());
        proof.events.sort_by_key(|e| e.claim);
        proof.events.iter_mut().find(|e| e.claim == other.claim).unwrap().work = event.work;
        assert!(contributions(&proof, &event).is_err());
    }
}
