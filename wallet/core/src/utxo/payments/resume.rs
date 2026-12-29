//! Explicit first dispatch of a durable, ordinary native payment. This is
//! deliberately not a relay API for role operations or uncertain deliveries.
use super::{Dispatch, Error, Payment, Phase, Result, State, read_payment_locks, reconcile_with_view, session_guard, store};
use crate::utxo::{Maturity, UtxoContext, UtxoEntryId, UtxoEntryReference, UtxoEntryReferenceExtension};
use kaspa_consensus_core::{
    network::NetworkId,
    subnets::SUBNETWORK_ID_NATIVE,
    tx::{Transaction, TransactionId},
};
use kaspa_rpc_core::{RpcTransaction, RpcTransactionOutpoint, payment_locks::payment_receipt};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

impl Payment {
    fn digest(&self) -> Result<String> {
        Ok(format!("{:x}", Sha256::digest(borsh::to_vec(&self.original)?)))
    }

    fn ordinary_unsent(&self) -> bool {
        self.phase.is_signed()
            && self.selected.is_none()
            && self.revoked.is_none()
            && self.original.subnetwork_id == SUBNETWORK_ID_NATIVE
            && self.original.payload.is_empty()
            && self.original.gas == 0
            && !self.original.inputs.is_empty()
            && !self.original.outputs.is_empty()
            && self.original.inputs.iter().all(|i| !i.signature_script.is_empty())
    }

    pub(super) fn status(&self, state: &State, reason: Option<&str>) -> Result<String> {
        Ok(self.observed_status(state, reason, None)?.to_string())
    }

    pub(super) fn observed_status(&self, state: &State, reason: Option<&str>, live: Option<&super::Live>) -> Result<serde_json::Value> {
        if let Some(view) = live
            && (reason.is_some() || Some(view.tip) != state.cursor || state.network != view.network.to_string()
                || self.phase.genesis().is_some_and(|genesis| genesis != view.genesis()))
        {
            return Err(Error::StaleUtxoObservation);
        }
        #[cfg(unix)]
        let delivery_hold = if self.ordinary_unsent() && reason.is_none() {
            let ready = || -> Result<()> {
                let genesis = self.phase.genesis().ok_or(Error::PaymentHistoryUnavailable("paymentDispatchEvidenceMissing"))?;
                let proof = misaka_input_reservations::PaymentDelivery::new(genesis, self.original.id(), &self.original)?;
                super::reservations::require_ready(&proof)
            };
            match ready() {
                Ok(()) => None,
                Err(Error::PaymentHistoryUnavailable(reason)) => Some(reason),
                Err(_) => Some("paymentDispatchEvidenceUnavailable"),
            }
        } else {
            None
        };
        #[cfg(not(unix))]
        let delivery_hold: Option<&str> = None;
        self.status_with_delivery(state, reason, delivery_hold, live)
    }

    fn status_with_delivery(&self, state: &State, reason: Option<&str>, delivery_hold: Option<&str>, live: Option<&super::Live>) -> Result<serde_json::Value> {
        let phase = match self.phase {
            Phase::Signed | Phase::SignedBound(_) if delivery_hold.is_some() || self.selected.is_some() || self.revoked.is_some() => {
                "dispatchUnknown"
            }
            Phase::Signing { .. } | Phase::SigningBound { .. } | Phase::LegacySigningBound { .. } => "signingStateUncertain",
            Phase::Signed | Phase::SignedBound(_) => "signed",
            Phase::DispatchUnknown | Phase::DispatchBound(_) | Phase::Recovered { .. } => "dispatchUnknown",
            Phase::RpcReceived | Phase::RpcReceivedBound(_) => "rpcReceived",
            Phase::Recorded(record) => if record.acknowledged { "rpcReceived" } else { "dispatchUnknown" },
        };
        let transport = match self.phase {
            Phase::Recorded(record) => Some(record.receipt()),
            _ => None,
        };
        let intent_fee = self.phase.signing_fee().map(|fee| fee.to_string());
        let recovery = match self.phase {
            Phase::Recovered { fee, backup, .. } => Some(json!({
                "backupSha256": faster_hex::hex_string(&backup),
                "feeSompi": fee.to_string(),
                "genesis": self.phase.genesis(),
            })),
            _ => None,
        };
        let signed_digest = if intent_fee.is_some() { None } else { Some(self.digest()?) };
        let selected = self.selected.filter(|_| reason.is_none());
        let awaiting = phase == "dispatchUnknown" && selected.is_none();
        let outputs = self
            .original
            .outputs
            .iter()
            .map(|output| {
                json!({
                    "amountSompi": output.value.to_string(),
                    "scriptVersion": output.script_public_key.version(),
                    "scriptHex": faster_hex::hex_string(output.script_public_key.script()),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "network": state.network, "genesis": self.phase.genesis(), "transactionId": self.original.id(), "originalSink": self.anchor,
            "journalRevision": state.revision.to_string(),
            "signedHash": signed_digest.as_ref().map(|_| kaspa_consensus_core::hashing::tx::hash(&self.original)),
            "observedSink": state.cursor.filter(|_| reason.is_none()), "historyCursor": state.cursor,
            "historyComplete": reason.is_none(), "observedPublication": live.map(super::Live::receipt),
            "holdReason": reason.or(delivery_hold).or(intent_fee.as_ref().map(|_| "signingStateUncertain"))
                .or(awaiting.then_some("dispatchUnknown")),
            "resumeCondition": reason.filter(|&r| r == "paymentReservationUnavailable")
                .map(|_| "restoreOriginalInputReservation")
                .or(delivery_hold.map(|r| if r == "paymentDispatchConsumed" {
                    "awaitSelectedOriginalWithoutResending"
                } else {
                    "restoreOriginalReservationAndDispatchEvidence"
                }))
                .or(intent_fee.as_ref().map(|_| "locateSignedOriginalWithoutResigning"))
                .or(reason.map(|_| "synchronizeSelectedHistoryFromCursor"))
                .or(awaiting.then_some("awaitSelectedOriginalWithoutResending")),
            "dispatch": phase, "transportAttempt": transport, "localRecovery": recovery, "selectedBlock": selected.map(|(block,_)| block),
            "observedDaa": selected.map(|(_,daa)| daa.to_string()),
            "revokedBlock": self.revoked.filter(|_| reason.is_none()),
            "selectedLocation": self.locations.selected.filter(|_| reason.is_none()).map(|p| p.receipt()),
            "revokedLocation": self.locations.revoked.filter(|_| reason.is_none()).map(|p| p.receipt()),
            "inputsHeld": true, "settled": null, "automaticRetry": false,
            "reservationVerified": (state.version == 3 && reason.is_none()).then_some(true),
            "firstDispatchReviewable": self.ordinary_unsent() && reason.is_none() && delivery_hold.is_none(),
            "signedBorshSha256": signed_digest, "signingIntentFeeSompi": intent_fee, "outputs": outputs,
        }))
    }
}

impl State {
    fn review(&self, id: TransactionId, digest: &str) -> Result<&Payment> {
        let row = self.rows.iter().find(|row| row.original.id() == id).ok_or_else(|| Error::custom("unknown signed payment"))?;
        if digest.len() != 64 || row.digest()? != digest || !row.original.id_is_current() {
            return Err(Error::custom("payment differs from the reviewed signed original"));
        }
        if !row.ordinary_unsent() {
            return Err(Error::custom("payment needs reconciliation, not first dispatch"));
        }
        Ok(row)
    }

    #[cfg(test)]
    fn claim(&mut self, id: TransactionId, digest: &str) -> Result<()> {
        let original = self.review(id, digest)?.original.clone();
        self.dispatch_sealed(&original)
    }
}

pub(super) fn checked_fee(tx: &Transaction, total: u64, limit: u64) -> Result<u64> {
    let fee = tx
        .outputs
        .iter()
        .try_fold(total, |remaining, output| remaining.checked_sub(output.value))
        .ok_or_else(|| Error::custom("signed payment outputs exceed selected inputs"))?;
    if fee > limit {
        return Err(Error::custom("signed payment exceeds the approved fee"));
    }
    Ok(fee)
}

impl UtxoContext {
    /// IDs for local first-dispatch review after the wallet has rescanned.
    /// Never disclose another account's signed data or treat this as approval.
    pub async fn pending_payment_ids(&self) -> Result<Vec<String>> {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = processor.network_id()?;
        let state = store::load(network).await?;
        if store::load(network).await?.revision != state.revision {
            return Err(Error::StaleUtxoObservation);
        }
        processor.with_utxo_observation_generation(generation, || {
            if !self.network_matches_processor() || processor.network_id()? != network {
                return Err(Error::UtxoContextNetworkMismatch);
            }
            let context = self.context();
            Ok(state
                .rows
                .iter()
                .filter(|row| {
                    row.original.inputs.iter().all(|input| context.map.contains_key(&UtxoEntryId::from(input.previous_outpoint)))
                })
                .map(|row| row.original.id().to_string())
                .collect())
        })
    }

    fn resume_inputs(&self, tx: &Transaction, network: NetworkId, daa: u64) -> Result<Vec<UtxoEntryReference>> {
        let processor = self.processor();
        let params = processor.network_params()?;
        let addresses = self.addresses();
        let context = self.context();
        let mut entries = Vec::with_capacity(tx.inputs.len());
        for input in &tx.inputs {
            let id = UtxoEntryId::from(input.previous_outpoint);
            let entry = context.map.get(&id).ok_or_else(|| Error::custom("payment input missing from wallet rescan"))?;
            let address = kaspa_txscript::extract_script_pub_key_address(&entry.script_public_key(), network.into())
                .map_err(|_| Error::custom("unsupported payment source"))?;
            if !addresses.contains(&address)
                || entry.address().as_ref() != Some(&address)
                || !matches!(entry.maturity(&params, daa), Maturity::Confirmed)
                || context.pending.contains_key(&id)
                || context.stasis.contains_key(&id)
                || !context.mature.iter().any(|coin| coin.id_as_ref() == &id)
                || processor.outgoing().iter().any(|row| row.utxo_entries().contains_key(&id))
            {
                return Err(Error::custom("payment input not mature, tracked or free of competing submissions"));
            }
            entries.push(entry.clone());
        }
        Ok(entries)
    }

    /// A local caller must review the stored original and supply its digest
    /// and native fee limit. Never regenerate, replace or automatically sign.
    pub async fn resume_signed_payment(&self, id: TransactionId, digest: &str, max_fee_sompi: u64) -> Result<TransactionId> {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = processor.network_id()?;
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let session = session_guard(&rpc);
        let current = || {
            session()?;
            if !self.network_matches_processor()
                || processor.network_id()? != network
                || !processor.is_running()
                || !processor.is_synced()
                || processor.utxo_observation_generation() != generation
                || !processor.try_rpc_api().is_some_and(|api| Arc::ptr_eq(&api, &rpc))
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        current()?;
        let (mut state, publication) = reconcile_with_view(processor).await?;
        let publication = publication.ok_or(Error::StaleUtxoObservation)?;
        current()?;
        state.check_genesis(publication.genesis())?;
        state.review(id, digest)?;
        if matches!(state.observe_pending(id, rpc.as_ref(), &publication, &current).await?, Some((super::PoolObservation::Present, _))) {
            return Err(Error::PaymentHistoryUnavailable("paymentOriginalAlreadyExposed"));
        }
        let row = state.review(id, digest)?;
        let tx = row.original.clone();
        #[cfg(unix)]
        super::reservations::require_ready(&misaka_input_reservations::PaymentDelivery::new(publication.genesis(), id, &tx)?)?;
        let view = read_payment_locks(rpc.as_ref()).await?;
        publication.check_locks(&view)?;
        if view.network_id != network || state.cursor != Some(view.sink) || processor.current_daa_score() != Some(view.daa_score) {
            return Err(Error::StaleUtxoObservation);
        }
        view.check(tx.inputs.iter().map(|input| input.previous_outpoint))?;
        // A same-network custom genesis must also have the original review
        // anchor. Missing history is not proof of an unspent payment.
        super::acceptance::check_anchor(rpc.as_ref(), row.anchor).await?;
        current()?;
        let inputs = || processor.with_utxo_observation_generation(generation, || self.resume_inputs(&tx, network, view.daa_score));
        let entries = inputs()?;
        let total = entries
            .iter()
            .try_fold(0u64, |sum, entry| sum.checked_add(entry.amount()))
            .ok_or_else(|| Error::custom("payment input amount overflow"))?;
        checked_fee(&tx, total, max_fee_sompi)?;
        let addresses: HashSet<_> = entries.iter().filter_map(|entry| entry.address()).collect();
        let positions: HashMap<_, _> =
            tx.inputs.iter().enumerate().map(|(i, input)| (RpcTransactionOutpoint::from(input.previous_outpoint), i)).collect();
        let mut pending: HashSet<_> = positions.keys().copied().collect();
        for entry in rpc.get_utxos_by_addresses(addresses.iter().cloned().collect()).await? {
            let Some(&index) = positions.get(&entry.outpoint) else {
                continue;
            };
            let local = &entries[index];
            if !pending.remove(&entry.outpoint)
                || entry.address != local.address()
                || entry.utxo_entry.amount != local.amount()
                || entry.utxo_entry.block_daa_score != local.block_daa_score()
                || entry.utxo_entry.is_coinbase != local.is_coinbase()
                || entry.utxo_entry.script_public_key != local.script_public_key()
            {
                return Err(Error::StaleUtxoObservation);
            }
        }
        if !pending.is_empty() {
            return Err(Error::custom("signed payment inputs missing from selected ledger"));
        }
        let pending = rpc.get_mempool_entries_by_addresses(addresses.iter().cloned().collect(), true, false).await?;
        for group in pending {
            if !addresses.contains(&group.address)
                || group
                    .sending
                    .iter()
                    .chain(&group.receiving)
                    .any(|entry| entry.transaction.inputs.iter().any(|input| positions.contains_key(&input.previous_outpoint)))
            {
                return Err(Error::custom("potential payment input conflict in mempool"));
            }
        }
        publication.recheck(rpc.as_ref()).await?;
        current()?;
        state.review(id, digest)?;
        let attempt = Dispatch::commit(&mut state, network, &tx, &publication, &rpc).await?;
        let _guard = processor.notification_lock().await;
        let ready = async {
            let after = read_payment_locks(rpc.as_ref()).await?;
            current()?;
            if !after.same_view(&view) || processor.current_daa_score() != Some(view.daa_score) {
                return Err(Error::StaleUtxoObservation);
            }
            after.check(tx.inputs.iter().map(|input| input.previous_outpoint))?;
            attempt.before_rpc(&rpc, &after).await?;
            current()?;
            let now = inputs()?;
            if !now.iter().zip(&entries).all(|(a, b)| Arc::ptr_eq(&a.utxo, &b.utxo)) {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        }
        .await;
        if let Err(error) = ready {
            attempt.unsent().await?;
            return Err(error);
        }
        let submitted = attempt.submitting()?;
        current()?;
        submitted.check_issuer()?;
        let reply = rpc.submit_transaction(RpcTransaction::from(&tx), false).await;
        current()?;
        let result = reply.and_then(|actual| payment_receipt(id, actual));
        let rejected = matches!(&result, Err(kaspa_rpc_core::RpcError::RejectedTransaction(actual, _)) if *actual == id);
        if result.is_ok() || rejected {
            // A later observation supersedes this callback. Preserve the
            // current journal and never report an obsolete RPC result.
            if let Err(error) = submitted.finish(rejected, &rpc, &current).await {
                workflow_log::log_warn!("Payment {id} requires receipt reconciliation: {error}");
                processor.payment_reservations_changed();
                return Err(Error::StaleUtxoObservation);
            }
        }
        processor.payment_reservations_changed();
        Ok(result?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        network::NetworkType,
        tx::{ScriptPublicKey, TransactionInput, TransactionOutpoint, TransactionOutput},
    };

    #[cfg(unix)]
    #[test]
    fn restored_signed_revision_never_presents_consumed_or_missing_dispatch_as_reviewable() -> Result<()> {
        let network = NetworkId::new(NetworkType::Mainnet);
        let h = TransactionId::from_u64_word;
        let input = TransactionInput::new(TransactionOutpoint::new(h(2), 0), vec![17], 0, 1);
        let output = TransactionOutput::new(55, ScriptPublicKey::new(0, Default::default()));
        let tx = Transaction::new(0, vec![input], vec![output], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let mut state = State::empty(network);
        state.add(tx, h(3))?;
        state.revision = 1;
        state.version = 3;
        state.rows[0].phase = Phase::SignedBound(h(4));
        let snapshot = store::encode(&state)?;
        let status = |hold| -> Result<serde_json::Value> {
            let restored = store::decode(&snapshot, network)?;
            restored.rows[0].status_with_delivery(&restored, None, hold, None)
        };
        assert_eq!(status(None)?["firstDispatchReviewable"], true);
        for reason in ["paymentDispatchConsumed", "paymentDispatchEvidenceMissing", "paymentDispatchEvidenceUnavailable"] {
            let report = status(Some(reason))?;
            assert_eq!(report["firstDispatchReviewable"], false);
            assert_eq!(report["dispatch"], "dispatchUnknown");
            assert_eq!(report["holdReason"], reason);
            assert_eq!(report["historyComplete"], true);
            assert_eq!(report["reservationVerified"], true);
            assert!(report["selectedBlock"].is_null());
        }
        Ok(())
    }

    #[test]
    fn signed_original_survives_restart_but_unknown_attempt_cannot_dispatch() -> Result<()> {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let mut state = State::empty(network);
        let input = TransactionInput::new(TransactionOutpoint::new(TransactionId::from_bytes([2; 64]), 0), vec![17], 0, 1);
        let output = TransactionOutput::new(55, ScriptPublicKey::new(0, Default::default()));
        let tx = Transaction::new(0, vec![input], vec![output], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let id = tx.id();
        state.add(tx.clone(), TransactionId::from_bytes([3; 64]))?;
        state.revision = 1;
        let digest = state.rows[0].digest()?;
        let mut loaded = store::decode(&store::encode(&state)?, network)?;
        assert_eq!(loaded.review(id, &digest)?.original, tx);
        assert_eq!(checked_fee(&tx, 70, 15)?, 15);
        assert!(checked_fee(&tx, 70, 14).is_err());
        assert!(checked_fee(&tx, 54, 0).is_err());
        let status = loaded.rows[0].status(&loaded, Some("selectedPageMissing"))?;
        let document: serde_json::Value = serde_json::from_str(&status).unwrap();
        assert_eq!(document["historyComplete"], false);
        assert_eq!(document["firstDispatchReviewable"], false);
        assert_eq!(document["inputsHeld"], true);
        assert!(document["selectedBlock"].is_null());
        assert!(document["observedSink"].is_null());
        assert!(loaded.claim(id, &"0".repeat(64)).is_err());
        loaded.claim(id, &digest)?;
        let mut crashed = store::decode(&store::encode(&loaded)?, network)?;
        assert!(crashed.claim(id, &digest).is_err());
        crashed.rows[0].phase = Phase::Recovered { fee: 15, genesis: None, sources: [1; 32], backup: [2; 32] };
        assert!(crashed.claim(id, &digest).is_err());
        crashed.rows[0].phase = Phase::RpcReceived;
        assert!(crashed.claim(id, &digest).is_err());
        crashed.rows[0].phase = Phase::Signed;
        crashed.rows[0].revoked = Some(TransactionId::from_bytes([4; 64]));
        assert!(crashed.claim(id, &digest).is_err());
        crashed.rows[0].revoked = None;
        crashed.rows[0].original.inputs[0].signature_script[0] ^= 1;
        assert!(crashed.claim(id, &digest).is_err());
        Ok(())
    }
}
