//! One online operation uses one account connection. Neither a stable tip nor
//! the same RPC object after a reconnect establishes a fresh reservation view.
use super::{GenerationNotifier, Generator, GeneratorSummary, PendingTransaction};
use crate::imports::*;
use crate::result::Result;

pub(super) struct PaymentSession {
    context: UtxoContext,
    generation: u64,
    pub(super) network: NetworkId,
    pub(super) rpc: Arc<DynRpcApi>,
}

impl PaymentSession {
    pub(super) fn new(context: &UtxoContext) -> Result<Self> {
        let processor = context.processor();
        let session = Self {
            context: context.clone(),
            generation: processor.utxo_observation_generation(),
            network: processor.network_id()?,
            rpc: processor.try_rpc_api().ok_or(Error::NotConnected)?,
        };
        session.ensure_current()?;
        Ok(session)
    }

    pub(super) fn ensure_current(&self) -> Result<()> {
        let processor = self.context.processor();
        if !self.context.network_matches_processor() || processor.network_id()? != self.network {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        if !processor.is_connected()
            || !processor.try_rpc_api().is_some_and(|rpc| Arc::ptr_eq(&rpc, &self.rpc))
            || processor.utxo_observation_generation() != self.generation
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    pub(super) async fn refresh(&self) -> Result<()> {
        self.ensure_current()?;
        self.context.processor().refresh_palw_locks().await?;
        self.ensure_current()
    }

    pub(super) async fn before_sign(&self, transaction: &PendingTransaction) -> Result<()> {
        self.ensure_current()?;
        if transaction.generator().network_id() != self.network {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        transaction.check_inputs_for_rpc(&self.rpc).await?;
        self.ensure_current()
    }

    pub(super) async fn submit(&self, transaction: &PendingTransaction) -> Result<TransactionId> {
        self.ensure_current()?;
        transaction.try_submit_guarded(&self.rpc, || self.ensure_current()).await
    }

    /// Recheck after each transaction is generated and again at dispatch.
    /// Earlier submissions remain tracked if a later one is withheld.
    pub(super) async fn send(
        &self,
        generator: Generator,
        notifier: Option<GenerationNotifier>,
    ) -> Result<(GeneratorSummary, Vec<TransactionId>)> {
        let mut stream = generator.stream();
        let mut ids = vec![];
        while let Some(transaction) = stream.try_next().await? {
            self.before_sign(&transaction).await?;
            transaction.try_sign()?;
            ids.push(self.submit(&transaction).await?);
            if let Some(notifier) = notifier.as_ref() {
                notifier(&transaction);
            }
            yield_executor().await;
        }
        Ok((generator.summary(), ids))
    }

    #[cfg(feature = "legacy-secp256k1")]
    pub(super) async fn check_inputs(
        &self,
        points: impl IntoIterator<Item = kaspa_consensus_core::tx::TransactionOutpoint>,
    ) -> Result<()> {
        self.refresh().await?;
        self.context.processor().check_palw_inputs(points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{tests::RpcCoreMock, utxo::UtxoContextBinding};
    use kaspa_consensus_core::tx::TransactionOutpoint;
    use kaspa_rpc_core::{GetPalwProducerFactsResponse, GetServerInfoResponse, GetSinkResponse};

    fn setup() -> (UtxoContext, Arc<RpcCoreMock>) {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let node = Arc::new(RpcCoreMock::new());
        let processor = UtxoProcessor::new(Some(Rpc::new(node.clone(), RpcCtl::new())), Some(network), None, None);
        processor.mock_set_connected(true);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        (context, node)
    }

    fn publish(node: &RpcCoreMock, points: &[TransactionOutpoint]) {
        let sink = TransactionId::from_u64_word(520);
        let info = GetServerInfoResponse {
            rpc_api_version: 1,
            rpc_api_revision: 1,
            server_version: "test".into(),
            network_id: NetworkId::with_suffix(NetworkType::Testnet, 12),
            has_utxo_index: false,
            is_synced: true,
            virtual_daa_score: 0,
        };
        let locks = points.iter().map(|p| format!("{}:{}", p.transaction_id, p.index)).collect::<Vec<_>>();
        let facts = GetPalwProducerFactsResponse {
            available: true,
            chain_point: sink.to_string(),
            daa_score: 0,
            locked_bond_outpoints: locks.clone(),
            exclusive_fee_outpoints: locks,
            ..Default::default()
        };
        node.set_palw_view(info, GetSinkResponse { sink }, facts);
    }

    #[tokio::test]
    async fn account_batch_rejects_same_rpc_rebound_at_identical_tip() -> Result<()> {
        let (context, node) = setup();
        publish(&node, &[]);
        let session = PaymentSession::new(&context)?;
        session.refresh().await?;
        context.processor().bind_rpc(Some(Rpc::new(node, RpcCtl::new()))).await?;
        context.processor().mock_set_connected(true);
        assert!(matches!(session.refresh().await, Err(Error::StaleUtxoObservation)));
        PaymentSession::new(&context)?.refresh().await?;
        Ok(())
    }

    #[tokio::test]
    async fn online_batch_refresh_observes_changes_without_a_notification() -> Result<()> {
        let (context, node) = setup();
        let session = PaymentSession::new(&context)?;
        let point = TransactionOutpoint::new(TransactionId::from_u64_word(521), 1);
        publish(&node, &[]);
        session.refresh().await?;
        context.processor().check_palw_inputs([point])?;
        publish(&node, &[point]);
        session.refresh().await?;
        assert!(context.processor().check_palw_inputs([point]).is_err());
        publish(&node, &[]);
        session.refresh().await?;
        context.processor().check_palw_inputs([point])?;
        Ok(())
    }

    #[cfg(feature = "legacy-secp256k1")]
    #[tokio::test]
    async fn pskb_preflight_and_final_check_cover_different_rows() -> Result<()> {
        use kaspa_wallet_pskt::prelude::{Bundle, Inner, Input};
        let (context, node) = setup();
        let session = PaymentSession::new(&context)?;
        let points = [0, 1].map(|i| TransactionOutpoint::new(TransactionId::from_u64_word(522), i));
        let mut bundle = Bundle::new();
        for previous_outpoint in points {
            let mut input = Input::default();
            input.previous_outpoint = previous_outpoint;
            bundle.add_inner(Inner { inputs: vec![input], ..Default::default() });
        }
        publish(&node, &[]);
        session.check_bundle(&bundle).await?;
        session.check_inputs([points[0]]).await?;
        publish(&node, &points[1..]);
        assert!(session.check_inputs([points[1]]).await.is_err());
        publish(&node, &points[..1]);
        session.check_inputs([points[1]]).await?;
        assert!(session.check_bundle(&bundle).await.is_err());
        Ok(())
    }
}
