use crate::{
    BlockHash, BlueWorkType,
    coinbase::MinerData,
    evm::EvmExecutionPayload,
    header::Header,
    tx::{Transaction, TransactionId, TransactionOutpoint},
};
// PR-9.5e: all block-hash surfaces here (`Block::hash`, selected
// parent, sink, precomputed-hash test ctor) use `BlockHash` (= `Hash64`).
use kaspa_utils::mem_size::MemSizeEstimator;
use std::sync::Arc;
mod rpc_projection;
mod template_projection_v1;
mod transactions_v3;
pub use rpc_projection::{RetainedTransactionIdsV1, RpcBlockProjectionV1};
pub use template_projection_v1::{PalwTemplateProjectionBudgetV1, PalwTemplateProjectionResultV1};
pub use transactions_v3::BlockTransactionsV3;

/// A mutable block structure where header and transactions within can still be mutated.
#[derive(Debug, Clone)]
pub struct MutableBlock {
    pub header: Header,
    pub transactions: Vec<Transaction>,
    /// kaspa-pq Selected-Parent EVM Lane (ADR-0020): EVM execution payload.
    /// Empty/default for pre-EVM (v0/v1) templates.
    pub evm_payload: EvmExecutionPayload,
}

impl MutableBlock {
    pub fn new(header: Header, txs: Vec<Transaction>) -> Self {
        Self { header, transactions: txs, evm_payload: EvmExecutionPayload::default() }
    }

    pub fn from_header(header: Header) -> Self {
        Self::new(header, vec![])
    }

    pub fn to_immutable(self) -> Block {
        Block::new(self.header, self.transactions).with_evm_payload(Arc::new(self.evm_payload))
    }
}

/// A block structure where the inner header and transactions are wrapped by Arcs for
/// cheap cloning and for cross-thread safety and immutability. Note: no need to wrap
/// this struct with an additional Arc.
#[derive(Debug, Clone)]
pub struct Block {
    pub header: Arc<Header>,
    pub transactions: BlockTransactionsV3,
    /// kaspa-pq Selected-Parent EVM Lane (ADR-0020): EVM execution payload,
    /// carried separately from the UTXO `transactions` because EVM txs become
    /// canonical only when their block enters the selected-parent chain. Empty
    /// (`EvmExecutionPayload::default()`) for pre-EVM (v0/v1) blocks; required
    /// non-trivial only past activation. Committed via the header's `evm_*_root`
    /// fields, NOT via `hash_merkle_root` (which covers `transactions` only).
    pub evm_payload: Arc<EvmExecutionPayload>,
}

impl Block {
    pub fn new(header: Header, txs: Vec<Transaction>) -> Self {
        Self { header: Arc::new(header), transactions: txs.into(), evm_payload: Arc::new(EvmExecutionPayload::default()) }
    }

    pub fn from_arcs(header: Arc<Header>, transactions: impl Into<BlockTransactionsV3>) -> Self {
        Self { header, transactions: transactions.into(), evm_payload: Arc::new(EvmExecutionPayload::default()) }
    }

    pub fn from_header_arc(header: Arc<Header>) -> Self {
        Self { header, transactions: Vec::new().into(), evm_payload: Arc::new(EvmExecutionPayload::default()) }
    }

    pub fn from_header(header: Header) -> Self {
        Self { header: Arc::new(header), transactions: Vec::new().into(), evm_payload: Arc::new(EvmExecutionPayload::default()) }
    }

    /// kaspa-pq ADR-0020: attach an EVM execution payload (consuming builder).
    /// Used by the block-decode paths (P2P / RPC) and the EVM mining template so
    /// a non-empty payload round-trips; all base constructors default to empty.
    pub fn with_evm_payload(mut self, evm_payload: Arc<EvmExecutionPayload>) -> Self {
        self.evm_payload = evm_payload;
        self
    }

    pub fn is_header_only(&self) -> bool {
        self.transactions.is_empty()
    }

    pub fn hash(&self) -> BlockHash {
        self.header.hash
    }

    /// The block with every transaction's cached id re-derived from its bytes, and how many were
    /// stale. The block's hash does not move — `hash_merkle_root` hashes the bytes, never the
    /// cached id — so this is the same block every peer received, now holding the ids every peer
    /// computed for it.
    ///
    /// **For an in-process block at the point it enters consensus** (the 2026-09-26 testnet-12
    /// split at DAA 198). Consensus keys outpoints, acceptance data and the UTXO commitment by
    /// `Transaction::id()`, which is a cache; a block decoded from P2P or RPC always carries current
    /// ids, but one built in this process carries whatever its builder left there, and a stale one
    /// makes this node alone compute a different `utxo_commitment` for the first chain block that
    /// merges it. Costs one id hash per transaction and allocates only when something was stale.
    pub fn with_current_tx_ids(self) -> Result<(Self, usize), crate::palw_native_resource_v1::NativeCoverageV1> {
        let stale = self.transactions.iter().filter(|tx| !tx.id_is_current()).count();
        if stale == 0 {
            return Ok((self, 0));
        }
        let allocation = BlockTransactionsV3::prepare_allocation_v3(self.transactions.reserve_coinbase_copy_v3()?)?;
        let transactions = self
            .transactions
            .iter()
            .map(|tx| {
                let mut tx = tx.clone();
                tx.finalize();
                tx
            })
            .collect();
        Ok((
            Self {
                header: self.header,
                transactions: BlockTransactionsV3::from_prepared_v3(transactions, allocation),
                evm_payload: self.evm_payload,
            },
            stale,
        ))
    }

    /// WARNING: To be used for test purposes only
    pub fn from_precomputed_hash(hash: BlockHash, parents: Vec<BlockHash>) -> Block {
        Block::from_header(Header::from_precomputed_hash(hash, parents))
    }

    /// Check if the block in-memory size is too large to be cached as a pending-validation orphan block.
    /// Returns None if the block is too large
    pub fn asses_for_cache(&self) -> Option<()> {
        (self.estimate_mem_bytes() < 1_000_000).then_some(())
    }
}

impl MemSizeEstimator for Block {
    fn estimate_mem_bytes(&self) -> usize {
        // Calculates mem bytes of the block (for cache tracking purposes)
        size_of::<Self>()
            + self.header.estimate_mem_bytes()
            + size_of::<Vec<Transaction>>()
            + self.transactions.iter().map(Transaction::estimate_mem_bytes).sum::<usize>()
            // ADR-0020: account for the EVM payload (empty for pre-activation blocks).
            + self.evm_payload.estimate_mem_bytes()
    }
}

/// An abstraction for a recallable transaction selector with persistent state
pub trait TemplateTransactionSelector {
    /// Expected to return a batch of transactions which were not previously selected.
    /// The batch will typically contain sufficient transactions to fill the block
    /// mass (along with the previously unrejected txs), or will drain the selector    
    fn select_transactions(&mut self) -> Vec<Transaction>;

    /// Should be used to report invalid transactions obtained from the *most recent*
    /// `select_transactions` call. Implementors should use this call to internally
    /// track the selection state and discard the rejected tx from internal occupation calculations
    fn reject_selection(&mut self, tx_id: TransactionId);

    /// kaspa-pq audit v26 (H-3): report a tx dropped by a *classifier/policy* (not by
    /// transaction validation) during the template refill loop. The tx must still be
    /// discarded from the selector's occupation accounting so its mass/slot frees up for
    /// the refill — exactly like [`Self::reject_selection`] — but it must NOT count as a
    /// validation rejection that can flip [`Self::is_successful`] to `false` (a
    /// dropped-but-valid shard is a refill, not a template failure). The default body
    /// delegates to `reject_selection`, so existing implementors keep their behavior;
    /// implementors that track a "rejection" success heuristic should override this to
    /// free the mass WITHOUT incrementing their rejection count.
    fn reject_selection_for_refill(&mut self, tx_id: TransactionId) {
        self.reject_selection(tx_id);
    }

    /// Determine whether this was an overall successful selection episode
    fn is_successful(&self) -> bool;
}

/// Builds a transaction selector from the exact consensus snapshot used by a block-template build:
/// the template's latest ready attestation epoch, fixed by consensus under the same read lock.
pub trait TemplateTransactionSelectorFactory {
    /// Local selection only. A scheduled transaction producer can request
    /// book orders even without a realtime deadline. This is never a permit.
    fn is_exec_tx_template(&self) -> bool {
        false
    }

    /// Producer hint only. EXEC_TX adaptation emits an empty EVM payload.
    /// Ordinary templates, including custom factories, retain automatic
    /// selection of indexed bridge claims.
    fn realtime_exec_deadline(&self) -> Option<std::time::Instant> {
        None
    }

    /// Local EXEC producer policy for one already selected batch. This hint
    /// only releases occupation for refill. It cannot reject a transaction,
    /// change a received block, or delete anything from the pool.
    fn deferred_exec_limits(
        &self,
        _selected_parent: BlockHash,
        _batch: &[Transaction],
    ) -> std::collections::BTreeSet<TransactionId> {
        std::collections::BTreeSet::new()
    }

    /// A valid transaction was actually held, not just matched by the
    /// local hint. Invalid or otherwise ineligible rows do not count.
    fn note_exec_limit_deferred(&self) {}

    /// Observe actual holds and kept refill rows within this build only.
    /// Existing factories may ignore dependency tracking.
    fn note_exec_held_order(&self, _tx: &Transaction) {
        self.note_exec_limit_deferred();
    }
    fn note_exec_refill_kept(&self, _tx: &Transaction) {}

    fn build_selector(&self, latest_ready_epoch: Option<u64>) -> Box<dyn TemplateTransactionSelector>;

    /// Native carriers use the very same selected-parent snapshot as this
    /// template. Existing/custom selectors retain their original behavior.
    fn build_selector_with_native_carriage(
        &self,
        latest_ready_epoch: Option<u64>,
        _native: Option<crate::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
    ) -> Box<dyn TemplateTransactionSelector> {
        self.build_selector(latest_ready_epoch)
    }

    /// Timed producers may fail while waiting for the pool snapshot.
    /// A missed slot must not be reported as an empty transaction batch.
    /// Keep the plain and native dispatch distinct for custom factories.
    fn try_build_selector(
        &self, latest_ready_epoch: Option<u64>,
    ) -> Result<Box<dyn TemplateTransactionSelector>, crate::errors::block::RuleError> {
        Ok(self.build_selector(latest_ready_epoch))
    }

    fn try_build_selector_with_native_carriage(
        &self,
        latest_ready_epoch: Option<u64>,
        native: Option<crate::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
    ) -> Result<Box<dyn TemplateTransactionSelector>, crate::errors::block::RuleError> {
        Ok(self.build_selector_with_native_carriage(latest_ready_epoch, native))
    }

    /// Untrusted ready hints, at most two per selected seat. The producer
    /// checks selection, signature, history, collateral and payment itself.
    fn elected_key_candidates(&self, _assignment: crate::Hash64, _seat: u8) -> Vec<Arc<Transaction>> {
        Vec::new()
    }

    /// Prefer exactly this authenticated payment, subject to existing service
    /// priority, pool readiness and block mass. Custom selectors may decline.
    fn build_selector_with_elected_key(
        &self,
        _latest_ready_epoch: Option<u64>,
        _native: Option<&crate::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
        _key: &Transaction,
    ) -> Option<Box<dyn TemplateTransactionSelector>> {
        None
    }

    /// A bounded snapshot of ready pool rows for normal funded Original templates.
    /// The template authenticates the packet against its own view.
    fn funded_original_candidates(&self) -> Vec<Arc<Transaction>> {
        Vec::new()
    }

    /// Reopen the pool and prioritize the exact authenticated group, or defer
    /// if membership, readiness, or available mass has changed.
    fn build_selector_with_funded_original(
        &self,
        _latest_ready_epoch: Option<u64>,
        _native: Option<&crate::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
        _packet: &crate::palw_tb1::qf1_original_carrier::template_packet::FundedOriginalTemplatePacket,
    ) -> Option<Box<dyn TemplateTransactionSelector>> {
        None
    }

    /// Ready ordinary pool rows for a complete paid common EXEC. The producer
    /// authenticates all roles at the pinned selected-parent view.
    fn paid_exec_candidates(&self) -> Vec<Arc<Transaction>> {
        Vec::new()
    }

    fn build_selector_with_paid_exec(
        &self,
        _latest_ready_epoch: Option<u64>,
        _native: Option<&crate::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
        _packet: &crate::palw_tb1::exec_close_carrier::template_packet::PaidExecTemplatePacket,
    ) -> Option<Box<dyn TemplateTransactionSelector>> {
        None
    }
}

/// Block template build mode
#[derive(Clone, Copy, Debug)]
pub enum TemplateBuildMode {
    /// Block template build can possibly fail if `TemplateTransactionSelector::is_successful` deems the operation unsuccessful.
    ///
    /// In such a case, the build fails with `BlockRuleError::InvalidTransactionsInNewBlock`.
    Standard,

    /// Block template build always succeeds. The built block contains only the validated transactions.
    Infallible,
}

/// kaspa-pq EVM Lane (§9.2): why the template path could not include a queued
/// deposit claim when it re-validated the claim against the live selected-parent
/// claim view. Drives the mining manager's claim-queue reconciliation so that a
/// merely-not-yet-visible lock is retried instead of being evicted on sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvmClaimStaleKind {
    /// The lock outpoint is PRESENT in the live view but the claim can never
    /// execute against it (the refund window has opened, or a lock field no
    /// longer matches the claim). Terminal — the queue entry is evicted at once.
    Invalid,
    /// The lock outpoint is ABSENT from the live view. Usually transient: the
    /// deposit-lock's block is not yet on this node's selected chain (a lagging
    /// miner or a forky DAG), or the lock was just consumed by an accepted block.
    /// The queue entry is RETAINED and retried, and evicted only after it stays
    /// absent for many consecutive templates (so a consumed / never-confirmed
    /// lock is still reaped, but a transient lag resolves long before).
    Absent,
}

/// kaspa-pq DNS-finality (audit v24 H-5): why the template path dropped a selected
/// `StakeAttestationShard` tx, and whether the mining manager should evict it from the
/// mempool immediately (terminal) or merely quarantine it briefly (transient, reorg-tolerant).
///
/// The CONSENSUS validity rule still maps every one of these conditions to the single
/// `IneligibleAttestationInBlock` error — this kind exists ONLY to drive mempool hygiene on
/// the mining side so a dropped shard is not re-selected forever (the live-testnet stall).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttestationTemplateDropKind {
    /// The shard can never become eligible as-is: a malformed payload, a self-declared
    /// `validator_id` that does not match the bond, or a signature that does not verify.
    /// Evict from the mempool at once — re-selecting it only wastes future templates.
    Terminal,
    /// The shard is structurally fine but not eligible *against this template's selected-parent
    /// bond view* (e.g. the bond is not Active at the target yet, or the view is non-canonical
    /// for this shard). A reorg or a few more blocks could make it eligible, so DO NOT hard-evict;
    /// quarantine briefly / let the TTL govern it instead.
    Quarantine,
}

/// kaspa-pq DNS-finality (audit v24 H-5): one shard the template classifier dropped, returned
/// to the mining manager so it can reconcile the mempool (evict terminal drops, quarantine the rest).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttestationTemplateDrop {
    pub tx_id: TransactionId,
    pub kind: AttestationTemplateDropKind,
}

/// A block template for miners.
#[derive(Debug)]
pub struct BlockTemplate {
    pub block: MutableBlock,
    pub miner_data: MinerData,
    pub coinbase_has_red_reward: bool,
    /// Coinbase outputs whose scripts are bound to `miner_data.script_public_key`.
    pub coinbase_miner_script_output_indices: Vec<usize>,
    pub selected_parent_timestamp: u64,
    pub selected_parent_daa_score: u64,
    pub selected_parent_hash: BlockHash,
    /// Expected length is one less than txs length due to lack of coinbase transaction
    pub calculated_fees: Vec<u64>,
    /// kaspa-pq EVM Lane (§9.2): deposit claims the template path could not
    /// include when re-validated against the live claim view, each tagged with
    /// [`EvmClaimStaleKind`] so the mining manager reconciles its claim queue
    /// correctly — `Invalid` claims are evicted at once, while `Absent` (lock not
    /// yet on this node's selected chain) ones are retained and retried.
    pub stale_evm_claims: Vec<(TransactionOutpoint, EvmClaimStaleKind)>,
    /// kaspa-pq DNS-finality (audit v24 H-5): `StakeAttestationShard` txs the template
    /// classifier dropped (ineligible against this template's selected-parent bond view),
    /// each tagged with an [`AttestationTemplateDropKind`] so the mining manager can evict
    /// terminal drops from the mempool and quarantine transient ones — otherwise a dropped
    /// shard stays in the mempool and is re-selected into every subsequent template forever.
    /// Empty on non-overlay nets / below the activation gate.
    pub dropped_attestation_shards: Vec<AttestationTemplateDrop>,
    coinbase_allocation_v2: crate::coinbase::CoinbaseAllocationV2,
}

impl BlockTemplate {
    pub fn new(
        block: MutableBlock,
        miner_data: MinerData,
        coinbase_has_red_reward: bool,
        coinbase_miner_script_output_indices: Vec<usize>,
        selected_parent_timestamp: u64,
        selected_parent_daa_score: u64,
        selected_parent_hash: BlockHash,
        calculated_fees: Vec<u64>,
        stale_evm_claims: Vec<(TransactionOutpoint, EvmClaimStaleKind)>,
        dropped_attestation_shards: Vec<AttestationTemplateDrop>,
    ) -> Self {
        Self {
            block,
            miner_data,
            coinbase_has_red_reward,
            coinbase_miner_script_output_indices,
            selected_parent_timestamp,
            selected_parent_daa_score,
            selected_parent_hash,
            calculated_fees,
            stale_evm_claims,
            dropped_attestation_shards,
            coinbase_allocation_v2: Default::default(),
        }
    }

    pub fn with_coinbase_allocation_v2(mut self, allocation: crate::coinbase::CoinbaseAllocationV2) -> Self {
        self.coinbase_allocation_v2 = allocation;
        self
    }

    /// Transfer the replacement render's admitted allocation without copying
    /// the other transactions merely to change the owner.
    pub fn set_coinbase_allocation_v2(&mut self, allocation: crate::coinbase::CoinbaseAllocationV2) {
        self.coinbase_allocation_v2 = allocation;
    }

    /// Admit the coinbase and miner-data copy before cloning a cached template.
    /// Other block transactions, header and EVM data are outside this ticket.
    pub fn try_clone_v2(&self) -> Result<Self, crate::palw_native_resource_v1::NativeCoverageV1> {
        use crate::palw_native_resource_v1::NativeCoverageV1;
        let mut allocation = crate::coinbase::CoinbaseAllocationV2::default();
        let tx = self
            .block
            .transactions
            .first()
            .ok_or_else(|| NativeCoverageV1::unsupported::<Self>("coinbase template copy", "missing coinbase"))?;
        if !tx.inputs.is_empty() {
            return Err(NativeCoverageV1::unsupported::<Self>("coinbase template copy", "coinbase has inputs"));
        }
        let mut bytes = std::mem::size_of::<Self>() as u64;
        let mut add = |n: usize| -> Result<(), NativeCoverageV1> {
            bytes = bytes.checked_add(n as u64).ok_or_else(|| NativeCoverageV1::overflow::<Self>("coinbase template copy"))?;
            Ok(())
        };
        add(tx.payload.len())?;
        for output in &tx.outputs {
            add(std::mem::size_of::<crate::tx::TransactionOutput>())?;
            add(output.script_public_key.script().len())?;
        }
        for _ in &self.coinbase_miner_script_output_indices {
            add(std::mem::size_of::<usize>())?;
        }
        add(self.miner_data.script_public_key.script().len())?;
        add(self.miner_data.extra_data.len())?;
        allocation.grow_v2(bytes)?;
        Ok(Self {
            block: self.block.clone(),
            miner_data: self.miner_data.clone(),
            coinbase_has_red_reward: self.coinbase_has_red_reward,
            coinbase_miner_script_output_indices: self.coinbase_miner_script_output_indices.clone(),
            selected_parent_timestamp: self.selected_parent_timestamp,
            selected_parent_daa_score: self.selected_parent_daa_score,
            selected_parent_hash: self.selected_parent_hash,
            calculated_fees: self.calculated_fees.clone(),
            stale_evm_claims: self.stale_evm_claims.clone(),
            dropped_attestation_shards: self.dropped_attestation_shards.clone(),
            coinbase_allocation_v2: allocation,
        })
    }

    /// Move the admitted render into its immutable payload owner. Cheap block and
    /// body-cache clones retain the same ticket until the last payload is dropped.
    pub fn into_immutable_v3(mut self) -> Result<Block, crate::palw_native_resource_v1::NativeCoverageV1> {
        let allocation = self.take_coinbase_allocation_v2();
        let block = self.block;
        Ok(Block {
            header: Arc::new(block.header),
            transactions: BlockTransactionsV3::retained_v3(block.transactions, allocation)?,
            evm_payload: Arc::new(block.evm_payload),
        })
    }

    pub fn take_coinbase_allocation_v2(&mut self) -> crate::coinbase::CoinbaseAllocationV2 {
        std::mem::take(&mut self.coinbase_allocation_v2)
    }

    /// Reserve simultaneous old/new payloads and replacement miner scripts.
    pub fn reserve_coinbase_change_v2(&mut self, miner: &MinerData) -> Result<(), crate::palw_native_resource_v1::NativeCoverageV1> {
        let requests = self.coinbase_change_requests_v2(miner)?;
        self.coinbase_allocation_v2.grow_v2(requests)
    }

    pub fn reserve_current_coinbase_change_v2(&mut self) -> Result<(), crate::palw_native_resource_v1::NativeCoverageV1> {
        let requests = self.coinbase_change_requests_v2(&self.miner_data)?;
        self.coinbase_allocation_v2.grow_v2(requests)
    }

    fn coinbase_change_requests_v2(&self, miner: &MinerData) -> Result<u64, crate::palw_native_resource_v1::NativeCoverageV1> {
        use crate::palw_native_resource_v1::NativeCoverageV1;
        let tx = self
            .block
            .transactions
            .first()
            .ok_or_else(|| NativeCoverageV1::unsupported::<Self>("coinbase miner change", "missing coinbase"))?;
        // The payload format's u8 script length also covers a round's new payee.
        let script = miner.script_public_key.script().len().max(u8::MAX as usize);
        let requests = self
            .coinbase_miner_script_output_indices
            .len()
            .checked_add(3)
            .and_then(|n| script.checked_mul(n))
            .and_then(|n| n.checked_add(miner.extra_data.len().checked_mul(2)?))
            .and_then(|n| n.checked_add(tx.payload.len().checked_mul(3)?))
            .and_then(|n| n.checked_add(2 * (19 + crate::palw_exec_v2_anchor::PALW_EXEC_V2_ANCHOR_MAX_TRAILER_BYTES)))
            .ok_or_else(|| NativeCoverageV1::overflow::<Self>("coinbase miner change"))?;
        Ok(requests as u64)
    }

    pub fn to_virtual_state_approx_id(&self) -> VirtualStateApproxId {
        VirtualStateApproxId::new(self.block.header.daa_score, self.block.header.blue_work, self.selected_parent_hash)
    }
}

/// An opaque data structure representing a unique approximate identifier for virtual state. Note that it is
/// approximate in the sense that in rare cases a slightly different virtual state might produce the same identifier,
/// hence it should be used for cache-like heuristics only
#[derive(PartialEq)]
pub struct VirtualStateApproxId {
    daa_score: u64,
    blue_work: BlueWorkType,
    sink: BlockHash,
}

impl VirtualStateApproxId {
    pub fn new(daa_score: u64, blue_work: BlueWorkType, sink: BlockHash) -> Self {
        Self { daa_score, blue_work, sink }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kaspa-pq audit v26 (H-3): the default `reject_selection_for_refill` delegates to
    /// `reject_selection`, so an implementor that does NOT override it keeps existing behavior
    /// (both calls land on the same internal rejection accounting). Implementors that track a
    /// success heuristic override it to avoid counting a classifier drop as a failure.
    #[test]
    fn reject_selection_for_refill_default_delegates() {
        struct CountingSelector {
            rejects: usize,
        }
        impl TemplateTransactionSelector for CountingSelector {
            fn select_transactions(&mut self) -> Vec<Transaction> {
                Vec::new()
            }
            fn reject_selection(&mut self, _tx_id: TransactionId) {
                self.rejects += 1;
            }
            fn is_successful(&self) -> bool {
                true
            }
        }

        let mut sel = CountingSelector { rejects: 0 };
        sel.reject_selection(TransactionId::default());
        sel.reject_selection_for_refill(TransactionId::default()); // default body -> reject_selection
        assert_eq!(sel.rejects, 2, "the default reject_selection_for_refill must delegate to reject_selection");
    }
}
