//! Independent, local read rules. Never accept the answering peer's policy
//! as application configuration. The full adoption descriptor preserves the
//! original signed Job profile, including integer widths and identity domain.
use super::{MAX_BYTES, MinimalContract, Params, Query, VIEW, bad, check_payment, configured, hash, number};
use kaspa_consensus_core::{
    Hash, Hash64,
    network::{NetworkId, NetworkType},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;

const KIND: &str = "resident-income-contract-v1";
const MAX_STAGE: usize = kaspa_consensus_core::palw_gc2::minimal_activation_v1::MAX_BYTES;
const LIMIT: usize = 2 * MAX_STAGE + 2048;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    network: NetworkId,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    resident_daa: String,
    coinbase_maturity: String,
    minimal_activation_id: Hash64,
    minimal_activation_hex: String,
}

pub struct IncomeContract {
    pub(super) network: NetworkId,
    params: Hash,
    schedule: Hash,
    resident: u64,
    pub(super) maturity: u64,
    pub(super) stage: MinimalContract,
}

fn decimal(raw: &str) -> io::Result<u64> {
    raw.parse::<u64>().ok().filter(|n| n.to_string() == raw).ok_or_else(bad)
}

impl IncomeContract {
    pub fn from_params(params: &Params, daa: u64) -> io::Result<Self> {
        let stage = configured(params, daa)?;
        Ok(Self {
            network: params.net,
            params: params.consensus_params_id(),
            schedule: params.consensus_schedule_id(),
            resident: params.palw_resident_service_v3.ok_or_else(bad)?,
            maturity: params.coinbase_maturity(),
            stage,
        })
    }

    pub fn encode(&self) -> io::Result<String> {
        let bytes = match &self.stage {
            MinimalContract::Isolated(s) => borsh::to_vec(s)?,
            MinimalContract::Public(s) => s.to_bytes()?,
        };
        if bytes.len() > MAX_STAGE {
            return Err(bad());
        }
        let wire = Wire {
            kind: KIND.into(),
            network: self.network,
            consensus_params_id: self.params,
            consensus_schedule_id: self.schedule,
            resident_daa: self.resident.to_string(),
            coinbase_maturity: self.maturity.to_string(),
            minimal_activation_id: self.stage.id()?,
            minimal_activation_hex: hex::encode(bytes),
        };
        serde_json::to_string(&wire).map_err(|_| bad())
    }

    /// The independent configuration is trusted as a whole, including the
    /// maturity floor. The Minimal ID alone does not commit to that floor.
    pub fn from_trusted_json(text: &str, network: NetworkId) -> io::Result<Self> {
        if text.len() > LIMIT {
            return Err(bad());
        }
        let wire: Wire = serde_json::from_str(text).map_err(|_| bad())?;
        let resident = decimal(&wire.resident_daa)?;
        if wire.kind != KIND
            || wire.network != network
            || wire.consensus_params_id == Hash::default()
            || wire.consensus_schedule_id == Hash::default()
            || resident == u64::MAX
            || wire.minimal_activation_hex.len() > MAX_STAGE * 2
        {
            return Err(bad());
        }
        let bytes = hex::decode(&wire.minimal_activation_hex).map_err(|_| bad())?;
        if hex::encode(&bytes) != wire.minimal_activation_hex {
            return Err(bad());
        }
        let stage = if network == NetworkId::with_suffix(NetworkType::Devnet, 1) {
            super::receipt::preflight_isolated_activation(&bytes)?;
            MinimalContract::Isolated(borsh::from_slice(&bytes)?)
        } else {
            super::receipt::preflight_public_activation(bytes.get(8..).ok_or_else(bad)?)?;
            let public = kaspa_consensus_core::palw_gc2::public_minimal_activation_v1::PublicMinimalActivationV1::from_bytes(&bytes)?;
            if !(public.is_mainnet() && network == kaspa_consensus_core::palw_gc2::public_activation::genesis_contract_network(public.genesis)
                || !public.is_mainnet() && network == NetworkId::with_suffix(NetworkType::Testnet, 12))
            {
                return Err(bad());
            }
            MinimalContract::Public(public)
        };
        // id() revalidates the descriptor, native profile and adopted clock.
        if stage.id()? != wire.minimal_activation_id || !stage.profile.active_at(resident) {
            return Err(bad());
        }
        Ok(Self {
            network,
            params: wire.consensus_params_id,
            schedule: wire.consensus_schedule_id,
            resident,
            maturity: decimal(&wire.coinbase_maturity)?,
            stage,
        })
    }

    pub fn check_reply(&self, daa: u64, q: Query, raw: &str) -> io::Result<Value> {
        if raw.len() > MAX_BYTES || Query::decode(&q.encode())? != q || daa < self.resident || daa < self.stage.activation_daa {
            return Err(bad());
        }
        let mut doc: Value = serde_json::from_str(raw).map_err(|_| bad())?;
        self.binding()?.validate(&doc, daa, q)?;
        check_payment(q, self.stage.genesis, daa, self.maturity, &doc["state"])?;
        doc["network"] = Value::String(self.network.to_string());
        Ok(doc)
    }

    fn binding(&self) -> io::Result<Binding> {
        Ok(Binding {
            network: self.network,
            genesis: self.stage.genesis,
            params: self.params,
            schedule: self.schedule,
            activation: self.stage.id()?,
            profile: self.stage.base_profile_id,
            start: self.stage.activation_daa,
        })
    }
}

struct Binding {
    network: NetworkId,
    genesis: Hash64,
    params: Hash,
    schedule: Hash,
    activation: Hash64,
    profile: Hash64,
    start: u64,
}

impl Binding {
    fn validate(&self, doc: &Value, daa: u64, q: Query) -> io::Result<()> {
        if doc["version"] != 2
            || doc["kind"] != VIEW
            || doc["readOnly"] != true
            || doc["spendingAuthorized"] != false
            || doc.get("walletReview").is_some() || doc.get("serviceProgress").is_some()
            || doc["found"] != true
            || hash(&doc["selectedBlock"])? != q.tip
            || number(&doc["selectedDaa"])? != daa
            || hash(&doc["genesis"])? != self.genesis
            || doc["consensusParamsId"] != json!(self.params)
            || doc["consensusScheduleId"] != json!(self.schedule)
            || hash(&doc["nativeMinimalActivation"])? != self.activation
            || hash(&doc["configuredMinimalActivation"])? != self.activation
            || hash(&doc["state"]["protocolProfile"])? != self.profile
            || number(&doc["state"]["allocationDaa"])? < self.start
        {
            return Err(bad());
        }
        number(&doc["importEpoch"])?;
        number(&doc["virtualGeneration"])?;
        hash(&doc["nativePostStateRoot"])?;
        let network = self.network.to_string();
        if doc.get("network").is_some_and(|value| value.as_str() != Some(network.as_str())) {
            return Err(bad());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallet_rejects_cross_chain_income_and_wallet_fields_from_the_node() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), claim: h(2), recipient: h(3), successor: None };
        let p = Binding {
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: h(4),
            params: Hash::from_u64_word(5),
            schedule: Hash::from_u64_word(6),
            activation: h(7),
            profile: h(8),
            start: 100,
        };
        let doc = json!({"version":2,"kind":VIEW,"readOnly":true,"spendingAuthorized":false,"found":true,
            "selectedBlock":q.tip,"selectedDaa":"106","genesis":p.genesis,"consensusParamsId":p.params,
            "consensusScheduleId":p.schedule,"configuredMinimalActivation":p.activation,
            "nativeMinimalActivation":p.activation,"nativePostStateRoot":h(9),"importEpoch":"8",
            "virtualGeneration":"9007199254740993","state":{"allocationDaa":"100","protocolProfile":p.profile}});
        p.validate(&doc, 106, q).unwrap();
        assert!(p.validate(&doc, 107, q).is_err());
        for (key, value) in [
            ("network", json!("testnet-12")),
            ("genesis", json!(h(91))),
            ("walletReview", json!({"spendingAuthorized":true})),
            ("nativeMinimalActivation", json!(h(90))),
            ("consensusScheduleId", json!(p.params)),
            ("importEpoch", json!(8)),
            ("virtualGeneration", json!("01")),
            ("spendingAuthorized", json!(true)),
            ("selectedBlock", json!(h(92))),
        ] {
            let mut other = doc.clone();
            other[key] = value;
            assert!(p.validate(&other, 106, q).is_err(), "{key}");
        }
        for (key, value) in [("allocationDaa", json!("99")), ("protocolProfile", json!(h(99)))] {
            let mut other = doc.clone();
            other["state"][key] = value;
            assert!(p.validate(&other, 106, q).is_err());
        }
    }

    #[test]
    fn pinned_integer_limits_are_canonical_and_unknown_contracts_fail() {
        assert_eq!(decimal(&u64::MAX.to_string()).unwrap(), u64::MAX);
        for s in ["-1", "00", " 1", "+1", "1.0", "18446744073709551616"] {
            assert!(decimal(s).is_err());
        }
        let net = NetworkId::new(NetworkType::Mainnet);
        for raw in ["{}", "null", &" ".repeat(LIMIT + 1)] {
            assert!(IncomeContract::from_trusted_json(raw, net).is_err());
        }
    }
}
