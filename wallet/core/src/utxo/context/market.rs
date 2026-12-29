//! Market observations never enter native UTXO totals or grant signing rights.
mod delivery;
mod receipts;

use super::UtxoContext;
use crate::{
    error::Error,
    result::Result,
    rpc::DynRpcApi,
    utxo::payments::{ActiveRead, Publication, begin_adapter_read, observation_guard},
};
use kaspa_consensus_core::{Hash, Hash64, network::NetworkId};
use kaspa_rpc_core::{
    GetMoe3PositionRequest,
    market_action::{ActionCheckpoint, read_action},
    market_capacity::{CapacityContract, read_capacity},
    market_order::OrderUpdate,
    market_payout::{ProtectedPayment, read_protected_payment},
    market_position::{PositionPublication, read_position},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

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

type MarketRequest = (Hash64, Option<(Hash, Hash)>, Request);

enum Request {
    Position(GetMoe3PositionRequest),
    Action(Box<ActionCheckpoint>),
    Payout(Box<ProtectedPayment>),
    IsolatedDelivery(kaspa_rpc_core::delivery_record::DeliveryScope, String, u32, Option<String>),
    Order(OrderUpdate),
    Capacity(CapacityContract, Option<Hash64>, Option<u64>),
}

fn check_clock(active: &AtomicBool, generation: u64, observed: u64) -> Result<()> {
    if !active.load(Ordering::Acquire) || generation != observed {
        return Err(Error::StaleUtxoObservation);
    }
    Ok(())
}

impl UtxoContext {
    fn market_clock(&self, subject: &str) -> Result<Arc<AtomicBool>> {
        static ACTIVE: Mutex<Vec<ActiveRead<super::Inner>>> = Mutex::new(Vec::new());
        begin_adapter_read(&ACTIVE, &self.inner, subject)
    }

    // A local import is allowed while offline. Share the clock of a live
    // read of the same subject if one starts while storage is suspended.
    fn market_storage_guard<'a>(&'a self, network: NetworkId, subject: &str) -> Result<impl Fn() -> Result<()> + use<'a>> {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let local = self.market_clock(subject)?;
        let bound = processor.try_rpc_api();
        let session = bound.as_ref().map(|rpc| observation_guard(rpc, subject)).transpose()?;
        Ok(move || {
            if let Some(current) = &session {
                current()?;
            }
            let same_binding = match (&bound, processor.try_rpc_api()) {
                (None, None) => true,
                (Some(old), Some(current)) => Arc::ptr_eq(old, &current),
                _ => false,
            };
            if !same_binding || !self.network_matches_processor() || processor.network_id()? != network {
                return Err(Error::StaleUtxoObservation);
            }
            check_clock(&local, generation, processor.utxo_observation_generation())
        })
    }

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
        self.read_market(&format!("wallet/position/{model}/{owner}"), genesis, None, Request::Position(request)).await
    }

    /// Pin the trusted contract locally. Store nextPaymentCheckpoint
    /// after consuming both comparisons to track historical outputs.
    /// A handle from remember_moe3_order_update can reopen this history.
    /// For settlement alone, nextCheckpoint is still accepted. Keep the
    /// prior string on null, a superseded read or error. Never send it
    /// to a peer or use it as a spendability decision.
    pub async fn observe_moe3_order_update(
        &self,
        contract: &str,
        order: &str,
        replaced: Option<&str>,
        checkpoint: Option<&str>,
    ) -> Result<String> {
        receipts::observe_order(self, contract, order, replaced, checkpoint).await
    }

    pub async fn observe_moe3_market_capacity(&self, contract: &str, claim: Option<&str>, round: Option<&str>) -> Result<String> {
        let contract = CapacityContract::from_trusted_json(contract, self.processor().network_id()?).map_err(|_| invalid())?;
        let (genesis, params, schedule) = contract.identity();
        let claim = claim.map(id).transpose()?;
        let key = CapacityContract::observation_key(claim);
        let round = round
            .map(|s| s.parse::<u64>().ok().filter(|n| n.to_string() == s && claim.is_some()).ok_or_else(invalid))
            .transpose()?;
        self.read_market(&key, genesis, Some((params, schedule)), Request::Capacity(contract, claim, round)).await
    }

    async fn read_market(
        &self,
        subject: &str,
        genesis: Hash64,
        profile: Option<(Hash, Hash)>,
        request: Request,
    ) -> Result<String> {
        let request = std::future::ready(Ok((genesis, profile, request)));
        self.read_guarded_market(subject, self.processor().network_id()?, request).await
    }

    async fn read_guarded_market(
        &self,
        subject: &str,
        network: NetworkId,
        source: impl std::future::Future<Output = Result<MarketRequest>>,
    ) -> Result<String> {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let local = self.market_clock(subject)?;
        let session = observation_guard(&rpc, subject)?;
        let valid = || {
            session()?;
            check_clock(&local, generation, processor.utxo_observation_generation())?;
            if !self.network_matches_processor()
                || !processor.is_running()
                || !processor.is_synced()
                || processor.network_id()? != network
                || !processor.try_rpc_api().is_some_and(|bound| Arc::ptr_eq(&bound, &rpc))
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        valid()?;
        let request = source.await;
        valid()?;
        let result = Self::read_market_publication(rpc.as_ref(), network, request?).await;
        // Drop stale errors as well as stale successes, including errors
        // from the final tip or generation read after a reconnect.
        valid()?;
        result
    }

    async fn read_market_publication(
        rpc: &DynRpcApi, network: NetworkId, (genesis, profile, request): MarketRequest,
    ) -> Result<String> {
        let publication = Publication::read(rpc).await?;
        let info = rpc.get_server_info().await?;
        if !info.is_synced
            || info.network_id != network
            || publication.genesis != genesis
            || profile.is_some_and(|v| v != (publication.params, publication.schedule))
        {
            return Err(Error::StaleUtxoObservation);
        }
        let tip = rpc.get_sink().await?.sink;
        let cut = match &request {
            Request::Action(_) | Request::Payout(_) | Request::Position(_) | Request::Order(_) | Request::IsolatedDelivery(..) => {
                let selected = PositionPublication::read(rpc, network, genesis, tip).await?;
                if selected.import_epoch().is_some_and(|epoch| epoch != publication.epoch) {
                    return Err(Error::StaleUtxoObservation);
                }
                Some(selected)
            }
            _ => None,
        };
        let result = match request {
            Request::Action(pin) => {
                let cut = cut.as_ref().ok_or(Error::StaleUtxoObservation)?;
                let doc = read_action(rpc, &pin).await?;
                receipts::bind_publication(doc, tip, cut.import_epoch(), cut.virtual_generation(), false)?
            }
            Request::IsolatedDelivery(scope, original, index, report) => {
                let at = cut.as_ref().ok_or(Error::StaleUtxoObservation)?;
                let query = scope.isolated_query(&original, tip, index).map_err(|_| invalid())?
                    .ok_or_else(|| Error::custom("original handoff unavailable or stopped"))?;
                use kaspa_rpc_core::delivery_record::isolated::observe;
                let first = observe(rpc, query, at).await.map_err(|_| Error::StaleUtxoObservation)?;
                if let Some(report) = report {
                    let result = first.compare_receiver_export(&scope, &original, &report);
                    if first != observe(rpc, query, at).await.map_err(|_| Error::StaleUtxoObservation)? {
                        return Err(Error::StaleUtxoObservation);
                    }
                    result.map_err(|_| Error::StaleUtxoObservation)?.to_string()
                } else {
                    first.coordinates().to_string()
                }
            }
            Request::Payout(pin) => {
                let cut = cut.as_ref().ok_or(Error::StaleUtxoObservation)?;
                let doc = read_protected_payment(rpc, &pin).await?;
                receipts::bind_publication(doc, tip, cut.import_epoch(), cut.virtual_generation(), true)?
            }
            Request::Position(mut q) => {
                let cut = cut.as_ref().ok_or(Error::StaleUtxoObservation)?;
                q.parent = tip.to_string();
                let row = read_position(rpc, q.clone()).await?;
                let reserved = if q.bond_txid.is_empty() {
                    cut.wallet_open_sells(rpc, id(&q.owner)?, &row).await?
                } else {
                    // A wallet sell never encumbers its owner's bond.
                    None
                };
                let (board, opening) = cut.owner_book_with_opening(rpc, id(&q.owner)?, &row, reserved, None).await?;
                let again = read_position(rpc, q.clone()).await?;
                if json!(row) != json!(again) {
                    return Err(Error::StaleUtxoObservation);
                }
                json!({"kind":"wallet-moe3-position-v1","readOnly":true,"network":network.to_string(),"genesis":genesis,
                    "request":q,"account":row,"releasedAtoms":row.balance_atoms,"settlement":row.settlement,
                    "selectedBlock":tip,"selectedDaa":cut.selected_daa().map(|v|v.to_string()),"selectedRoot":row.root,
                    "importEpoch":cut.import_epoch().map(|v|v.to_string()),"virtualGeneration":cut.virtual_generation().map(|v|v.to_string()),
                    "selectedBook":board,"selectedListingOrigin":opening,"openSellAtoms":reserved.map(|v|v.to_string()),"spendableAtoms":null,"externalWithdrawalAuthorized":false})
                .to_string()
            }
            Request::Order(update) => {
                let cut = cut.as_ref().ok_or(Error::StaleUtxoObservation)?;
                let raw = update.read_with_refunds(rpc, tip).await?;
                receipts::bind_order_publication(
                    &raw, tip, cut.selected_daa(), cut.import_epoch(), cut.virtual_generation(),
                )?;
                raw
            }
            Request::Capacity(contract, claim, round) => {
                let doc = read_capacity(rpc, &contract, claim, round).await?;
                if doc["tip"] != tip.to_string() {
                    return Err(Error::StaleUtxoObservation);
                }
                doc.to_string()
            }
        };
        publication.recheck(rpc).await?;
        let after = rpc.get_server_info().await?;
        if !after.is_synced || after.network_id != network || rpc.get_sink().await?.sink != tip {
            return Err(Error::StaleUtxoObservation);
        }
        if let Some(before) = cut {
            if before != PositionPublication::read(rpc, network, genesis, tip).await? {
                return Err(Error::StaleUtxoObservation);
            }
        }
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
