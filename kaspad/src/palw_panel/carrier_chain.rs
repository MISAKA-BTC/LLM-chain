//! Node-local carrier funding and unconfirmed-count ownership. The existing
//! chain/mempool reads choose recovery, back-pressure and replacement policy.
//! A submitted transaction or its change is never acceptance of a PALW object.
use kaspa_consensus_core::tx::{TransactionId, TransactionOutpoint, TransactionOutput, UtxoEntry};

pub(super) type CarrierFundingV1 = Option<(TransactionOutpoint, UtxoEntry)>;

#[derive(Default)]
pub(super) struct CarrierChainV1 {
    funding: CarrierFundingV1,
    inflight: usize,
}
impl CarrierChainV1 {
    pub(super) fn funding(&self) -> &CarrierFundingV1 {
        &self.funding
    }
    pub(super) fn set_funding(&mut self, funding: CarrierFundingV1) {
        self.funding = funding;
    }
    pub(super) fn inflight(&self) -> usize {
        self.inflight
    }
    pub(super) fn set_inflight(&mut self, inflight: usize) {
        self.inflight = inflight;
    }
    pub(super) fn book(&mut self) -> CarrierBookMutV1<'_> {
        CarrierBookMutV1::new(&mut self.funding, &mut self.inflight)
    }
    /// A held tick has no spendable funding; its persistent tip still exists.
    /// Borrow the chosen tick funding and the same persistent counter without
    /// implicitly writing that funding back or changing recovery policy.
    pub(super) fn book_with_funding<'a>(&'a mut self, funding: &'a mut CarrierFundingV1) -> CarrierBookMutV1<'a> {
        CarrierBookMutV1::new(funding, &mut self.inflight)
    }
}

/// A single mutable capability for a send site, including a lane's existing state
/// or a tick's spendable funding. Neither field is independently exposed to senders.
pub(super) struct CarrierBookMutV1<'a> {
    funding: &'a mut CarrierFundingV1,
    inflight: &'a mut usize,
}

#[derive(Clone, Copy)]
pub(super) enum CarrierInFlightUpdateV1 {
    Increment,
    SaturatingIncrement,
    /// Existing replacement sites set their old in-flight count explicitly.
    Set(usize),
}
impl<'a> CarrierBookMutV1<'a> {
    pub(super) fn new(funding: &'a mut CarrierFundingV1, inflight: &'a mut usize) -> Self {
        Self { funding, inflight }
    }
    pub(super) fn funding(&self) -> &CarrierFundingV1 {
        self.funding
    }
    pub(super) fn set_funding(&mut self, funding: CarrierFundingV1) {
        *self.funding = funding;
    }
    pub(super) fn inflight(&self) -> usize {
        *self.inflight
    }
    /// Apply the already chosen submission's change at the caller's old success
    /// bookkeeping point. Keep persist -> funding -> count, including the old
    /// warn-and-continue persistence callback and ordinary checked increment.
    fn record_change(
        &mut self,
        txid: TransactionId,
        change_index: u32,
        change: TransactionOutput,
        submitted_daa: u64,
        count: CarrierInFlightUpdateV1,
        persist: impl FnOnce(TransactionOutpoint),
    ) -> TransactionOutpoint {
        let next = TransactionOutpoint::new(txid, change_index);
        persist(next);
        *self.funding = Some((
            next,
            UtxoEntry {
                amount: change.value,
                script_public_key: change.script_public_key,
                block_daa_score: submitted_daa,
                is_coinbase: false,
            },
        ));
        match count {
            CarrierInFlightUpdateV1::Increment => *self.inflight += 1,
            CarrierInFlightUpdateV1::SaturatingIncrement => *self.inflight = self.inflight.saturating_add(1),
            CarrierInFlightUpdateV1::Set(inflight) => *self.inflight = inflight,
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::ScriptPublicKey;

    fn change() -> TransactionOutput {
        TransactionOutput::new(100, ScriptPublicKey::from_vec(0, vec![0x51]))
    }
    fn initial() -> CarrierFundingV1 {
        Some((
            TransactionOutpoint::new(TransactionId::from_u64_word(1), 0),
            UtxoEntry { amount: 200, script_public_key: change().script_public_key, block_daa_score: 7, is_coinbase: false },
        ))
    }

    #[test]
    fn leased_carrier_requires_the_same_network_and_exactly_the_selected_input() {
        use kaspa_consensus_core::tx::TransactionInput;

        let genesis = TransactionId::from_u64_word(730141);
        let point = initial().unwrap().0;
        let lease = PanelFundingV1 {
            point,
            genesis,
            _claim: crate::palw_tb1_holder::hold_panel_inputs(genesis, [point]).unwrap(),
        };
        let input = TransactionInput::new(point, vec![], 1, 0);
        let other = TransactionInput::new(TransactionOutpoint::new(point.transaction_id, point.index + 1), vec![], 1, 0);
        assert!(lease.check(genesis, std::slice::from_ref(&input)).is_ok());
        assert!(lease.check(TransactionId::from_u64_word(730142), std::slice::from_ref(&input)).is_err());
        assert!(lease.check(genesis, &[]).is_err());
        assert!(lease.check(genesis, std::slice::from_ref(&other)).is_err());
        assert!(lease.check(genesis, &[input.clone(), input.clone()]).is_err());
        assert!(lease.check(genesis, &[input, other]).is_err());
    }

    #[test]
    fn held_tick_and_refused_spend_do_not_erase_the_persistent_tip_or_free_its_slot() {
        let mut chain = CarrierChainV1::default();
        chain.set_funding(initial());
        chain.set_inflight(1);
        let mut tick_funding = None;
        {
            let mut tick = chain.book_with_funding(&mut tick_funding);
            assert!(tick.funding().is_none());
            tick.set_funding(None);
            assert_eq!(tick.inflight(), 1, "a refusal does not infer confirmation or free the slot");
        }
        assert_eq!(chain.funding(), &initial(), "a held tick has not committed its spendable funding");
        // At the existing replacement success point, only the tick's funding is advanced.
        let txid = TransactionId::from_u64_word(2);
        let mut persisted = Vec::new();
        chain
            .book_with_funding(&mut tick_funding)
            .record_change(txid, 0, change(), 8, CarrierInFlightUpdateV1::Set(1), |next| persisted.push(next));
        assert_eq!(persisted, vec![TransactionOutpoint::new(txid, 0)]);
        assert_eq!(chain.funding(), &initial());
        assert_eq!(chain.inflight(), 1);
        chain.set_funding(tick_funding); // The old `!held` write-back point, explicitly chosen by the caller.
        assert_eq!(chain.funding().as_ref().unwrap().0, persisted[0]);
        assert_eq!(chain.funding().as_ref().unwrap().1.block_daa_score, 8);
    }

    #[test]
    fn a_persistence_callback_panic_precedes_memory_updates() {
        let mut chain = CarrierChainV1::default();
        chain.set_funding(initial());
        chain.set_inflight(1);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            chain.book().record_change(TransactionId::from_u64_word(2), 1, change(), 8, CarrierInFlightUpdateV1::Increment, |_| {
                panic!("injected persistence callback panic")
            });
        }));
        assert!(result.is_err());
        assert_eq!(chain.funding(), &initial());
        assert_eq!(chain.inflight(), 1);
        // The real callback warns and returns on an I/O error: returning still advances exactly as before.
        chain.book().record_change(TransactionId::from_u64_word(2), 1, change(), 8, CarrierInFlightUpdateV1::Increment, |_| {});
        assert_eq!(chain.funding().as_ref().unwrap().0.index, 1);
        assert_eq!(chain.inflight(), 2);
    }
}

/// A live ordinary claim prevents a new ROLE key contract from taking this
/// input between selection, signing and asynchronous mempool admission.
/// This claim never grants spending rights or replaces a native lock check.
pub(super) struct PanelFundingV1 {
    point: TransactionOutpoint,
    genesis: kaspa_consensus_core::Hash64,
    _claim: crate::palw_tb1_holder::PanelInputLease,
}

impl PanelFundingV1 {
    pub(super) fn check(&self, genesis: kaspa_consensus_core::Hash64, inputs: &[kaspa_consensus_core::tx::TransactionInput]) -> Result<(), String> {
        if self.genesis != genesis
            || !matches!(inputs, [input] if input.previous_outpoint == self.point)
            || crate::palw_tb1_holder::dedicated_role_key_input(genesis, self.point)
        {
            return Err("panel carrier no longer matches its live funding input".into());
        }
        Ok(())
    }
}

/// Built transaction plus the exact change snapshot the old caller held across submission.
/// Its existence says nothing about submission or native acceptance.
pub(super) struct PreparedCarrierV1 {
    lease: PanelFundingV1,
    tx: kaspa_consensus_core::tx::Transaction,
    change: CarrierChangeV1,
}
struct CarrierChangeV1 {
    previous: Option<TransactionOutpoint>,
    txid: TransactionId,
    index: u32,
    output: TransactionOutput,
    daa: u64,
}
impl PreparedCarrierV1 {
    pub(super) fn new(tx: kaspa_consensus_core::tx::Transaction, index: u32, daa: u64, lease: PanelFundingV1) -> Self {
        let txid = tx.id();
        let output = tx.outputs[index as usize].clone();
        // The book may already have advanced by the time submission returns.
        // Bind the rolling reservation to the actual input, never a remembered tip.
        let previous = match tx.inputs.as_slice() {
            [input] => Some(input.previous_outpoint),
            _ => None,
        };
        Self { lease, tx, change: CarrierChangeV1 { previous, txid, index, output, daa } }
    }
    pub(super) fn id(&self) -> TransactionId {
        self.change.txid
    }
}
/// Only the submission methods below construct this token. It means the existing
/// node submission door returned success, never that the chain accepted a PALW object.
pub(super) struct SubmittedCarrierV1 {
    change: CarrierChangeV1,
}
impl SubmittedCarrierV1 {
    pub(super) fn record_change(
        self,
        book: &mut CarrierBookMutV1<'_>,
        count: CarrierInFlightUpdateV1,
        persist: impl FnOnce(TransactionOutpoint),
    ) -> TransactionOutpoint {
        let CarrierChangeV1 { txid, index, output, daa, .. } = self.change;
        book.record_change(txid, index, output, daa, count, persist)
    }
}
impl super::PalwPanelService {
    pub(super) fn key_input_reserved(&self, point: TransactionOutpoint) -> bool {
        crate::palw_tb1_holder::dedicated_role_key_input(self.consensus_config.params.genesis.hash, point)
    }

    pub(super) fn hold_panel_funding(&self, point: TransactionOutpoint) -> Result<PanelFundingV1, String> {
        let genesis = self.consensus_config.params.genesis.hash;
        let claim = crate::palw_tb1_holder::hold_panel_inputs(genesis, [point]).map_err(|error| {
            crate::palw_backends::note_throttled_v1("panel-funding-conflict", || {
                format!("panel funding waits for the selected input: {error}")
            });
            error.to_string()
        })?;
        Ok(PanelFundingV1 { point, genesis, _claim: claim })
    }

    /// A mempool submission only supplies the link. The RPC must independently
    /// observe a live descendant before omitting a spent ancestor from its reply.
    fn record_submitted_fee_link(&self, change: CarrierChangeV1) -> SubmittedCarrierV1 {
        if let Some(previous) = change.previous {
            self.flow_context.palw_reserve_successor(previous, TransactionOutpoint::new(change.txid, change.index));
        }
        SubmittedCarrierV1 { change }
    }

    /// Existing lifecycle builder and its resource/error contract, unchanged.
    pub(super) fn prepare_lifecycle_carrier_v1(
        &self,
        object: &kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2,
        outpoint: TransactionOutpoint,
        entry: &UtxoEntry,
        daa: u64,
    ) -> Result<PreparedCarrierV1, String> {
        let lease = self.hold_panel_funding(outpoint)?;
        self.build_lifecycle_tx(object, outpoint, entry).map(|tx| PreparedCarrierV1::new(tx, 0, daa, lease))
    }

    pub(super) fn prepare_native_payload_carrier_v1(
        &self,
        payload: &[u8],
        outpoint: TransactionOutpoint,
        entry: &UtxoEntry,
    ) -> Result<PreparedCarrierV1, String> {
        let kp = self.keypair.as_ref().ok_or("no signing key")?;
        let daa = self.consensus_manager.consensus().unguarded_session().get_virtual_daa_score();
        if self.strict_carrier.is_some() { return Err("native payload lane is outside strict lifecycle authority".into()); }
        let lease = self.hold_panel_funding(outpoint)?;
        super::palw_carrier_fees::build_native_payload_carrier_v1(&self.consensus_config, kp, payload.to_vec(), outpoint, entry, None)
            .map(|tx| PreparedCarrierV1::new(tx, 0, daa, lease))
    }
    /// Retain the existing drill filter and stuck-tip replacement door.
    pub(super) async fn submit_prepared_carrier_v1(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        prepared: PreparedCarrierV1,
    ) -> Result<SubmittedCarrierV1, String> {
        self.submit_prepared_carrier_with_guard_v1(session, prepared, None).await
    }

    pub(super) async fn submit_prepared_carrier_with_guard_v1(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        prepared: PreparedCarrierV1,
        guard: Option<kaspa_mining::manager::LocalTransactionSubmissionGuard>,
    ) -> Result<SubmittedCarrierV1, String> {
        let PreparedCarrierV1 { tx, change, lease } = prepared;
        lease.check(self.consensus_config.params.genesis.hash, &tx.inputs)?;
        self.submit_carrier_v1(session, tx, guard).await?;
        Ok(self.record_submitted_fee_link(change))
    }
    /// Canonical/bootstrap/evaluation callers keep their original direct RPC door
    /// and exact ProtocolError; they do not acquire the overlay drill/RBF policy.
    pub(super) async fn submit_prepared_direct_v1(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        prepared: PreparedCarrierV1,
    ) -> Result<SubmittedCarrierV1, kaspa_p2p_lib::common::ProtocolError> {
        let PreparedCarrierV1 { tx, change, lease } = prepared;
        lease.check(self.consensus_config.params.genesis.hash, &tx.inputs)
            .map_err(kaspa_p2p_lib::common::ProtocolError::OtherOwned)?;
        self.flow_context.submit_rpc_transaction(session, tx, kaspa_mining::mempool::tx::Orphan::Forbidden).await?;
        Ok(self.record_submitted_fee_link(change))
    }
    /// Mandatory RBF keeps its original error and removed-transaction value.
    pub(super) async fn submit_prepared_replacement_v1(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        prepared: PreparedCarrierV1,
    ) -> Result<(SubmittedCarrierV1, std::sync::Arc<kaspa_consensus_core::tx::Transaction>), kaspa_p2p_lib::common::ProtocolError>
    {
        let PreparedCarrierV1 { tx, change, lease } = prepared;
        lease.check(self.consensus_config.params.genesis.hash, &tx.inputs)
            .map_err(kaspa_p2p_lib::common::ProtocolError::OtherOwned)?;
        let replaced = self.flow_context.submit_rpc_transaction_replacement(session, tx).await?;
        Ok((self.record_submitted_fee_link(change), replaced))
    }
}
