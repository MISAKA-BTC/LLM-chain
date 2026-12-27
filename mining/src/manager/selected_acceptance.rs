//! In the GC2 EXEC annex, an attachment's own fold is check-only. An
//! announcement, including our own, is just a wake-up. The accepting
//! SecurityParent chain determines which inputs the pool can release.
use super::*;
use kaspa_consensus_core::{
    BlockHash,
    palw_gc2::{header::PinnedGc2Header, profile::Gc2Profile},
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
};
use kaspa_utils::mem_size::MemSizeEstimator;
use std::{
    collections::VecDeque,
    io::{self, ErrorKind},
};

type Publication = (u64, BlockHash);
#[derive(Clone)]
struct Order {
    tx: Arc<Transaction>,
    priority: Priority,
    uncertain: bool,
    // A conflicting spend also removed this row's in-pool ancestor.
    // Its original inputs may not have returned to the pool yet.
    descendant: bool,
}

/// Only retain orders already admitted by this node. Never synthesize a
/// submission from an arbitrary block payload or persist a signature anew.
pub(super) struct Edge {
    block: BlockHash,
    parent: BlockHash,
    ids: Vec<TransactionId>,
    _ids_lease: Option<NativeDemandLeaseV1>,
    orders: Vec<Order>,
    bytes: usize,
}

impl Edge {
    pub(super) fn remember(&mut self, tx: &Arc<Transaction>, priority: Priority, descendant: bool) {
        self.bytes = self.bytes.saturating_add(order_size(tx));
        self.orders.push(Order { tx: tx.clone(), priority, uncertain: false, descendant });
    }

    fn attach_retries(&mut self, cursor: &mut Cursor, transactions: &[Transaction]) {
        if cursor.retry.is_empty() || transactions.is_empty() {
            return;
        }
        // Admission may have succeeded just before the publication changed,
        // leaving the same witness both in the FIFO and in the pool. Index
        // actual removals, including descendants of a conflicting spend.
        // The txid alone does not identify the signature scripts.
        let removed: HashMap<_, _> = self.orders.iter().enumerate().map(|(i, row)| (row.tx.id(), i)).collect();
        let spent: std::collections::HashSet<_> =
            transactions.iter().flat_map(|tx| tx.inputs.iter().map(|input| input.previous_outpoint)).collect();
        let mut moved = 0usize;
        cursor.retry.retain(|order| {
            let tx = &order.tx;
            if let Some(&i) = removed.get(&tx.id())
                && self.orders[i].tx == *tx
            {
                let row = &mut self.orders[i];
                row.descendant |= order.descendant;
                row.uncertain |= order.uncertain;
                if order.priority == Priority::High {
                    row.priority = Priority::High;
                }
            } else if self.ids.binary_search(&tx.id()).is_ok() || tx.inputs.iter().any(|i| spent.contains(&i.previous_outpoint)) {
                // Preserve the original gap check even if a later receipt
                // spends the same funds, then is itself detached.
                self.bytes = self.bytes.saturating_add(order_size(tx));
                self.orders.push(order.clone());
            } else {
                return true;
            }
            moved = moved.saturating_add(order_size(tx));
            false
        });
        cursor.bytes = cursor.bytes.saturating_sub(moved);
    }
}

fn order_size(tx: &Transaction) -> usize {
    tx.estimate_mem_bytes().saturating_add(2 * size_of::<Order>())
}

#[derive(Default)]
pub(super) struct Cursor {
    chain: VecDeque<Edge>,
    retry: VecDeque<Order>,
    bytes: usize,
    // If the byte budget retires even the last undo row, keep the
    // application point. An empty journal is not a reason to replay it.
    retired: Option<BlockHash>,
    gap: Option<(BlockHash, BlockHash)>,
    active_or_unknown: bool,
}

impl Cursor {
    fn pop(&mut self, pool: &mut Mempool, detach: bool) {
        let edge = if detach { self.chain.pop_back() } else { self.chain.pop_front() }.unwrap();
        self.bytes = self.bytes.saturating_sub(edge.bytes);
        // This cache is an anti-rebroadcast hint only. Retire its keys
        // together with the undo information, never leave a detached tombstone.
        pool.retract_accepted_ids(&edge.ids);
        if !detach {
            self.retired = Some(edge.block);
        } else {
            for order in edge.orders.into_iter().rev() {
                self.bytes = self.bytes.saturating_add(order_size(&order.tx));
                self.retry.push_front(order);
            }
        }
    }

    fn suspend(&mut self, pool: &mut Mempool) {
        // Preserve signed orders through a rollback across the activation
        // edge, but never relay them under the older rules.
        while !self.chain.is_empty() {
            self.pop(pool, true);
        }
        self.retired = None;
    }

    fn tip(&self) -> Option<BlockHash> {
        self.chain.back().map(|e| e.block).or(self.retired)
    }

    fn trim(&mut self, pool: &mut Mempool, limit: usize, max_bytes: usize) {
        while !self.chain.is_empty() && (self.chain.len() > limit || self.bytes > max_bytes) {
            if self.bytes > max_bytes && self.chain.len() == 1 {
                warn!("GC2 mempool undo storage exhausted at {:?}; keeping the application point only", self.tip());
            }
            self.pop(pool, false);
        }
    }

    /// Resolve the common ancestor by identity, never by equal DAA.
    /// A cold pool has no receipts to undo, so seed from the current tip.
    fn plan(&self, mut tip: BlockHash, limit: usize, mut read: impl FnMut(BlockHash) -> io::Result<Option<Link>>) -> io::Result<Plan> {
        let mut path = Vec::new();
        let previous = self.tip();
        if previous == Some(tip) {
            return Ok(Plan { keep: self.chain.len(), path, gap: None });
        }
        let observed = tip;
        let mut seen = std::collections::HashSet::new();
        let mut keep = 0;
        let mut gap = None;
        loop {
            if let Some(i) = self.chain.iter().rposition(|edge| edge.block == tip) {
                keep = i + 1;
                break;
            }
            if self.retired == Some(tip) || self.chain.front().is_some_and(|edge| edge.parent == tip) {
                break;
            }
            if path.len() == limit {
                // The missing interval is not evidence that any one order
                // was accepted, detached or expired. Rebase on a checked
                // receipt at the head; a pruned oldest source must not
                // permanently prevent processing of later selected receipts.
                gap = previous.map(|old| (old, observed));
                path.truncate(1);
                break;
            }
            if !seen.insert(tip) {
                return Err(ErrorKind::InvalidData.into());
            }
            let Some(link) = read(tip)? else { break };
            if link.block != tip || link.parent == tip || seen.contains(&link.parent) {
                return Err(ErrorKind::InvalidData.into());
            }
            tip = link.parent;
            path.push(link);
            if previous.is_none() {
                break;
            }
        }
        path.reverse();
        Ok(Plan { keep, path, gap })
    }
}

struct Plan {
    keep: usize,
    path: Vec<Link>,
    gap: Option<(BlockHash, BlockHash)>,
}

struct Link {
    block: BlockHash,
    parent: BlockHash,
    daa: u64,
}

/// Stage a single bounded acceptance record before touching any pool state.
/// The consensus callback can still fail after visiting the first row.
#[derive(Default)]
struct Receipt {
    transactions: Vec<Transaction>,
    leases: Vec<Option<NativeDemandLeaseV1>>,
    bytes: usize,
}

impl Receipt {
    fn capture(&mut self, tx: &Transaction, max_bytes: usize) -> io::Result<()> {
        if tx.is_coinbase() || !tx.id_is_current() {
            return Err(ErrorKind::InvalidData.into());
        }
        // Account for actual backing-vector growth, including the first
        // allocation. Nested payloads and scripts are owned by each clone.
        let grow = self.transactions.len() == self.transactions.capacity();
        let extra = if grow { self.transactions.len().max(1) } else { 0 };
        let cost = tx
            .estimate_mem_bytes()
            .checked_sub(size_of::<Transaction>())
            .ok_or(ErrorKind::InvalidData)?
            .checked_add(
                extra
                    .checked_mul(size_of::<Transaction>() + size_of::<Option<NativeDemandLeaseV1>>())
                    .ok_or(ErrorKind::OutOfMemory)?,
            )
            .ok_or(ErrorKind::OutOfMemory)?;
        self.bytes = self.bytes.checked_add(cost).filter(|n| *n <= max_bytes).ok_or(ErrorKind::OutOfMemory)?;
        let lease = reserve_native_pending_requests_v1(cost as u64).map_err(|_| ErrorKind::WouldBlock)?;
        self.transactions.try_reserve_exact(extra).map_err(|_| ErrorKind::OutOfMemory)?;
        self.leases.try_reserve_exact(extra).map_err(|_| ErrorKind::OutOfMemory)?;
        self.transactions.push(tx.clone());
        if let Some(ticket) = &lease {
            ticket.materialized_v1();
        }
        self.leases.push(lease);
        Ok(())
    }
}

impl MiningManager {
    fn reconcile_selected(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        observed: Publication,
        limit: usize,
        read: impl FnMut(BlockHash) -> io::Result<Option<Link>>,
    ) -> io::Result<Vec<Arc<Transaction>>> {
        if limit == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        let Plan { keep, path, gap } = cursor.plan(observed.1, limit, read)?;
        let unchanged = || -> io::Result<()> {
            if consensus.palw_exec_mempool_tip_v1()? != observed {
                return Err(ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        let mut relay = Vec::new();
        let detach = |cursor: &mut Cursor| {
            if cursor.chain.len() > keep {
                let mut pool = self.mempool.write();
                while cursor.chain.len() > keep {
                    cursor.pop(&mut pool, true);
                }
            }
        };
        if path.is_empty() && keep < cursor.chain.len() {
            unchanged()?;
            detach(cursor);
            self.publish_template_change();
        }
        for (index, link) in path.into_iter().enumerate() {
            let mut receipt = Receipt::default();
            consensus.palw_exec_mempool_transactions_v1(link.block, &mut |tx| receipt.capture(tx, self.config.mempool_size_limit))?;
            let id_bytes = receipt.transactions.len().checked_mul(size_of::<TransactionId>()).ok_or(ErrorKind::OutOfMemory)?;
            let ids_lease = reserve_native_pending_requests_v1(id_bytes as u64).map_err(|_| ErrorKind::WouldBlock)?;
            let mut ids = Vec::new();
            ids.try_reserve_exact(receipt.transactions.len()).map_err(|_| ErrorKind::OutOfMemory)?;
            ids.extend(receipt.transactions.iter().map(Transaction::id));
            if let Some(ticket) = &ids_lease {
                ticket.materialized_v1();
            }
            ids.sort_unstable();
            if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(ErrorKind::InvalidData.into());
            }
            unchanged()?;
            if index == 0 {
                if let Some((old, tip)) = gap {
                    warn!(
                        "GC2 mempool history incomplete between {old} and {tip}: no common point in {limit} parent reads; resuming at verified head only"
                    );
                    cursor.gap = gap;
                    cursor.retired = None;
                }
                detach(cursor);
                if gap.is_some() {
                    for order in &mut cursor.retry {
                        order.uncertain = true;
                    }
                }
                self.block_template_cache.clear();
            }
            let mut edge = Edge {
                block: link.block,
                parent: link.parent,
                bytes: id_bytes + size_of::<Edge>(),
                ids,
                _ids_lease: ids_lease,
                orders: Vec::new(),
            };
            let result = self.apply_accepted_transactions(consensus, link.daa, &receipt.transactions, Some(&mut edge));
            edge.attach_retries(cursor, &receipt.transactions);
            cursor.bytes = cursor.bytes.saturating_add(edge.bytes);
            cursor.chain.push_back(edge);
            let mut pool = self.mempool.write();
            // A pool failure must not advance the receipt cursor. Preserve
            // the original orders for the next successful selected read.
            let admitted = match result {
                Ok(admitted) => admitted,
                Err(error) => {
                    cursor.pop(&mut pool, true);
                    drop(pool);
                    // Removal can fail after changing the frontier. Publish
                    // only once the writer and the partial receipt are gone.
                    self.publish_template_change();
                    return Err(io::Error::other(error.to_string()));
                }
            };
            cursor.trim(&mut pool, limit, self.config.mempool_size_limit);
            drop(pool);
            relay.extend(admitted);
        }

        // Only after the new branch is installed: no fee replacement,
        // stale UTXO entries, nonce shortcuts or submission of strangers'
        // orders. A selected duplicate or a conflicting new spend wins.
        // Retry a bounded FIFO page. A local refusal goes to the back.
        // Leave unvisited orders intact on generation drift or read failure.
        let mut remaining = self.config.maximum_mass_per_block;
        // Parent and cancel may have been accepted on separate edges,
        // neither as a removed descendant. If an input is missing, index
        // the remaining FIFO at most once for this page. A deferred parent
        // is a reason to retry, never evidence of an available input.
        let pending_parents = std::cell::OnceCell::new();
        let waiting_for_parent = |order: &Order, retry: &VecDeque<Order>| {
            if order.descendant {
                return true;
            }
            let parents = pending_parents.get_or_init(|| retry.iter().map(|row| row.tx.id()).collect::<std::collections::HashSet<_>>());
            order.tx.inputs.iter().any(|input| parents.contains(&input.previous_outpoint.transaction_id))
        };
        for _ in 0..cursor.retry.len().min(PALW_CARRIER_SWEEP_PER_BLOCK) {
            unchanged()?;
            let order = cursor.retry.front().cloned().unwrap();
            let mass = consensus.calculate_transaction_non_contextual_masses(&order.tx).max();
            let Some(after) = remaining.checked_sub(mass) else {
                if mass > self.config.maximum_mass_per_block {
                    // No single unprocessable entry can monopolize the queue.
                    cursor.retry.rotate_left(1);
                    continue;
                }
                break;
            };
            remaining = after;
            if order.uncertain {
                // When we missed part of the selected interval, the old
                // acceptance may still be live. Never infer rollback from a
                // truncated walk. Require every original input on the checked
                // ledger and in the current virtual view before normal admission.
                let available = !order.tx.inputs.is_empty()
                    && order.tx.inputs.iter().all(|input| {
                        let point = input.previous_outpoint;
                        let Ok(Some(selected)) = consensus.get_checked_selected_utxo_entry_v1(point) else { return false };
                        consensus.get_checked_virtual_utxo_entry_v1(point).is_ok_and(|entry| entry.as_ref() == Some(&selected))
                    });
                unchanged()?;
                if !available {
                    cursor.retry.rotate_left(1);
                    continue;
                }
            }
            let result = self.validate_and_insert_transaction(
                consensus,
                (*order.tx).clone(),
                order.priority,
                Orphan::Forbidden,
                RbfPolicy::Forbidden,
            );
            unchanged()?;
            cursor.retry.pop_front();
            match result {
                Err(MiningManagerError::MempoolError(err)) if err.is_local_native_retry_v1()
                    || (matches!(err, RuleError::RejectMissingOutpoint | RuleError::RejectDisallowedOrphan(_))
                        && waiting_for_parent(&order, &cursor.retry)) => {
                    // A child may precede its parent on the bounded page or
                    // the parent's own validation may still be pending. No
                    // orphan relay, replacement or validity shortcut.
                    cursor.retry.push_back(order);
                    continue;
                }
                Ok(accepted) => relay.extend(accepted.accepted),
                Err(err) => debug!("Detached market order {} not readmitted: {err}", order.tx.id()),
            }
            cursor.bytes = cursor.bytes.saturating_sub(order_size(&order.tx));
        }
        if !relay.is_empty() {
            unchanged()?;
        }
        Ok(relay)
    }

    /// Either builder can reach this while reconciling selector errors.
    /// If a receipt reader owns the cursor, conservatively keep pending orders.
    pub(super) fn protect_pending_orders(&self) -> bool {
        self.selected_acceptance.try_lock().is_none_or(|cursor| cursor.active_or_unknown)
    }

    pub(super) fn poll_selected_acceptance(&self, consensus: &dyn ConsensusApi) {
        let Some(profile) = self.selected_profile.get() else { return };
        let Some(mut cursor) = self.selected_acceptance.try_lock() else { return };
        // Polling updates the pool only. The normal relay path still owns
        // its sync, throttling and high-priority rebroadcast decisions.
        let _ = self.refresh_selected(consensus, &mut cursor, **profile);
    }

    fn refresh_selected(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        profile: Gc2Profile,
    ) -> Option<Vec<Arc<Transaction>>> {
        cursor.active_or_unknown = true;
        let observed = match consensus.palw_exec_mempool_tip_v1() {
            Ok(publication) => publication,
            Err(e) if e.kind() == ErrorKind::Unsupported => {
                cursor.active_or_unknown = false;
                if cursor.tip().is_some() {
                    cursor.suspend(&mut self.mempool.write());
                    self.publish_template_change();
                }
                return None;
            }
            Err(e) => {
                debug!("GC2 mempool publication pending: {e}");
                return Some(vec![]);
            }
        };
        let result =
            self.reconcile_selected(consensus, cursor, observed, profile.manifest().history.max_parent_reads as usize, |block| {
                if block == profile.manifest().bootstrap.block {
                    return Ok(None);
                }
                let h = consensus.get_header(block).map_err(|_| ErrorKind::WouldBlock)?;
                if !profile.exec_annex_at(h.daa_score) {
                    return Ok(None);
                }
                let link = PinnedGc2Header::read(profile, &h, block).map_err(|_| ErrorKind::InvalidData)?;
                if h.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1 {
                    return Err(ErrorKind::InvalidData.into());
                }
                Ok(Some(Link { block, parent: link.declared_security_parent(), daa: h.daa_score }))
            });
        Some(result.unwrap_or_else(|e| {
            warn!("GC2 selected mempool update deferred at {}: {e}", observed.1);
            vec![]
        }))
    }

    fn handle_gc2_arrival(
        &self,
        consensus: &dyn ConsensusApi,
        profile: Gc2Profile,
        daa: u64,
        body: &[Transaction],
    ) -> MiningManagerResult<Vec<Arc<Transaction>>> {
        let mut cursor = self.selected_acceptance.lock();
        match self.refresh_selected(consensus, &mut cursor, profile) {
            Some(admitted) => Ok(admitted),
            None if profile.exec_annex_at(daa) => Ok(vec![]),
            None => self.handle_new_block_transactions(consensus, daa, body),
        }
    }
}

impl MiningManagerProxy {
    /// Install the same immutable capability used by block notifications.
    /// This does not activate an annex. Every poll rechecks the virtual fence.
    pub fn observe_gc2_acceptance(&self, profile: Gc2Profile) {
        if profile.exec_annex_activation_daa().is_some() {
            let _ = self.inner.selected_profile.set(Box::new(profile));
        }
    }

    pub async fn handle_gc2_block_transactions(
        self,
        consensus: &ConsensusProxy,
        profile: Gc2Profile,
        daa: u64,
        body: kaspa_consensus_core::block::BlockTransactionsV3,
    ) -> MiningManagerResult<Vec<Arc<Transaction>>> {
        consensus.clone().spawn_blocking(move |c| self.inner.handle_gc2_arrival(c, profile, daa, &body)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutils::consensus_mock::ConsensusMock;
    use kaspa_consensus_core::{
        constants::{SOMPI_PER_KASPA, TX_VERSION},
        palw_state_v2::moe3_order::batch::TAG,
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{ScriptPublicKey, scriptvec},
    };
    use kaspa_txscript::test_helpers::{create_transaction, op_true_script};

    fn h(n: u64) -> BlockHash {
        BlockHash::from_u64_word(n)
    }

    fn fixture() -> (MiningManager, ConsensusMock, Transaction, Transaction) {
        let mut consensus = ConsensusMock::new();
        let manager = MiningManager::new(1_000, true, 500_000, Some(u64::MAX), Arc::new(MiningCounters::default()));
        let funding = Transaction::new(
            TX_VERSION,
            vec![],
            vec![TransactionOutput::new(500 * SOMPI_PER_KASPA, op_true_script().0)],
            0,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let mut order = create_transaction(&funding, 100_000);
        order.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        order.payload = TAG.to_vec();
        order.finalize();
        let competing = create_transaction(&funding, 200_000);
        consensus.add_transaction(funding, 1);
        (manager, consensus, order, competing)
    }

    fn apply(
        manager: &MiningManager,
        consensus: &mut ConsensusMock,
        cursor: &mut Cursor,
        tip: u64,
        parent: u64,
    ) -> io::Result<Vec<Arc<Transaction>>> {
        consensus.selected_tip = Some((tip, h(tip)));
        manager.reconcile_selected(consensus, cursor, (tip, h(tip)), 8, |block| {
            assert_eq!(block, h(tip));
            Ok(Some(Link { block, parent: h(parent), daa: 100 }))
        })
    }

    #[test]
    fn same_parent_poll_sees_order_after_single_or_batch_ingress() {
        for batch in [false, true] {
            let (manager, consensus, order, _) = fixture();
            let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
            assert_eq!(manager.get_block_template(&consensus, &miner).unwrap().block.transactions.len(), 1);
            if batch {
                let result = manager.validate_and_insert_transaction_batch(
                    &consensus,
                    vec![order.clone()],
                    Priority::Low,
                    Orphan::Forbidden,
                    RbfPolicy::Forbidden,
                );
                assert_eq!(result.len(), 1);
                assert!(result[0].is_ok());
            } else {
                manager
                    .validate_and_insert_transaction(
                        &consensus,
                        order.clone(),
                        Priority::High,
                        Orphan::Forbidden,
                        RbfPolicy::Forbidden,
                    )
                    .unwrap();
            }
            let fresh = manager.get_block_template(&consensus, &miner).unwrap();
            assert_eq!(fresh.block.transactions[1].id(), order.id());
            assert!(
                manager.block_template_cache.lock(consensus.get_virtual_state_approx_id()).get_immutable_cached_template().is_none()
            );
        }
    }

    fn cancel(parent: &Transaction) -> Transaction {
        use kaspa_consensus_core::palw_state_v2::moe3_order::{Order, Side};
        let mut child = create_transaction(parent, 100_000);
        child.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        child.payload = Order {
            genesis: h(11), model: h(12), bond: None, deadline: 1000,
            side: Side::Cancel { period: 1, target: parent.id(), nonce: 2 },
        }.payload();
        child.finalize();
        child
    }

    #[test]
    fn admission_and_exec_selection_finish_inside_an_outstanding_ordinary_build() {
        use std::time::{Duration, Instant};
        let (manager, consensus, order, _) = fixture();
        let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
        let old = manager.get_block_template(&consensus, &miner).unwrap();
        let pending = manager.block_template_cache.lock(consensus.get_virtual_state_approx_id());
        pending.discard();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                manager.validate_and_insert_transaction(
                    &consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden,
                ).unwrap();
                let refill = ExecRefill {
                    deadline: Instant::now() + Duration::from_secs(10),
                    select: &|_, _| Default::default(),
                    deferred: Default::default(),
                };
                let fresh = manager.template_for_producer(&consensus, &miner, Some(&refill)).unwrap();
                send.send(fresh.block.transactions[1].id()).unwrap();
            });
            let received = receive.recv_timeout(Duration::from_secs(5));
            // Release the guard before joining, even on regression/timeout.
            drop(pending.set_immutable_cached_template(old));
            worker.join().unwrap();
            assert_eq!(received.unwrap(), order.id());
        });
        assert!(manager.block_template_cache.lock(consensus.get_virtual_state_approx_id()).get_immutable_cached_template().is_none());
    }

    #[test]
    fn promotion_of_an_already_pooled_cancel_wakes_the_producer_without_new_admissions() {
        let (manager, mut consensus, order, _) = fixture();
        let manager = Arc::new(manager);
        let producer = MiningManagerProxy::new(manager.clone());
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        for tx in [&order, &child] {
            let before = producer.template_revision();
            manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
            assert_ne!(before, producer.template_revision());
        }
        consensus.selected_receipts.insert(h(2), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        let arrivals = producer.snapshot().high_priority_tx_counts;
        let before = producer.template_revision();
        producer.clear_cached_template();
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert_eq!(before, producer.template_revision(), "a poll must not wake itself");
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert_eq!(producer.snapshot().high_priority_tx_counts, arrivals);
        assert_ne!(producer.template_revision(), before);
        let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
        let candidate = manager.get_block_template(&consensus, &miner).unwrap();
        assert_eq!(candidate.block.transactions[1].id(), child.id());
        // The order returns after a detach. Its child's change input now
        // depends on that order again and must leave the ready frontier.
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
        let candidate = manager.get_block_template(&consensus, &miner).unwrap();
        assert_eq!(candidate.block.transactions[1].id(), order.id());
        assert_eq!(candidate.block.transactions.len(), 2);
    }

    #[test]
    fn competing_spend_rewind_recovers_the_cancel_after_its_parent_can_be_revalidated() {
        let (manager, mut consensus, order, competitor) = fixture();
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        for tx in [&order, &child] {
            manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
        }
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![competitor]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
        consensus.set_status(
            order.id(),
            Err(TxRuleError::LocalNativeStateContextUnavailable(
                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            )),
        );
        assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
        assert_eq!(cursor.retry.len(), 2);
        assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
        consensus.set_status(order.id(), Ok(()));
        let restored = apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert_eq!(restored, vec![Arc::new(order), Arc::new(child)]);
        assert!(cursor.retry.is_empty());
        assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
    }

    #[test]
    fn detached_witness_refusal_does_not_evict_its_same_id_replacement() {
        let (manager, consensus, order, _) = fixture();
        let id = order.id();
        let mut replacement = order.clone();
        replacement.inputs[0].signature_script.push(0);
        replacement.finalize();
        assert_eq!(id, replacement.id());
        manager.validate_and_insert_transaction(&consensus, order, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        let detached = manager.get_transaction(&id, TransactionQuery::TransactionsOnly).unwrap().tx;
        assert!(manager.mempool.read().still_pooled(&detached));
        let snapshot = manager.mempool.read().order_admissions;
        manager.mempool.write().remove_transaction(&id, false, TxRemovalReason::Muted, "").unwrap();
        manager.validate_and_insert_transaction(&consensus, replacement.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        assert!(!manager.mempool.read().still_pooled(&detached));
        let stale = HashMap::from([(id, TxRuleError::PalwModelMarketNotEligible("older witness".into()))]);
        manager.remove_invalid_for_attempt(stale, snapshot).unwrap();
        consensus.set_palw_market_carrier_refusal(id, Some("older witness".into()));
        let sweep = PalwCarrierSweepV1 { market: vec![(id, detached)], h1: vec![] };
        assert_eq!(manager.evict_palw_refused_carriers(&consensus, sweep), 0);
        assert_eq!(manager.get_transaction(&id, TransactionQuery::TransactionsOnly).unwrap().tx.as_ref(), &replacement);
    }

    #[test]
    fn candidate_is_not_acceptance_then_competing_spend_and_two_reorgs_restore_same_order() {
        let (manager, mut consensus, order, competitor) = fixture();
        let mut cursor = Cursor::default();
        manager
            .validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        let pooled = || manager.get_transaction(&order.id(), TransactionQuery::All).map(|t| t.tx);
        let original = pooled().unwrap();
        consensus.selected_receipts.insert(h(2), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        // Same selected tip, no accepted row for either the order or
        // the competing attachment. A second wake-up must not reread it.
        consensus.selected_receipts.remove(&h(2));
        assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
        assert_eq!(pooled().unwrap(), original);
        assert!(!manager.has_accepted_transaction(&order.id()));
        consensus.selected_receipts.insert(h(3), vec![competitor.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert!(pooled().is_none());
        assert!(manager.has_accepted_transaction(&competitor.id()));
        assert!(!manager.has_accepted_transaction(&order.id()));
        consensus.selected_receipts.insert(h(4), vec![order.clone()]);
        assert!(apply(&manager, &mut consensus, &mut cursor, 4, 2).unwrap().is_empty());
        assert!(pooled().is_none());
        assert!(!manager.has_accepted_transaction(&competitor.id()));
        assert!(manager.has_accepted_transaction(&order.id()));
        let restored = apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert_eq!(restored, vec![original.clone()]);
        assert_eq!(pooled().unwrap(), original);
        assert!(!manager.has_accepted_transaction(&order.id()));
    }

    #[test]
    fn rollback_rechecks_expiry_and_retries_only_local_unavailability() {
        for pending in [true, false] {
            let (manager, mut consensus, order, _) = fixture();
            let mut cursor = Cursor::default();
            manager
                .validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
            consensus.selected_receipts.insert(h(2), vec![]);
            consensus.selected_receipts.insert(h(3), vec![order.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            if pending {
                consensus.set_status(
                    order.id(),
                    Err(TxRuleError::LocalNativeStateContextUnavailable(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    )),
                );
            } else {
                consensus.set_palw_market_carrier_refusal(order.id(), Some("expired".into()));
            }
            assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
            assert!(!manager.has_transaction(&order.id(), TransactionQuery::All));
            assert_eq!(!cursor.retry.is_empty(), pending);
            consensus.set_status(order.id(), Ok(()));
            consensus.set_palw_market_carrier_refusal(order.id(), None);
            let next = apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            assert_eq!(!next.is_empty(), pending);
            assert!(cursor.retry.is_empty());
        }
    }

    #[test]
    fn crossing_back_before_activation_retires_only_the_selected_cache_and_waits() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        manager
            .validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert!(manager.has_accepted_transaction(&order.id()));
        cursor.suspend(&mut manager.mempool.write());
        assert!(!manager.has_accepted_transaction(&order.id()));
        assert!(!manager.has_transaction(&order.id(), TransactionQuery::All));
        assert_eq!(cursor.retry.len(), 1);
        consensus.selected_receipts.insert(h(4), vec![]);
        let restored = apply(&manager, &mut consensus, &mut cursor, 4, 2).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id(), order.id());
        assert!(cursor.retry.is_empty());
    }

    #[test]
    fn overrun_uses_only_verified_receipts_and_holds_orders_with_unavailable_inputs() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        manager
            .validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        consensus.selected_receipts.insert(h(2), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert!(manager.has_accepted_transaction(&order.id()));

        // 8 and 9 are not in the local archive. A trusted, newly selected
        // tip with no common point inside the limit still has its own record.
        consensus.selected_tip = Some((10, h(10)));
        consensus.selected_input_pending = true;
        consensus.selected_receipts.insert(h(10), vec![]);
        let gap = manager
            .reconcile_selected(&consensus, &mut cursor, (10, h(10)), 2, |block| {
                Ok(Some(Link { block, parent: if block == h(10) { h(9) } else { h(8) }, daa: 100 }))
            })
            .unwrap();
        assert!(gap.is_empty());
        assert_eq!(cursor.gap, Some((h(2), h(10))));
        assert_eq!(cursor.tip(), Some(h(10)));
        assert!(cursor.retry.front().unwrap().uncertain);
        assert!(!manager.has_transaction(&order.id(), TransactionQuery::All));
        assert!(!manager.has_accepted_transaction(&order.id()));

        // The next real acceptance is handled while this one remains pending.
        consensus.selected_receipts.insert(h(11), vec![]);
        assert!(apply(&manager, &mut consensus, &mut cursor, 11, 10).unwrap().is_empty());
        assert_eq!(cursor.tip(), Some(h(11)));
        consensus.selected_input_pending = false;
        let retry = apply(&manager, &mut consensus, &mut cursor, 11, 10).unwrap();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].id(), order.id());
        assert!(cursor.retry.is_empty());
    }

    #[test]
    fn a_full_undo_window_keeps_a_cursor_and_never_replays_the_same_receipt() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        consensus.selected_receipts.insert(h(2), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        cursor.trim(&mut manager.mempool.write(), 1, 0);
        assert!(cursor.chain.is_empty());
        assert_eq!(cursor.tip(), Some(h(2)));
        consensus.selected_receipts.clear();
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        consensus.selected_receipts.insert(h(3), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert_eq!(cursor.tip(), Some(h(3)));
        assert!(cursor.gap.is_none());
        let mut receipt = Receipt::default();
        assert_eq!(receipt.capture(&order, 0).unwrap_err().kind(), ErrorKind::OutOfMemory);
        assert!(receipt.transactions.is_empty());
    }

    #[test]
    fn receipt_lock_contention_and_unknown_inputs_never_evict_an_order() {
        let (manager, consensus, order, _) = fixture();
        manager
            .validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        let mut guard = manager.selected_acceptance.lock();
        assert!(manager.protect_pending_orders());
        manager.remove_invalid_block_template_transactions(HashMap::from([(order.id(), TxRuleError::MissingTxOutpoints)])).unwrap();
        assert!(manager.has_transaction(&order.id(), TransactionQuery::All));
        guard.active_or_unknown = true;
        drop(guard);
        consensus.set_status(order.id(), Err(TxRuleError::MissingTxOutpoints));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        manager.revalidate_high_priority_transactions(&consensus, tx);
        assert!(rx.try_recv().is_err());
        assert!(manager.has_transaction(&order.id(), TransactionQuery::All));
        assert!(!manager.has_accepted_transaction(&order.id()));
        manager.selected_acceptance.lock().active_or_unknown = false;
        manager.remove_invalid_block_template_transactions(HashMap::from([(order.id(), TxRuleError::MissingTxOutpoints)])).unwrap();
        assert!(!manager.has_transaction(&order.id(), TransactionQuery::All));
    }

    #[test]
    fn missing_notifications_replay_the_verified_suffix_in_order_and_detect_header_cycles() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        consensus.selected_receipts.insert(h(2), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        consensus.selected_receipts.insert(h(4), vec![]);
        consensus.selected_tip = Some((6, h(4)));
        manager
            .reconcile_selected(&consensus, &mut cursor, (6, h(4)), 2, |block| {
                Ok(Some(Link { block, parent: if block == h(4) { h(3) } else { h(2) }, daa: 100 }))
            })
            .unwrap();
        assert_eq!(cursor.chain.iter().map(|e| e.block).collect::<Vec<_>>(), vec![h(3), h(4)]);
        assert!(cursor.gap.is_none());
        assert!(manager.has_accepted_transaction(&order.id()));
        let cycle = cursor.plan(h(5), 2, |block| Ok(Some(Link { block, parent: if block == h(5) { h(6) } else { h(5) }, daa: 100 })));
        assert!(matches!(cycle, Err(e) if e.kind()==ErrorKind::InvalidData));
        assert_eq!(cursor.tip(), Some(h(4)));
    }

    #[test]
    fn partial_stale_and_duplicate_receipts_do_not_remove_or_release_inputs() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        manager
            .validate_and_insert_transaction(&consensus, order.clone(), Priority::Low, Orphan::Forbidden, RbfPolicy::Forbidden)
            .unwrap();
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        consensus.selected_read_pending = true;
        assert_eq!(apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap_err().kind(), ErrorKind::WouldBlock);
        consensus.selected_read_pending = false;
        consensus.selected_tip = Some((4, h(3)));
        let stale = manager
            .reconcile_selected(&consensus, &mut cursor, (3, h(3)), 8, |block| Ok(Some(Link { block, parent: h(2), daa: 100 })));
        assert_eq!(stale.unwrap_err().kind(), ErrorKind::WouldBlock);
        consensus.selected_receipts.insert(h(3), vec![order.clone(), order.clone()]);
        assert_eq!(apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(cursor.chain.is_empty());
        assert!(manager.get_transaction(&order.id(), TransactionQuery::All).is_some());
        assert!(!manager.has_accepted_transaction(&order.id()));
    }
}
