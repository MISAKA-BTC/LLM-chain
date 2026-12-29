//! A callback can affect only the revision its own dispatch committed.
//! Never reconstruct this handle by looking up a transaction ID on restart.
use super::*;
use sha2::{Digest, Sha256};

// Borsh tag 10 in Phase. The attempt is durable before the wire handoff.
// It cannot say whether the wire call ran and cannot grant a second try.
#[derive(Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Flight {
    pub(super) genesis: TransactionId,
    parent: TransactionId,
    header_commitment: TransactionId,
    epoch: u64,
    daa: u64,
    sample: Option<(u64, u64)>,
    endpoint: Option<[u8; 32]>,
    packet: [u8; 32],
    attempt: u8,
    remaining: u8,
    pub(super) acknowledged: bool,
}

pub(super) fn endpoint(rpc: &Arc<DynRpcApi>) -> Result<Option<[u8; 32]>> {
    // Adapter URLs are not available through RpcApi. Keep this absence
    // explicit. The bound adapter and session still guard the active call.
    let Ok(client) = rpc.clone().downcast_arc::<KaspaRpcClient>() else { return Ok(None) };
    let url = client.url().filter(|s| !s.is_empty()).ok_or(Error::StaleUtxoObservation)?;
    Ok(Some(Sha256::new().chain_update(b"wallet/wrpc-url/v1\0").chain_update(url.as_bytes()).finalize().into()))
}

impl Flight {
    pub(super) fn new(view: &Live, header_commitment: TransactionId, endpoint: Option<[u8; 32]>, tx: &Transaction) -> Result<Self> {
        Ok(Self {
            genesis: view.genesis(), parent: view.tip, header_commitment, epoch: view.identity.epoch, daa: view.daa, sample: view.sample,
            endpoint, packet: Sha256::digest(borsh::to_vec(tx)?).into(), attempt: 1, remaining: 0, acknowledged: false,
        })
    }

    pub(super) fn verify(&self, tx: &Transaction) -> Result<()> {
        if self.parent == TransactionId::default() || self.genesis == TransactionId::default()
            || self.sample.is_some_and(|(selected, _)| selected > self.daa)
            || self.attempt != 1 || self.remaining != 0 || tx.inputs.iter().any(|i| i.signature_script.is_empty())
            || Sha256::digest(borsh::to_vec(tx)?)[..] != self.packet
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    pub(super) fn receipt(&self) -> serde_json::Value {
        serde_json::json!({
            "parent": self.parent, "headerCommitment": self.header_commitment, "importEpoch":self.epoch.to_string(), "virtualDaa":self.daa.to_string(),
            "selectedDaa":self.sample.map(|(daa,_)|daa.to_string()),
            "virtualGeneration":self.sample.map(|(_,generation)|generation.to_string()),
            "endpointSha256":self.endpoint.map(|hash| faster_hex::hex_string(&hash)),
            "packetSha256":faster_hex::hex_string(&self.packet),
            "attempt":self.attempt,"remaining":self.remaining,"rpcAcknowledged":self.acknowledged,
        })
    }

    pub(super) fn matches_endpoint(&self, rpc: &Arc<DynRpcApi>) -> Option<bool> {
        Some(self.endpoint? == endpoint(rpc).ok()??)
    }
}

pub(crate) struct Dispatch {
    network: NetworkId,
    id: TransactionId,
    publication: Live,
    tip: TransactionId,
    revision: u64,
    fingerprint: [u8; 32],
    packet: [u8; 32],
    endpoint: Option<[u8; 32]>,
    #[cfg(unix)]
    delivery: misaka_input_reservations::PaymentDelivery,
}

impl Dispatch {
    fn begin(state: &mut State, network: NetworkId, original: &Transaction, publication: &Live, header_commitment: TransactionId, endpoint: Option<[u8; 32]>) -> Result<Self> {
        let genesis = publication.genesis();
        let id = original.id();
        let tip = state.cursor.ok_or(Error::StaleUtxoObservation)?;
        if publication.network != network || publication.tip != tip
            || state.network != network.to_string() || state.version < 2 || state.revision == 0
            || genesis == TransactionId::default() || tip == TransactionId::default()
        {
            return Err(Error::StaleUtxoObservation);
        }
        state.check_genesis(genesis)?;
        // Derive the handle ONLY from the signed-to-dispatch transition.
        // A restored DispatchUnknown/Bound row never creates a new handle.
        state.dispatch_sealed(original)?;
        let row = state.rows.iter_mut().find(|p| p.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
        let flight = Flight::new(publication, header_commitment, endpoint, original)?;
        row.phase = Phase::Recorded(flight);
        Ok(Self {
            network, id, publication: publication.clone(), tip, endpoint, packet: flight.packet,
            #[cfg(unix)]
            delivery: misaka_input_reservations::PaymentDelivery::new(genesis, id, original)?,
            revision: state.revision, fingerprint: Sha256::digest(borsh::to_vec(row)?).into(),
        })
    }

    pub(super) async fn commit(
        state: &mut State, network: NetworkId, original: &Transaction, publication: &Live, rpc: &Arc<DynRpcApi>,
    ) -> Result<Self> {
        #[cfg(unix)]
        state.check_hold(network, publication.genesis(), original.id())?;
        let header = acceptance::check_anchor(rpc.as_ref(), publication.tip).await?;
        if header.daa_score > publication.daa || publication.sample.is_some_and(|(selected, _)| selected != header.daa_score) {
            return Err(Error::StaleUtxoObservation);
        }
        publication.with_issuer(|| Ok(()))?;
        let mut attempt = Self::begin(state, network, original, publication, header.palw_state_root, endpoint(rpc)?)?;
        #[cfg(unix)]
        reservations::require_ready(&attempt.delivery)?;
        store::save(network, state).await?;
        attempt.revision = state.revision;
        Ok(attempt)
    }

    fn same_original(&self, tx: &Transaction) -> Result<()> {
        if tx.id() != self.id || Sha256::digest(borsh::to_vec(tx)?)[..] != self.packet {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    fn position(&self, state: &State) -> Result<usize> {
        if state.network != self.network.to_string() || state.cursor != Some(self.tip) || state.revision != self.revision {
            return Err(Error::StaleUtxoObservation);
        }
        let index = state.rows.iter().position(|p| p.original.id() == self.id).ok_or(Error::StaleUtxoObservation)?;
        let row = &state.rows[index];
        if !matches!(row.phase, Phase::Recorded(record) if !record.acknowledged && record.genesis == self.publication.genesis()) || row.selected.is_some() || row.revoked.is_some()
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
        state.check_hold(self.network, self.publication.genesis(), self.id)?;
        Ok((state, pos))
    }

    pub(crate) async fn before_rpc(&self, rpc: &Arc<DynRpcApi>, locks: &kaspa_rpc_core::payment_locks::PaymentLocks) -> Result<()> {
        self.publication.check_locks(locks)?;
        self.publication.recheck(rpc.as_ref()).await?;
        if rpc.get_sink().await?.sink != self.tip || endpoint(rpc)? != self.endpoint {
            return Err(Error::StaleUtxoObservation);
        }
        // A concurrent observer may have committed during either RPC.
        self.current().await?;
        self.publication.with_issuer(|| Ok(()))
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
        self.publication.with_issuer(|| Ok(()))?;
        #[cfg(unix)]
        self.delivery.consume(&misaka_input_reservations::root()?)
            .map_err(|_| Error::PaymentHistoryUnavailable("paymentDispatchEvidenceUnavailable"))?;
        Ok(Submitted(self))
    }
}

/// After this transition only a checked reply may update the journal.
pub(crate) struct Submitted(Dispatch);

/// Hold the local, non-Send issuer only while entering the transport
/// and polling its future. A wakeup can follow a stop or reconnect.
/// Once polled, even cancellation before a reply is ambiguous. The
/// consumed attempt is never turned back into a first-dispatch grant.
async fn drive_once<F: std::future::Future, P>(
    start: impl FnOnce() -> F, permit: impl Fn() -> Result<P>,
) -> Result<F::Output> {
    use std::task::Poll;
    let mut start = Some(start);
    let mut request = None;
    std::future::poll_fn(move |cx| {
        let _guard = match permit() {
            Ok(guard) => guard,
            Err(e) if start.is_some() => return Poll::Ready(Err(e)),
            Err(_) => return Poll::Ready(Err(Error::PaymentHistoryUnavailable("paymentDispatchOutcomeUnknown"))),
        };
        if let Some(begin) = start.take() {
            request = Some(Box::pin(begin()));
        }
        request.as_mut().expect("one submission future").as_mut().poll(cx).map(Ok)
    }).await
}

impl Submitted {
    /// Consume the handle as well as the journal grant. A local failure
    /// after dispatch cannot be treated as an authenticated rejection.
    pub(crate) async fn send(
        self, rpc: &Arc<DynRpcApi>, tx: &Transaction,
    ) -> Result<(Reply, kaspa_rpc_core::RpcResult<TransactionId>)> {
        self.0.same_original(tx)?;
        let current = session_guard(rpc);
        let reply = drive_once(|| rpc.submit_transaction(kaspa_rpc_core::RpcTransaction::from(tx), false), || {
            current()?;
            if endpoint(rpc)? != self.0.endpoint {
                return Err(Error::StaleUtxoObservation);
            }
            self.0.publication.permit()
        }).await?;
        current().map_err(|_| Error::PaymentHistoryUnavailable("paymentDispatchOutcomeUnknown"))?;
        Ok((Reply(self.0), reply))
    }
}

/// A received result can update only the existing attempt, never dispatch.
pub(crate) struct Reply(Dispatch);

impl Reply {
    pub(crate) async fn finish(
        self, release: bool, rpc: &Arc<DynRpcApi>, still_current: impl Fn() -> Result<()>,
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
        // A rejection can release inputs and must still refer to the
        // exact live view. An ACK only records receipt of the sealed bytes.
        if release {
            attempt.publication.recheck(rpc.as_ref()).await?;
        } else {
            attempt.publication.identity.recheck(rpc.as_ref()).await?;
        }
        if endpoint(rpc)? != attempt.endpoint {
            return Err(Error::StaleUtxoObservation);
        }
        still_current()?;
        if release {
            attempt.publication.with_issuer(|| Ok(()))?;
        }
        #[cfg(unix)]
        let rejected = release.then(|| state.rows[pos].hold(attempt.network, attempt.publication.genesis())).transpose()?;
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
    fn online_and_restored_payments_recheck_the_non_send_lease_before_each_poll() {
        use std::{cell::Cell, future::{Future, poll_fn}, task::{Context, Poll, Waker}};
        let held = Cell::new(false);
        let calls = Cell::new(0);
        let lock = &std::sync::RwLock::new(());
        let permit = || {
            if held.get() { return Err(Error::PaymentHistoryUnavailable("paymentIssuerHeld")); }
            Ok(lock.try_read().unwrap())
        };
        let start = || {
            calls.set(calls.get() + 1);
            assert!(lock.try_write().is_err());
            poll_fn(move |_| {
                assert!(lock.try_write().is_err());
                Poll::<()>::Pending
            })
        };
        let mut cx = Context::from_waker(Waker::noop());
        let mut delayed = Box::pin(drive_once(start, permit));
        held.set(true);
        assert!(matches!(delayed.as_mut().poll(&mut cx),
            Poll::Ready(Err(Error::PaymentHistoryUnavailable("paymentIssuerHeld")))));
        assert_eq!(calls.get(), 0);
        held.set(false);
        let mut pending = Box::pin(drive_once(start, permit));
        assert!(pending.as_mut().poll(&mut cx).is_pending());
        assert!(lock.try_write().is_ok());
        held.set(true);
        assert!(matches!(pending.as_mut().poll(&mut cx),
            Poll::Ready(Err(Error::PaymentHistoryUnavailable("paymentDispatchOutcomeUnknown")))));
        assert_eq!(calls.get(), 1);
        held.set(false);
        let mut cancelled = Box::pin(drive_once(start, permit));
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
        drop(cancelled);
        assert_eq!(calls.get(), 2);
        assert!(lock.try_write().is_ok());
        let mut legacy = Box::pin(drive_once(|| std::future::ready(5), || Ok(None::<()>)));
        assert!(matches!(legacy.as_mut().poll(&mut cx), Poll::Ready(Ok(5))));
    }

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
        let identity = Publication {
            genesis: h(4), params: kaspa_consensus_core::Hash::from(1u64),
            schedule: kaspa_consensus_core::Hash::from(2u64), epoch: 3, salt: String::new(),
        };
        let publication = Live { identity, network: net, tip: h(1), daa: 5, sample: Some((4, 6)), protection: None };
        let wrong = Live { tip: h(2), ..publication.clone() };
        assert!(Dispatch::begin(&mut state, net, &original, &wrong, h(12), None).is_err());
        assert!(state.rows[0].phase == Phase::SignedBound(h(4)));
        let attempt = Dispatch::begin(&mut state, net, &original, &publication, h(12), Some([7; 32]))?;
        attempt.same_original(&original)?;
        let mut changed = original.clone();
        changed.inputs[0].signature_script.push(2);
        assert_eq!(changed.id(), original.id());
        assert!(attempt.same_original(&changed).is_err());
        let bytes = store::encode(&state)?;
        let reopen = || store::decode(&bytes, net);
        assert_eq!(attempt.position(&reopen()?)?, 0);
        let restored = reopen()?;
        let row = &restored.rows[0];
        let Phase::Recorded(record) = row.phase else { panic!("missing durable transport record") };
        let report: serde_json::Value = serde_json::from_str(&row.status(&restored, None)?).unwrap();
        assert_eq!(report["dispatch"], "dispatchUnknown");
        assert_eq!(report["transportAttempt"]["packetSha256"], report["signedBorshSha256"]);
        assert_eq!(report["transportAttempt"]["endpointSha256"], "07".repeat(32));
        assert_eq!(report["transportAttempt"]["virtualGeneration"], "6");
        assert_eq!(report["transportAttempt"]["headerCommitment"], serde_json::json!(h(12)));
        assert_eq!(report["transportAttempt"]["remaining"], 0);
        assert_eq!(report["firstDispatchReviewable"], false);
        let acknowledged = row.phase.after_dispatch(true)?;
        let Phase::Recorded(receipt) = acknowledged else { panic!("lost receipt parent") };
        assert!(receipt.acknowledged && receipt.parent == record.parent && receipt.packet == record.packet);
        assert!(acknowledged.after_dispatch(false).is_err());
        assert!(row.phase.after_dispatch(false)? == Phase::SignedBound(h(4)));
        for bad in [
            Flight { parent: h(0), ..record }, Flight { remaining: 1, ..record },
            Flight { sample: Some((6, 1)), ..record }, Flight { packet: [0; 32], ..record },
        ] {
            let mut stale = reopen()?;
            stale.rows[0].phase = Phase::Recorded(bad);
            assert!(stale.validate().is_err());
        }
        assert!(Dispatch::begin(&mut reopen()?, net, &original, &publication, h(12), Some([7; 32])).is_err());
        for phase in [Phase::DispatchUnknown, Phase::RpcReceived, Phase::Recovered {
            fee: 3, genesis: Some(h(4)), sources: [1; 32], backup: [2; 32],
        }] {
            let mut previous = reopen()?;
            previous.rows[0].phase = phase;
            assert!(Dispatch::begin(&mut previous, net, &original, &publication, h(12), Some([7; 32])).is_err());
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
