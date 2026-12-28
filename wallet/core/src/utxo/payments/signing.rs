//! The writer which persisted the intent may sign once. A restarted writer
//! can inspect the intent but cannot reconstruct that right from the journal.
use super::{DynRpcApi, Error, NetworkId, Phase, Result, State, Transaction, TransactionId, read_payment_locks, session_guard, store};
use std::sync::Arc;
use kaspa_consensus_core::tx::SignableTransaction;

impl State {
    fn reserve_signing(&mut self, tx: Transaction, anchor: TransactionId, fee: u64) -> Result<()> {
        if tx.inputs.iter().any(|input| !input.signature_script.is_empty()) {
            return Err(Error::custom("online full signing requires a fresh unsigned transaction"));
        }
        self.add(tx, anchor)?;
        self.rows.last_mut().ok_or(Error::StaleUtxoObservation)?.phase = Phase::Signing { fee };
        Ok(())
    }

    fn seal(&mut self, unsigned: &Transaction, signed: Transaction, fee: u64) -> Result<()> {
        self.install_original(unsigned, signed, fee, Phase::Signed)
    }

    pub(super) fn install_original(&mut self, unsigned: &Transaction, signed: Transaction, fee: u64, phase: Phase) -> Result<()> {
        let row = self.rows.iter_mut().find(|r| r.original.id() == unsigned.id()).ok_or(Error::StaleUtxoObservation)?;
        let mut stripped = signed.clone();
        for input in &mut stripped.inputs {
            if input.signature_script.is_empty() {
                return Err(Error::custom("incomplete payment signature set"));
            }
            input.signature_script.clear();
        }
        if row.phase.signing_fee() != Some(fee) || row.selected.is_some() || row.revoked.is_some()
            || row.original != *unsigned || stripped != *unsigned || !signed.id_is_current()
        {
            return Err(Error::custom("signed payment differs from its signing intent"));
        }
        row.original = signed;
        row.phase = match (row.phase, phase) {
            (Phase::SigningBound { genesis, .. } | Phase::LegacySigningBound { genesis, .. }, Phase::Signed) => Phase::SignedBound(genesis),
            _ => phase,
        };
        Ok(())
    }

    fn dispatch_sealed(&mut self, tx: &Transaction) -> Result<()> {
        let row = self.rows.iter_mut().find(|r| r.original.id() == tx.id()).ok_or(Error::StaleUtxoObservation)?;
        if !row.phase.is_signed() || row.selected.is_some() || row.revoked.is_some() || row.original != *tx {
            return Err(Error::custom("signed payment already exposed or changed"));
        }
        row.phase = row.phase.claim_dispatch()?;
        Ok(())
    }
}

/// The initial sender retains the exact RPC session; after reconnect only
/// explicit original review and recovery may dispatch an unsent payment.
pub(crate) struct SigningIntent {
    unsigned: Transaction,
    network: NetworkId,
    fee: u64,
    rpc: Arc<DynRpcApi>,
    publication: super::Publication,
    current: Box<dyn Fn() -> Result<()> + Send + Sync>,
}

impl SigningIntent {
    pub(crate) async fn reserve(network: NetworkId, original: &SignableTransaction, fee: u64, rpc: &Arc<DynRpcApi>) -> Result<Self> {
        let unsigned = original.tx.clone();
        let sources = super::recovery::source_digest(original)?;
        let current = Box::new(session_guard(rpc));
        let mut state = store::load(network).await?;
        let publication = super::Publication::read(rpc.as_ref()).await?;
        let view = read_payment_locks(rpc.as_ref()).await?;
        publication.recheck(rpc.as_ref()).await?;
        current()?;
        if view.network_id != network {
            return Err(Error::StaleUtxoObservation);
        }
        view.check(unsigned.inputs.iter().map(|i| i.previous_outpoint))?;
        state.check_genesis(publication.genesis)?;
        #[cfg(unix)]
        state.verify_reservations(network, publication.genesis)?;
        state.reserve_signing(unsigned.clone(), view.sink, fee)?;
        state.rows.last_mut().ok_or(Error::StaleUtxoObservation)?.phase =
            Phase::SigningBound { fee, genesis: publication.genesis, sources };
        #[cfg(unix)]
        {
            let hold = state.reserve_last(network, publication.genesis)?;
            store::save_reserved(network, &mut state, hold).await?;
        }
        #[cfg(not(unix))]
        store::save(network, &mut state).await?;
        Ok(Self { unsigned, network, fee, rpc: rpc.clone(), publication, current })
    }

    pub(crate) async fn check_publication(&self) -> Result<()> {
        self.publication.recheck(self.rpc.as_ref()).await
    }

    pub(crate) fn check(&self, rpc: &Arc<DynRpcApi>) -> Result<()> {
        if !Arc::ptr_eq(rpc, &self.rpc) {
            return Err(Error::StaleUtxoObservation);
        }
        (self.current)()
    }

    pub(crate) async fn seal(&self, signed: Transaction) -> Result<()> {
        // Even a lost connection after signing must not discard the original.
        let mut state = store::load(self.network).await?;
        state.seal(&self.unsigned, signed, self.fee)?;
        store::save(self.network, &mut state).await
    }

    pub(crate) async fn claim(&self, signed: &Transaction, rpc: &Arc<DynRpcApi>) -> Result<()> {
        self.check(rpc)?;
        let mut state = store::load(self.network).await?;
        #[cfg(unix)]
        state.check_hold(self.network, self.publication.genesis, signed.id())?;
        state.dispatch_sealed(signed)?;
        self.check(rpc)?;
        store::save(self.network, &mut state).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{network::NetworkType, subnets::SUBNETWORK_ID_NATIVE, tx::{TransactionInput, TransactionOutpoint}};

    #[test]
    fn signing_intent_survives_restart_and_only_exact_original_dispatches_once() -> Result<()> {
        let network = NetworkId::new(NetworkType::Mainnet);
        let anchor = TransactionId::from_bytes([7; 64]);
        let point = TransactionOutpoint::new(anchor, 2);
        let tx = Transaction::new(0, vec![TransactionInput::new(point, vec![], 0, 1)], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let mut state = State::empty(network);
        state.reserve_signing(tx.clone(), anchor, 12)?;
        state.revision = 1;
        let bytes = store::encode(&state)?;
        let mut restart = store::decode(&bytes, network)?;
        assert_eq!(restart.points().collect::<Vec<_>>(), [point]);
        let status: serde_json::Value = serde_json::from_str(&restart.rows[0].status(&restart, None)?).unwrap();
        assert_eq!(status["dispatch"], "signingStateUncertain");
        assert!(status["signedBorshSha256"].is_null());
        assert_eq!(status["firstDispatchReviewable"], false);
        assert!(restart.dispatch_sealed(&tx).is_err());
        let mut competing = tx.clone();
        competing.lock_time = 1;
        competing.finalize();
        assert!(restart.reserve_signing(competing, anchor, 12).is_err());
        let mut signed = tx.clone();
        signed.inputs[0].signature_script = vec![1];
        assert!(state.seal(&tx, tx.clone(), 12).is_err());
        assert!(state.seal(&tx, signed.clone(), 13).is_err());
        let changed = signed.clone();
        changed.set_mass(42);
        assert!(state.seal(&tx, changed, 12).is_err());
        // Bound and legacy intents use the same seal path. Check the
        // persisted genesis at each transition, including a pre-RPC abort.
        let mut bound = store::decode(&bytes, network)?;
        bound.rows[0].phase = Phase::SigningBound { fee: 12, genesis: anchor, sources: [3; 32] };
        bound.seal(&tx, signed.clone(), 12)?;
        assert!(bound.rows[0].phase == Phase::SignedBound(anchor));
        bound.dispatch_sealed(&signed)?;
        let sent = bound.rows[0].phase;
        assert!(sent == Phase::DispatchBound(anchor));
        for phase in [sent, sent.after_dispatch(false)?, sent.after_dispatch(true)?] {
            bound.rows[0].phase = phase;
            let reopened = store::decode(&store::encode(&bound)?, network)?;
            reopened.check_genesis(anchor)?;
            assert!(reopened.check_genesis(TransactionId::from_bytes([8; 64])).is_err());
            assert!(reopened.rows[0].phase == phase);
        }
        state.seal(&tx, signed.clone(), 12)?;
        assert!(state.seal(&tx, signed.clone(), 12).is_err());
        let mut loaded = store::decode(&store::encode(&state)?, network)?;
        let mut changed = signed.clone();
        changed.inputs[0].signature_script[0] = 2;
        assert!(loaded.dispatch_sealed(&changed).is_err());
        loaded.dispatch_sealed(&signed)?;
        let mut lost_reply = store::decode(&store::encode(&loaded)?, network)?;
        assert!(lost_reply.dispatch_sealed(&signed).is_err());
        lost_reply.rows[0].phase = Phase::Recovered { fee: 12, genesis: None, sources: [1; 32], backup: [2; 32] };
        assert!(lost_reply.dispatch_sealed(&signed).is_err());
        assert!(lost_reply.rows[0].phase.after_dispatch(false).is_err());
        assert!(lost_reply.rows[0].phase.after_dispatch(true).is_err());
        assert!(lost_reply.seal(&tx, signed, 12).is_err());
        assert_eq!(lost_reply.points().count(), 1);
        Ok(())
    }
}
