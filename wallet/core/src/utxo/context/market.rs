//! Market observations never enter native UTXO totals or grant signing rights.
use super::UtxoContext;
use crate::{
    error::Error,
    result::Result,
    utxo::payments::{Publication, observation_guard},
};
use kaspa_consensus_core::{Hash, Hash64};
use kaspa_rpc_core::{
    GetMoe3PositionRequest,
    market_action::{ActionCheckpoint, read_action},
    market_capacity::{CapacityContract, read_capacity},
    market_order::OrderUpdate,
    market_payout::{ProtectedPayment, read_protected_payment},
    market_position::{PositionPublication, read_position},
};
use serde_json::{Value, json};
use std::sync::Arc;

fn invalid() -> Error {
    Error::custom("invalid market subject or pinned contract")
}

fn id(raw: &str) -> Result<Hash64> {
    raw.parse::<Hash64>().ok().filter(|n| *n != Hash64::default() && n.to_string() == raw).ok_or_else(invalid)
}

fn bond(raw: Option<&str>) -> Result<(String, u32)> {
    let Some(raw) = raw else { return Ok((String::new(), 0)) };
    let (tx, i) = raw.split_once(':').ok_or_else(invalid)?;
    Ok((id(tx)?.to_string(), i.parse::<u32>().ok().filter(|v| v.to_string() == i).ok_or_else(invalid)?))
}

enum Request {
    Position(GetMoe3PositionRequest),
    Action(Box<ActionCheckpoint>),
    Payout(Box<ProtectedPayment>),
    Order(OrderUpdate),
    Capacity(CapacityContract, Option<Hash64>, Option<u64>),
}

impl UtxoContext {
    /// Query a single wallet or bond account. Spender defaults to the owner.
    /// The selected ledger balance does not include a second copy of open sells.
    pub async fn observe_moe3_position(
        &self,
        genesis: &str,
        model: &str,
        owner: &str,
        spender: Option<&str>,
        outpoint: Option<&str>,
    ) -> Result<String> {
        let genesis = id(genesis)?;
        let (bond_txid, bond_index) = bond(outpoint)?;
        let request = GetMoe3PositionRequest {
            parent: String::new(),
            model: id(model)?.to_string(),
            owner: id(owner)?.to_string(),
            spender: id(spender.unwrap_or(owner))?.to_string(),
            bond_txid,
            bond_index,
        };
        self.read_market(&format!("position/{model}/{owner}"), genesis, None, Request::Position(request)).await
    }

    /// Persist nextCheckpoint only after displaying both orders. Preserve
    /// the old checkpoint on failure, null or a superseded read.
    pub async fn observe_moe3_order_update(
        &self,
        contract: &str,
        order: &str,
        replaced: Option<&str>,
        checkpoint: Option<&str>,
    ) -> Result<String> {
        let network = self.processor().network_id()?;
        let request = OrderUpdate::parse(network, contract, order, replaced, checkpoint)?;
        let scope: Value = serde_json::from_str(contract).map_err(|_| invalid())?;
        let hash = |name: &str| scope[name].as_str().and_then(|s| s.parse::<Hash>().ok()).ok_or_else(invalid);
        let genesis = id(scope["genesis"].as_str().ok_or_else(invalid)?)?;
        self.read_market(
            &format!("order/{order}"),
            genesis,
            Some((hash("consensusParamsId")?, hash("consensusScheduleId")?)),
            Request::Order(request),
        )
        .await
    }

    pub async fn observe_moe3_market_capacity(&self, contract: &str, claim: Option<&str>, round: Option<&str>) -> Result<String> {
        let contract = CapacityContract::from_trusted_json(contract, self.processor().network_id()?).map_err(|_| invalid())?;
        let (genesis, params, schedule) = contract.identity();
        let key = format!("capacity/{}", claim.unwrap_or(""));
        let claim = claim.map(id).transpose()?;
        let round = round
            .map(|s| s.parse::<u64>().ok().filter(|n| n.to_string() == s && claim.is_some()).ok_or_else(invalid))
            .transpose()?;
        self.read_market(&key, genesis, Some((params, schedule)), Request::Capacity(contract, claim, round)).await
    }

    /// Recheck a market action against its trusted local signed receipt.
    /// Historical account changes must never be added to current UTXO totals.
    pub async fn observe_moe3_action_receipt(&self, transaction: &str, checkpoint: &str) -> Result<String> {
        let pin = ActionCheckpoint::parse(checkpoint, self.processor().network_id()?, id(transaction)?).map_err(|_| invalid())?;
        let (genesis, params, schedule) = pin.identity();
        self.read_market(&format!("market-action/{transaction}"), genesis, Some((params, schedule)), Request::Action(Box::new(pin))).await
    }

    /// Review a previously protected native P2 payment. Never create an
    /// output, release a local input or authorize an external provider.
    pub async fn observe_market_payout_receipt(&self, request: &str, checkpoint: &str) -> Result<String> {
        let pin = ProtectedPayment::parse(checkpoint, self.processor().network_id()?, id(request)?).map_err(|_| invalid())?;
        let (genesis, params, schedule) = pin.identity();
        self.read_market(&format!("payout/{request}"), genesis, Some((params, schedule)), Request::Payout(Box::new(pin))).await
    }

    async fn read_market(
        &self,
        subject: &str,
        genesis: Hash64,
        profile: Option<(Hash, Hash)>,
        request: Request,
    ) -> Result<String> {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = processor.network_id()?;
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let session = observation_guard(&rpc, &format!("wallet/{subject}"))?;
        let valid = || {
            session()?;
            if !self.network_matches_processor()
                || !processor.is_running()
                || !processor.is_synced()
                || processor.utxo_observation_generation() != generation
                || processor.network_id()? != network
                || !processor.try_rpc_api().is_some_and(|bound| Arc::ptr_eq(&bound, &rpc))
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        valid()?;
        let publication = Publication::read(rpc.as_ref()).await?;
        let info = rpc.get_server_info().await?;
        if !info.is_synced
            || info.network_id != network
            || publication.genesis != genesis
            || profile.is_some_and(|v| v != (publication.params, publication.schedule))
        {
            return Err(Error::StaleUtxoObservation);
        }
        let tip = rpc.get_sink().await?.sink;
        let result = match request {
            Request::Action(pin) => {
                let result = read_action(rpc.as_ref(), &pin).await;
                valid()?;
                let doc = result?;
                if doc["tip"] != tip.to_string() {
                    return Err(Error::StaleUtxoObservation);
                }
                doc.to_string()
            }
            Request::Payout(pin) => {
                let doc = read_protected_payment(rpc.as_ref(), &pin).await?;
                if doc["tip"] != tip.to_string() {
                    return Err(Error::StaleUtxoObservation);
                }
                doc.to_string()
            }
            Request::Position(mut q) => {
                let cut = PositionPublication::read(rpc.as_ref(), network, genesis, tip).await?;
                q.parent = tip.to_string();
                let row = read_position(rpc.as_ref(), q.clone()).await?;
                let reserved = if q.bond_txid.is_empty() {
                    cut.wallet_open_sells(rpc.as_ref(), id(&q.owner)?, &row).await?
                } else {
                    // A wallet sell never encumbers its owner's bond.
                    None
                };
                let again = read_position(rpc.as_ref(), q.clone()).await?;
                let last = PositionPublication::read(rpc.as_ref(), network, genesis, tip).await?;
                if cut != last {
                    return Err(Error::StaleUtxoObservation);
                }
                if json!(row) != json!(again) {
                    return Err(Error::StaleUtxoObservation);
                }
                json!({"kind":"wallet-moe3-position-v1","readOnly":true,"network":network.to_string(),"genesis":genesis,
                    "request":q,"account":row,"releasedAtoms":row.balance_atoms,"settlement":row.settlement,
                    "selectedBlock":tip,"selectedDaa":cut.selected_daa().map(|v|v.to_string()),"selectedRoot":row.root,
                    "importEpoch":cut.import_epoch().map(|v|v.to_string()),"virtualGeneration":cut.virtual_generation().map(|v|v.to_string()),
                    "openSellAtoms":reserved.map(|v|v.to_string()),"spendableAtoms":null,"externalWithdrawalAuthorized":false})
                .to_string()
            }
            Request::Order(update) => {
                let (current, old) = update.read_pair(rpc.as_ref(), tip).await?;
                update.finish(tip, current, old)?
            }
            Request::Capacity(contract, claim, round) => {
                let doc = read_capacity(rpc.as_ref(), &contract, claim, round).await?;
                if doc["tip"] != tip.to_string() {
                    return Err(Error::StaleUtxoObservation);
                }
                doc.to_string()
            }
        };
        publication.recheck(rpc.as_ref()).await?;
        let after = rpc.get_server_info().await?;
        if !after.is_synced || after.network_id != network || rpc.get_sink().await?.sink != tip {
            return Err(Error::StaleUtxoObservation);
        }
        valid()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn position_scope_keeps_wallet_and_bond_zero_distinct() {
        let tx = Hash64::from_u64_word(22).to_string();
        assert_eq!(bond(None).unwrap(), (String::new(), 0));
        assert_eq!(bond(Some(&format!("{tx}:0"))).unwrap(), (tx.clone(), 0));
        for invalid in ["", ":0", &format!("{tx}:00"), &format!("{tx}:4294967296")] {
            assert!(bond(Some(invalid)).is_err());
        }
    }
}
