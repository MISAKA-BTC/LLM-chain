//! A callback can affect only the revision its own dispatch committed.
//! Never reconstruct this handle by looking up a transaction ID on restart.
use super::*;
use sha2::{Digest, Sha256};

pub(crate) struct Dispatch {
    network: NetworkId,
    id: TransactionId,
    publication: Publication,
    tip: TransactionId,
    revision: u64,
    fingerprint: [u8; 32],
    #[cfg(unix)]
    delivery: misaka_input_reservations::PaymentDelivery,
}

impl Dispatch {
    fn begin(state: &mut State, network: NetworkId, original: &Transaction, publication: &Publication) -> Result<Self> {
        let genesis = publication.genesis;
        let id = original.id();
        let tip = state.cursor.ok_or(Error::StaleUtxoObservation)?;
        if state.network != network.to_string() || state.version < 2 || state.revision == 0
            || genesis == TransactionId::default() || tip == TransactionId::default()
        {
            return Err(Error::StaleUtxoObservation);
        }
        state.check_genesis(genesis)?;
        // Derive the handle ONLY from the signed-to-dispatch transition.
        // A restored DispatchUnknown/Bound row never creates a new handle.
        state.dispatch_sealed(original)?;
        let row = state.rows.iter_mut().find(|p| p.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
        if row.phase == Phase::DispatchUnknown {
            row.phase = Phase::DispatchBound(genesis);
        }
        Ok(Self {
            network, id, publication: publication.clone(), tip,
            #[cfg(unix)]
            delivery: misaka_input_reservations::PaymentDelivery::new(genesis, id, original)?,
            revision: state.revision, fingerprint: Sha256::digest(borsh::to_vec(row)?).into(),
        })
    }

    pub(super) async fn commit(
        state: &mut State, network: NetworkId, original: &Transaction, publication: &Publication,
    ) -> Result<Self> {
        #[cfg(unix)]
        state.check_hold(network, publication.genesis, original.id())?;
        let mut attempt = Self::begin(state, network, original, publication)?;
        #[cfg(unix)]
        reservations::require_ready(&attempt.delivery)?;
        store::save(network, state).await?;
        attempt.revision = state.revision;
        Ok(attempt)
    }

    fn position(&self, state: &State) -> Result<usize> {
        if state.network != self.network.to_string() || state.cursor != Some(self.tip) || state.revision != self.revision {
            return Err(Error::StaleUtxoObservation);
        }
        let index = state.rows.iter().position(|p| p.original.id() == self.id).ok_or(Error::StaleUtxoObservation)?;
        let row = &state.rows[index];
        if row.phase != Phase::DispatchBound(self.publication.genesis) || row.selected.is_some() || row.revoked.is_some()
            || Sha256::digest(borsh::to_vec(row)?)[..] != self.fingerprint
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(index)
    }

    async fn current(&self) -> Result<(State, usize)> {
        let state = store::load(self.network).await?;
        let pos = self.position(&state)?;
        #[cfg(unix)]
        state.check_hold(self.network, self.publication.genesis, self.id)?;
        Ok((state, pos))
    }

    pub(crate) async fn before_rpc(&self, rpc: &DynRpcApi, sink: TransactionId) -> Result<()> {
        if sink != self.tip {
            return Err(Error::StaleUtxoObservation);
        }
        self.publication.recheck(rpc).await?;
        if rpc.get_sink().await?.sink != self.tip {
            return Err(Error::StaleUtxoObservation);
        }
        // A concurrent observer may have committed during either RPC.
        self.current().await?;
        Ok(())
    }

    /// Only the owner of this exact pre-RPC transition may undo it. A
    /// cancelled future or a changed journal retains the ambiguous state.
    pub(crate) async fn unsent(self) -> Result<()> {
        let (mut state, pos) = self.current().await?;
        #[cfg(unix)]
        reservations::require_ready(&self.delivery)?;
        let row = &mut state.rows[pos];
        row.phase = row.phase.after_dispatch(false)?;
        store::save(self.network, &mut state).await
    }

    /// Consume the rollback capability before entering the transport.
    pub(crate) fn submitting(self) -> Result<Submitted> {
        #[cfg(unix)]
        self.delivery.consume(&misaka_input_reservations::root()?)
            .map_err(|_| Error::PaymentHistoryUnavailable("paymentDispatchEvidenceUnavailable"))?;
        Ok(Submitted(self))
    }
}

/// After this transition only a checked reply may update the journal.
pub(crate) struct Submitted(Dispatch);

impl Submitted {
    pub(crate) async fn finish(
        self, release: bool, rpc: &DynRpcApi, still_current: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let attempt = self.0;
        if release {
            let info = rpc.get_server_info().await?;
            if !info.is_synced || info.network_id != attempt.network || rpc.get_sink().await?.sink != attempt.tip {
                return Err(Error::StaleUtxoObservation);
            }
        }
        let (mut state, pos) = attempt.current().await?;
        #[cfg(unix)]
        if reservations::evidence(&attempt.delivery)? != misaka_input_reservations::DeliveryEvidence::Consumed {
            return Err(Error::PaymentHistoryUnavailable("paymentDispatchEvidenceUnavailable"));
        }
        attempt.publication.recheck(rpc).await?;
        still_current()?;
        #[cfg(unix)]
        let rejected = release.then(|| state.rows[pos].hold(attempt.network, attempt.publication.genesis)).transpose()?;
        if release {
            state.rows.remove(pos);
            if state.rows.is_empty() {
                state.cursor = None;
            }
        } else {
            let row = &mut state.rows[pos];
            row.phase = row.phase.after_dispatch(true)?;
        }
        store::save(attempt.network, &mut state).await?;
        #[cfg(unix)]
        if let Some(hold) = rejected {
            hold.release_rejected(&misaka_input_reservations::root()?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{network::NetworkType, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput};

    #[test]
    fn dispatch_callback_cannot_undo_a_new_revision_or_same_id_different_original() -> Result<()> {
        let net = NetworkId::new(NetworkType::Mainnet);
        let h = TransactionId::from_u64_word;
        let mut state = State::empty(net);
        let input = TransactionInput::new(TransactionOutpoint::new(h(2), 3), vec![1], 0, 1);
        let original = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        state.add(original.clone(), h(1))?;
        state.rows[0].phase = Phase::SignedBound(h(4));
        state.revision = (1 << 53) + 1;
        let publication = Publication {
            genesis: h(4), params: kaspa_consensus_core::Hash::from(1u64),
            schedule: kaspa_consensus_core::Hash::from(2u64), epoch: 3, salt: String::new(),
        };
        let attempt = Dispatch::begin(&mut state, net, &original, &publication)?;
        let bytes = store::encode(&state)?;
        let reopen = || store::decode(&bytes, net);
        assert_eq!(attempt.position(&reopen()?)?, 0);
        assert!(Dispatch::begin(&mut reopen()?, net, &original, &publication).is_err());
        for phase in [Phase::DispatchUnknown, Phase::RpcReceived, Phase::Recovered {
            fee: 3, genesis: Some(h(4)), sources: [1; 32], backup: [2; 32],
        }] {
            let mut previous = reopen()?;
            previous.rows[0].phase = phase;
            assert!(Dispatch::begin(&mut previous, net, &original, &publication).is_err());
        }
        state.revision += 1;
        assert!(attempt.position(&state).is_err());
        state = reopen()?;
        state.cursor = Some(h(5));
        assert!(attempt.position(&state).is_err());
        state = reopen()?;
        state.rows[0].original.inputs[0].signature_script[0] = 2;
        assert_eq!(state.rows[0].original.id(), original.id());
        assert!(attempt.position(&state).is_err());
        state = reopen()?;
        state.rows[0].anchor = h(6);
        assert!(attempt.position(&state).is_err());
        for phase in [Phase::DispatchBound(h(7)), Phase::SignedBound(h(4)), Phase::RpcReceivedBound(h(4))] {
            state = reopen()?;
            state.rows[0].phase = phase;
            assert!(attempt.position(&state).is_err());
        }
        state = reopen()?;
        state.rows[0].selected = Some((h(8), 42));
        assert!(attempt.position(&state).is_err());
        state.rows[0].selected = None;
        state.rows[0].revoked = Some(h(8));
        assert!(attempt.position(&state).is_err());
        Ok(())
    }
}
