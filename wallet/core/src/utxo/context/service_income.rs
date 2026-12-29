use super::UtxoContext;
use crate::{
    error::Error,
    result::Result,
    utxo::{Maturity, UtxoEntryId, UtxoEntryReferenceExtension, palw_locks::PalwLocks},
};
use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
use kaspa_rpc_core::{
    RpcTransactionOutpoint,
    service_income::{IncomeContract, Query, receipt::Output},
};
use serde_json::{Value, json};
use std::sync::Arc;

impl UtxoContext {
    pub async fn observe_palw_service_income(
        &self,
        contract: &str,
        claim: &str,
        recipient: &str,
        successor: Option<&str>,
    ) -> Result<String> {
        if claim.len() != 128 || recipient.len() != 128 || successor.is_some_and(|id| id.len() != 128) {
            return Err(Error::custom("invalid service income identifier"));
        }
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = processor.network_id()?;
        if !self.network_matches_processor() {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        if !processor.is_running() || !processor.is_synced() {
            return Err(Error::custom("waiting for synchronized wallet context"));
        }
        let contract = IncomeContract::from_trusted_json(contract, network)?;
        let daa = processor.current_daa_score().ok_or(Error::NotConnected)?;
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let subject = format!("income/{claim}/{recipient}").to_ascii_lowercase();
        let session = crate::utxo::payments::observation_guard(&rpc, &subject)?;
        session()?;
        let result = async {
            let tip = rpc.get_sink().await?.sink;
            let key = match successor {
                Some(offer) => format!("{tip}/{claim}/{recipient}/job/{offer}"),
                None => format!("{tip}/{claim}/{recipient}"),
            };
            let query = Query::decode(&key)?;
            let script = p2pkh_mldsa87_spk(&query.recipient.as_bytes());
            let address = kaspa_txscript::extract_script_pub_key_address(&script, network.into())
                .map_err(|e| Error::custom(e.to_string()))?;
            if !self.addresses().contains(&address) {
                return Err(Error::custom("service recipient is not tracked by this wallet context"));
            }
            let (mut document, source, change, mut progress) = contract.read_progress(rpc.as_ref(), query).await?;

            // Use this connection's observations without replacing the processor's
            // selection cache. In particular a local outgoing hold can precede
            // mempool admission and is independent of the node's PALW locks.
            let held = crate::utxo::payments::held(network).await?;
            let pending = rpc.get_mempool_entries_by_addresses(vec![address.clone()], true, false).await?;
            if pending.iter().any(|group| group.address != address) {
                return Err(Error::StaleUtxoObservation);
            }
            let pending_spend = |output: Output| {
                let point = RpcTransactionOutpoint::from(output.point);
                pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving))
                    .any(|entry| entry.transaction.inputs.iter().any(|input| input.previous_outpoint == point))
            };
            let source_pending = pending_spend(source);
            let change_pending = change.is_some_and(pending_spend);
            let server = rpc.get_server_info().await?;
            if server.network_id != network || !server.is_synced || !server.has_utxo_index || server.virtual_daa_score != daa
                || contract.query_view(rpc.as_ref(), query).await? != document || rpc.get_sink().await?.sink != tip
            {
                return Err(Error::StaleUtxoObservation);
            }

            let view = kaspa_rpc_core::payment_locks::read_payment_locks(rpc.as_ref()).await?;
            if view.network_id != network || view.daa_score != daa || view.sink != tip {
                return Err(Error::StaleUtxoObservation);
            }
            #[cfg(unix)]
            let inventory = || -> Result<_> {
                let genesis = document["genesis"].as_str().and_then(|s| s.parse().ok()).ok_or(Error::StaleUtxoObservation)?;
                let points = std::iter::once(source.point).chain(change.map(|output| output.point));
                Ok(misaka_input_reservations::shared::reserved_read_only(&misaka_input_reservations::root()?, genesis, points)?)
            };
            #[cfg(unix)]
            let local = inventory()?;
            #[cfg(not(unix))]
            let local = [];
            if contract.query_view(rpc.as_ref(), query).await? != document || rpc.get_sink().await?.sink != tip
                || crate::utxo::payments::held(network).await? != held
            {
                return Err(Error::StaleUtxoObservation);
            }
            #[cfg(unix)]
            if inventory()? != local {
                return Err(Error::StaleUtxoObservation);
            }
            let locks = PalwLocks::from_checked(view, local);
            session()?;

            // Connection replacement and local reservations are serialized by
            // the processor. Never hold either wallet lock while awaiting RPC.
            let review = processor.with_utxo_observation_generation(generation, || {
                if !processor.is_running() || !processor.is_synced() || processor.current_daa_score() != Some(daa)
                    || processor.network_id()? != network || !self.network_matches_processor()
                    || !processor.try_rpc_api().is_some_and(|current| Arc::ptr_eq(&current, &rpc))
                {
                    return Err(Error::StaleUtxoObservation);
                }
                let params = processor.network_params()?;
                let context = self.context();
                if !context.addresses.contains(&address) {
                    return Err(Error::StaleUtxoObservation);
                }
                let observe = |output: Output, pending_spend: bool| -> Result<Value> {
                    let id = UtxoEntryId::from(output.point);
                    let Some(entry) = context.map.get(&id) else {
                        // Only the verified receipt can establish consumption.
                        // Absence alone never establishes a payment or spend.
                        if !output.live { return Ok(Value::Null); }
                        return Err(Error::custom("waiting for service output in wallet index"));
                    };
                    if !output.live || entry.id_as_ref() != &id || entry.amount() != output.amount
                        || entry.is_coinbase() != output.coinbase || entry.block_daa_score() != output.daa
                        || entry.script_public_key() != script || entry.address().as_ref() != Some(&address)
                    {
                        return Err(Error::StaleUtxoObservation);
                    }
                    let outgoing = held.contains(&output.point) || context.reserved_for_submission(entry)
                        || processor.outgoing().iter().any(|row| row.value().utxo_entries().contains_key(&id));
                    Ok(json!({
                        "transactionId": output.point.transaction_id, "index": output.point.index,
                        "amountSompi": output.amount.to_string(), "utxoDaa": output.daa.to_string(),
                        "coinbase": output.coinbase, "indexMatched": true,
                        "mature": matches!(entry.maturity(&params, daa), Maturity::Confirmed)
                            && !context.stasis.contains_key(&id) && !context.pending.contains_key(&id),
                        "palwLockedOrReserved": locks.contains(&output.point),
                        "walletOutgoing": outgoing, "pendingSpend": pending_spend,
                        "ordinaryWalletSelectable": !outgoing && !pending_spend && !locks.contains(&output.point)
                            && context.mature.iter().any(|current| current.id_as_ref() == &id)
                            && self.spendable_with_locks(&context, entry, Some(&locks)),
                    }))
                };
                let source_wallet = observe(source, source_pending)?;
                let change_wallet = change.map(|output| observe(output, change_pending)).transpose()?;
                // This observation does not inspect an operator's fee grant,
                // independent Job inputs, stake inventory or signing authority.
                Ok(json!({
                    "kind": "tracked-utxo-context-v1", "virtualDaa": daa.to_string(),
                    "paymentBodyChecked": true, "directJobCarrierChecked": change.is_some(),
                    "sourceWallet": source_wallet, "changeWallet": change_wallet,
                    "sourceSelectable": null, "changeSelectable": null, "spendingAuthorized": false,
                }))
            })?;
            kaspa_rpc_core::service_income::progress::wallet(&mut progress, &review);
            document["serviceProgress"] = progress;
            document["walletReview"] = review;
            Ok(document.to_string())
        }.await;
        // Do not surface an old failure (including one while reading local
        // reservations) as the current Claim's reason for waiting.
        session()?;
        if processor.utxo_observation_generation() != generation || processor.current_daa_score() != Some(daa)
            || !processor.is_running() || !processor.is_synced() || !self.network_matches_processor()
            || processor.network_id()? != network || !processor.try_rpc_api().is_some_and(|current| Arc::ptr_eq(&current, &rpc))
        {
            return Err(Error::StaleUtxoObservation);
        }
        result
    }
}
