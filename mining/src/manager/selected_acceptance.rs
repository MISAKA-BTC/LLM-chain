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
    collections::{HashSet, VecDeque},
    io::{self, ErrorKind},
};

type Publication = (u64, BlockHash);
// Do not retain foreign bodies. Output counts let undo use the pool's
// spender index even if this node never admitted the selected parent.
type Accepted = (TransactionId, usize);

// A changed pool dependency invalidates this order's validation only.
// A lost publication or an expired slot still stops the whole page.
pub(super) struct Readmission {
    pub(super) deadline: Option<std::time::Instant>,
    pub(super) parents_changed: bool,
}

// The outer loop checks the full (generation, sink) publication before
// and after revalidation. A generation identifies one immutable publication.
// Recheck it on both sides of contextual validation and immediately after
// acquiring the pool writer. Never read the ledger under that lock.
fn retry_guard(generation: u64, deadline: Option<std::time::Instant>) -> LocalTransactionSubmissionGuard {
    let current = move |api: &dyn ConsensusApi| {
        if api.palw_producer_read_generation_v1() == Some(generation)
            && deadline.is_none_or(|end| std::time::Instant::now() < end)
        {
            Ok(())
        } else {
            Err("selected publication changed or market readmission expired".to_string())
        }
    };
    Box::new(move |api| {
        current(api)?;
        Ok(Box::new(current))
    })
}

fn contains_id(rows: &[Accepted], id: TransactionId) -> bool {
    rows.binary_search_by_key(&id, |&(key, _)| key).is_ok()
}

#[derive(Clone)]
struct Order {
    tx: Arc<Transaction>,
    priority: Priority,
    uncertain: bool,
    // A conflicting spend also removed this row's in-pool ancestor.
    // Its original inputs may not have returned to the pool yet.
    descendant: bool,
    // A promotion withdrawn solely to recheck its inputs was already
    // pooled. Its revalidation alone must not generate another relay.
    passive: bool,
}

/// Only retain orders already admitted by this node. Never synthesize a
/// submission from an arbitrary block payload or persist a signature anew.
pub(super) struct Edge {
    block: BlockHash,
    parent: BlockHash,
    ids: Vec<Accepted>,
    _ids_lease: Option<NativeDemandLeaseV1>,
    orders: Vec<Order>,
    // Consumed by the pool writer before this edge enters the undo log.
    promoted_roots: Vec<Arc<Transaction>>,
    bytes: usize,
}

/// A parent and its cancellation can have been accepted on different
/// edges, in which case neither remains in the pool's dependency index.
/// Keep the entire pending conflict on the replacement edge. A confirmed
/// parent, even under a different witness, still supplies its outputs.
fn pending_conflicts(retry: &VecDeque<Order>, accepted: &[Accepted], transactions: &[Transaction]) -> HashSet<TransactionId> {
    let mut blocked = HashSet::new();
    if retry.is_empty() || transactions.is_empty() {
        return blocked;
    }
    let spent: HashSet<_> = transactions.iter().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)).collect();
    let mut visit = Vec::new();
    for order in retry {
        let id = order.tx.id();
        if !contains_id(accepted, id)
            && order.tx.inputs.iter().any(|input| spent.contains(&input.previous_outpoint))
            && blocked.insert(id)
        {
            visit.push(id);
        }
    }
    if visit.is_empty() {
        return blocked;
    }
    // The FIFO may have rotated. Traverse each pending input at most
    // once after indexing, without assuming parent-before-child ordering.
    let mut children: HashMap<TransactionId, Vec<usize>> = retry
        .iter()
        .map(|order| order.tx.id())
        .filter(|id| !contains_id(accepted, *id))
        .map(|id| (id, Vec::new()))
        .collect();
    for (index, order) in retry.iter().enumerate() {
        if !children.contains_key(&order.tx.id()) {
            continue;
        }
        for input in &order.tx.inputs {
            if let Some(indices) = children.get_mut(&input.previous_outpoint.transaction_id) {
                indices.push(index);
            }
        }
    }
    while let Some(parent) = visit.pop() {
        if let Some(indices) = children.remove(&parent) {
            for index in indices {
                let id = retry[index].tx.id();
                if blocked.insert(id) {
                    visit.push(id);
                }
            }
        }
    }
    blocked
}

impl Edge {
    pub(super) fn remove_promoted_conflicts(&mut self, pool: &mut Mempool) -> crate::mempool::errors::RuleResult<()> {
        for parent in std::mem::take(&mut self.promoted_roots) {
            pool.remove_promoted_redeemers(&parent, |row, descendant| {
                if kaspa_consensus_core::palw_state_v2::moe3_order::provisional::is_order(&row.mtx.tx) {
                    self.remember(&row.mtx.tx, row.priority, descendant);
                }
            })?;
        }
        Ok(())
    }

    pub(super) fn remember(&mut self, tx: &Arc<Transaction>, priority: Priority, descendant: bool) {
        self.bytes = self.bytes.saturating_add(order_size(tx));
        self.orders.push(Order { tx: tx.clone(), priority, uncertain: false, descendant, passive: false });
    }

    fn attach_retries(&mut self, cursor: &mut Cursor, conflicts: &HashSet<TransactionId>) {
        if cursor.retry.is_empty() || self.ids.is_empty() {
            return;
        }
        // Admission may have succeeded just before the publication changed,
        // leaving the same witness both in the FIFO and in the pool. Index
        // actual removals, including descendants of a conflicting spend.
        // The txid alone does not identify the signature scripts.
        let removed: HashMap<_, _> = self.orders.iter().enumerate().map(|(i, row)| (row.tx.id(), i)).collect();
        let actual_removals = self.orders.len();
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
            } else if contains_id(&self.ids, tx.id()) || conflicts.contains(&tx.id()) {
                // Preserve the original gap check even if a later receipt
                // spends the same funds, then is itself detached.
                self.bytes = self.bytes.saturating_add(order_size(tx));
                // A subsequent actual conflict/acceptance is now the
                // reason for withholding this order, not a local recheck.
                let mut held = order.clone();
                held.passive = false;
                self.orders.push(held);
            } else {
                return true;
            }
            moved = moved.saturating_add(order_size(tx));
            false
        });
        // A promoted child was removed before the detached parent moved
        // here. On rollback offer the original FIFO first, so a child can
        // be readmitted immediately after its parent on the same page.
        self.orders.rotate_left(actual_removals);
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

    // A locally submitted cancel can itself have left the pool on a
    // later receipt. The live spender index cannot find it when undoing
    // a parent known only from the chain. Keep its original signed bytes
    // retryable on missing inputs, without ever submitting the parent.
    fn mark_receipt_dependents(&mut self, keep: usize, replacing: &[Accepted]) -> io::Result<()> {
        let detached = self.chain.iter().skip(keep);
        if !detached.clone().any(|edge| !edge.ids.is_empty()) {
            return Ok(());
        }
        let local = self.retry.iter().chain(detached.clone().flat_map(|edge| edge.orders.iter()));
        // Index only references from retained orders, never every output
        // on a long detached branch. Charge temporary storage before undo.
        let inputs = local.clone().filter(|row| !row.descendant).try_fold(0usize, |n, row| {
            n.checked_add(row.tx.inputs.len()).ok_or(ErrorKind::OutOfMemory)
        })?;
        if inputs == 0 {
            return Ok(());
        }
        let bytes = inputs.checked_mul(size_of::<Accepted>()).ok_or(ErrorKind::OutOfMemory)?;
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|_| ErrorKind::WouldBlock)?;
        let mut sources = Vec::<Accepted>::new();
        sources.try_reserve_exact(inputs).map_err(|_| ErrorKind::OutOfMemory)?;
        for row in local.clone().filter(|row| !row.descendant) {
            sources.extend(row.tx.inputs.iter().map(|input| (input.previous_outpoint.transaction_id, 0)));
        }
        if let Some(ticket) = &lease {
            ticket.materialized_v1();
        }
        sources.sort_unstable();
        sources.dedup();
        for &(id, outputs) in detached.flat_map(|edge| &edge.ids) {
            if let Ok(i) = sources.binary_search_by_key(&id, |source| source.0)
                && !contains_id(replacing, id)
            {
                sources[i].1 = outputs;
            }
        }
        // Let the ordinary FIFO decide dependencies on a locally retained
        // parent. A terminal rejection of that parent must still retire them.
        for row in local {
            if let Ok(i) = sources.binary_search_by_key(&row.tx.id(), |source| source.0) {
                sources[i].1 = 0;
            }
        }
        for row in self.retry.iter_mut().chain(self.chain.iter_mut().skip(keep).flat_map(|edge| &mut edge.orders)) {
            row.descendant |= row.tx.inputs.iter().any(|input| {
                let point = input.previous_outpoint;
                sources.binary_search_by_key(&point.transaction_id, |source| source.0)
                    .is_ok_and(|i| (point.index as usize) < sources[i].1)
            });
        }
        Ok(())
    }

    fn detach_to(&mut self, pool: &mut Mempool, keep: usize, replacing: &[Accepted], limit: usize) -> io::Result<()> {
        self.mark_receipt_dependents(keep, replacing)?;
        while self.chain.len() > keep {
            let edge = self.chain.back_mut().unwrap();
            // A lost parent observed only on-chain must never be re-created
            // from the receipt. A promoted child can still wait in the
            // bounded retry queue for the real parent to return.
            let local: HashSet<_> = edge.orders.iter().map(|order| order.tx.id()).collect();
            for &(parent, outputs) in &edge.ids {
                if contains_id(replacing, parent) {
                    // A different witness can still supply exactly these outputs.
                    continue;
                }
                pool.withdraw_market_children(parent, outputs, |row, descendant| {
                    let tx = &row.mtx.tx;
                    if !kaspa_consensus_core::palw_state_v2::moe3_order::provisional::is_order(tx) {
                        return;
                    }
                    let size = order_size(tx);
                    if size > limit.saturating_sub(self.bytes) {
                        warn!("GC2 mempool undo storage exhausted withdrawing {}", tx.id());
                        return;
                    }
                    self.bytes += size;
                    edge.bytes += size;
                    edge.orders.push(Order {
                        tx: tx.clone(),
                        priority: row.priority,
                        uncertain: false,
                        descendant: descendant || !local.contains(&parent),
                        passive: true,
                    });
                }).map_err(|err| io::Error::other(err.to_string()))?;
            }
            self.pop(pool, true);
        }
        Ok(())
    }

    fn suspend(&mut self, pool: &mut Mempool, limit: usize) -> io::Result<()> {
        // Preserve signed orders through a rollback across the activation
        // edge, but never relay them under the older rules.
        self.detach_to(pool, 0, &[], limit)?;
        self.retired = None;
        Ok(())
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

enum Refresh {
    Selected(Vec<Arc<Transaction>>),
    Legacy(u64),
}

impl MiningManager {
    // The checked tip can require historical reads. Only compare its
    // immutable process-local generation after taking the pool writer.
    // A return to the same tip is not sufficient to reuse a staged receipt.
    fn receipt_writer(
        &self,
        consensus: &dyn ConsensusApi,
        generation: u64,
        deadline: Option<std::time::Instant>,
    ) -> io::Result<parking_lot::RwLockWriteGuard<'_, Mempool>> {
        let pool = match deadline {
            Some(end) => self.mempool.try_write_until(end).ok_or(ErrorKind::TimedOut)?,
            None => self.mempool.write(),
        };
        let current = consensus.palw_producer_read_generation_v1();
        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
            return Err(ErrorKind::TimedOut.into());
        }
        if current != Some(generation) {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(pool)
    }

    #[cfg(test)]
    fn reconcile_selected(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        observed: Publication,
        limit: usize,
        read: impl FnMut(BlockHash) -> io::Result<Option<Link>>,
    ) -> io::Result<Vec<Arc<Transaction>>> {
        self.reconcile_selected_until(consensus, cursor, observed, limit, None, || Ok(()), read)
    }

    // The realtime caller owns the deadline. No cut is allowed from the
    // first mutation of a receipt through installation or complete undo,
    // or between an order's admission and its retry-queue update.
    fn reconcile_selected_until(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        observed: Publication,
        limit: usize,
        deadline: Option<std::time::Instant>,
        check: impl Fn() -> io::Result<()>,
        mut read: impl FnMut(BlockHash) -> io::Result<Option<Link>>,
    ) -> io::Result<Vec<Arc<Transaction>>> {
        if limit == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        check()?;
        let Plan { keep, path, gap } = cursor.plan(observed.1, limit, |block| {
            check()?;
            read(block)
        })?;
        check()?;
        let unchanged = || -> io::Result<()> {
            if consensus.palw_exec_mempool_tip_v1()? != observed {
                return Err(ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        let mut relay = Vec::new();
        if path.is_empty() && keep < cursor.chain.len() {
            unchanged()?;
            check()?;
            let mut pool = self.receipt_writer(consensus, observed.0, deadline)?;
            let result = cursor.detach_to(&mut pool, keep, &[], self.config.mempool_size_limit);
            drop(pool);
            self.publish_template_change();
            result?;
        }
        for (index, link) in path.into_iter().enumerate() {
            check()?;
            let mut receipt = Receipt::default();
            consensus.palw_exec_mempool_transactions_v1(link.block, &mut |tx| {
                check()?;
                receipt.capture(tx, self.config.mempool_size_limit)
            })?;
            check()?;
            let id_bytes = receipt.transactions.len().checked_mul(size_of::<Accepted>()).ok_or(ErrorKind::OutOfMemory)?;
            let ids_lease = reserve_native_pending_requests_v1(id_bytes as u64).map_err(|_| ErrorKind::WouldBlock)?;
            let mut ids = Vec::new();
            ids.try_reserve_exact(receipt.transactions.len()).map_err(|_| ErrorKind::OutOfMemory)?;
            ids.extend(receipt.transactions.iter().map(|tx| (tx.id(), tx.outputs.len())));
            if let Some(ticket) = &ids_lease {
                ticket.materialized_v1();
            }
            ids.sort_unstable();
            if ids.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Err(ErrorKind::InvalidData.into());
            }
            // On a straight extension the retry list is already final.
            // Only a fork can add withdrawals to it under the writer.
            let withdrawing = index == 0 && keep < cursor.chain.len();
            let stage = |cursor: &Cursor| {
                let conflicts = pending_conflicts(&cursor.retry, &ids, &receipt.transactions);
                let promoted_roots = if conflicts.is_empty() {
                    Vec::new()
                } else {
                    cursor.retry.iter().filter(|row| conflicts.contains(&row.tx.id())).map(|row| row.tx.clone()).collect()
                };
                (conflicts, promoted_roots)
            };
            let staged = (!withdrawing).then(|| stage(cursor));
            check()?;
            unchanged()?;
            check()?;
            if index == 0 { self.block_template_cache.clear(); }
            let mut pool = self.receipt_writer(consensus, observed.0, deadline)?;
            if index == 0 {
                if withdrawing && let Err(e) = cursor.detach_to(&mut pool, keep, &ids, self.config.mempool_size_limit) {
                    drop(pool);
                    self.publish_template_change();
                    return Err(e);
                }
                if let Some((old, tip)) = gap {
                    warn!(
                        "GC2 mempool history incomplete between {old} and {tip}: no common point in {limit} parent reads; resuming at verified head only"
                    );
                    cursor.gap = gap;
                    cursor.retired = None;
                    for order in &mut cursor.retry {
                        order.uncertain = true;
                    }
                }
            }
            let (conflicts, promoted_roots) = staged.unwrap_or_else(|| stage(cursor));
            let mut edge = Edge {
                promoted_roots,
                block: link.block,
                parent: link.parent,
                bytes: id_bytes + size_of::<Edge>(),
                ids,
                _ids_lease: ids_lease,
                orders: Vec::new(),
            };
            let result = self.apply_accepted_transactions(consensus, link.daa, &receipt.transactions, Some(&mut edge), pool);
            edge.attach_retries(cursor, &conflicts);
            cursor.bytes = cursor.bytes.saturating_add(edge.bytes);
            cursor.chain.push_back(edge);
            let mut pool = self.mempool.write();
            // A pool failure must not advance the receipt cursor. Preserve
            // the original orders for the next successful selected read.
            let admitted = match result {
                Ok(admitted) => admitted,
                Err(error) => {
                    let keep = cursor.chain.len() - 1;
                    let undo = cursor.detach_to(&mut pool, keep, &[], self.config.mempool_size_limit);
                    if undo.is_err() {
                        cursor.pop(&mut pool, true);
                    }
                    drop(pool);
                    // Removal can fail after changing the frontier. Publish
                    // only once the writer and the partial receipt are gone.
                    self.publish_template_change();
                    undo?;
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
        let guard = std::cell::OnceCell::new();
        let waiting_for_parent = |order: &Order, retry: &VecDeque<Order>| {
            if order.descendant {
                return true;
            }
            let parents = pending_parents.get_or_init(|| retry.iter().map(|row| row.tx.id()).collect::<std::collections::HashSet<_>>());
            order.tx.inputs.iter().any(|input| parents.contains(&input.previous_outpoint.transaction_id))
        };
        for _ in 0..cursor.retry.len().min(PALW_CARRIER_SWEEP_PER_BLOCK) {
            check()?;
            unchanged()?;
            check()?;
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
                let mut available = !order.tx.inputs.is_empty();
                for input in &order.tx.inputs {
                    check()?;
                    let point = input.previous_outpoint;
                    let Ok(Some(selected)) = consensus.get_checked_selected_utxo_entry_v1(point) else {
                        available = false;
                        break;
                    };
                    check()?;
                    if !consensus.get_checked_virtual_utxo_entry_v1(point).is_ok_and(|entry| entry.as_ref() == Some(&selected)) {
                        available = false;
                        break;
                    }
                }
                check()?;
                unchanged()?;
                check()?;
                if !available {
                    cursor.retry.rotate_left(1);
                    continue;
                }
            }
            check()?;
            let mut retry = Readmission { deadline, parents_changed: false };
            let result = self.validate_and_insert_mutable_transaction_guarded(
                consensus,
                MutableTransaction::from_tx((*order.tx).clone()),
                order.priority,
                Orphan::Forbidden,
                RbfPolicy::Forbidden,
                Some(guard.get_or_init(|| retry_guard(observed.0, deadline))),
                Some(&mut retry),
            );
            unchanged()?;
            if retry.parents_changed {
                // Keep the signed row and its original charge. Retry at most
                // once per page without preventing unrelated readmissions.
                check()?;
                cursor.retry.rotate_left(1);
                continue;
            }
            // A transiently unreadable pin is not a terminal rejection,
            // even if the publication is readable again after unlocking.
            if matches!(&result, Err(MiningManagerError::LocalSubmissionWithheld(_))) {
                check()?;
                return Err(ErrorKind::WouldBlock.into());
            }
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
                Ok(accepted) => relay.extend(accepted.accepted.into_iter().filter(|tx| !order.passive || tx.id() != order.tx.id())),
                Err(err) => debug!("Detached market order {} not readmitted: {err}", order.tx.id()),
            }
            cursor.bytes = cursor.bytes.saturating_sub(order_size(&order.tx));
        }
        if !relay.is_empty() {
            // A missed notification can cause multiple receipts to be
            // applied here. An intermediate promotion may have been mined,
            // evicted or replaced again before the final relay.
            {
                check()?;
                let pool = match deadline {
                    Some(end) => self.mempool.try_read_until(end).ok_or(ErrorKind::TimedOut)?,
                    None => self.mempool.read(),
                };
                let mut seen = HashSet::new();
                relay.retain(|tx| pool.still_pooled(tx) && seen.insert(tx.id()));
            }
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
        self.poll_selected_acceptance_until(consensus, None)
    }

    pub(super) fn poll_selected_acceptance_until(&self, consensus: &dyn ConsensusApi, deadline: Option<std::time::Instant>) {
        let Some(profile) = self.selected_profile.get() else { return };
        let Some(mut cursor) = self.selected_acceptance.try_lock() else { return };
        // Polling updates the pool only. The normal relay path still owns
        // its sync, throttling and high-priority rebroadcast decisions.
        let _ = self.refresh_selected(consensus, &mut cursor, **profile, deadline);
    }

    // A rollback through activation is itself a branch change. A legacy
    // body can be handled only while the pre-annex publication is current.
    fn suspend_selected(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        before: Option<u64>,
        deadline: Option<std::time::Instant>,
    ) -> Refresh {
        let pending = || Refresh::Selected(vec![]);
        let Some(generation) = before else { return pending() };
        if consensus.palw_producer_read_generation_v1() != before { return pending(); }
        if cursor.tip().is_some() {
            let Ok(mut pool) = self.receipt_writer(consensus, generation, deadline) else { return pending() };
            let result = cursor.suspend(&mut pool, self.config.mempool_size_limit);
            drop(pool);
            self.publish_template_change();
            if let Err(error) = result {
                warn!("GC2 mempool rollback deferred: {error}");
                return pending();
            }
        }
        if consensus.palw_producer_read_generation_v1() != before { return pending(); }
        cursor.active_or_unknown = false;
        Refresh::Legacy(generation)
    }

    fn refresh_selected(
        &self,
        consensus: &dyn ConsensusApi,
        cursor: &mut Cursor,
        profile: Gc2Profile,
        deadline: Option<std::time::Instant>,
    ) -> Refresh {
        let check = || -> io::Result<()> {
            if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                return Err(ErrorKind::TimedOut.into());
            }
            Ok(())
        };
        cursor.active_or_unknown = true;
        let pending = || Refresh::Selected(vec![]);
        if check().is_err() { return pending(); }
        let before = consensus.palw_producer_read_generation_v1();
        let observed = match consensus.palw_exec_mempool_tip_v1() {
            Ok(publication) => publication,
            Err(e) if e.kind() == ErrorKind::Unsupported => {
                if check().is_err() { return pending(); }
                return self.suspend_selected(consensus, cursor, before, deadline);
            }
            Err(e) => {
                debug!("GC2 mempool publication pending: {e}");
                return pending();
            }
        };
        let result =
            self.reconcile_selected_until(consensus, cursor, observed, profile.manifest().history.max_parent_reads as usize, deadline, check, |block| {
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
        Refresh::Selected(result.unwrap_or_else(|e| {
            if deadline.is_some() && e.kind() == ErrorKind::TimedOut {
                debug!("GC2 realtime mempool catch-up deferred at {}", observed.1);
            } else {
                warn!("GC2 selected mempool update deferred at {}: {e}", observed.1);
            }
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
        match self.refresh_selected(consensus, &mut cursor, profile, None) {
            Refresh::Selected(admitted) => Ok(admitted),
            Refresh::Legacy(_) if profile.exec_annex_at(daa) => Ok(vec![]),
            Refresh::Legacy(generation) => {
                let Ok(pool) = self.receipt_writer(consensus, generation, None) else {
                    cursor.active_or_unknown = true;
                    return Ok(vec![]);
                };
                self.apply_accepted_transactions(consensus, daa, body.get(1..).unwrap_or_default(), None, pool)
            }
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
    fn same_second_exec_can_see_the_order_before_its_orphan_cancel_is_validated() {
        use kaspa_consensus_core::{errors::tx::TxResult, mass::{ContextualMasses, NonContextualMasses}};
        use std::{sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};

        // Probe at the next generation's actual validation boundary. This
        // avoids racing two test threads or relying on a scheduler delay.
        struct Probe<'a> {
            manager: &'a MiningManager,
            native: &'a ConsensusMock,
            miner: &'a MinerData,
            order: TransactionId,
            cancel: TransactionId,
            observed: AtomicBool,
        }
        impl ConsensusApi for Probe<'_> {
            fn get_virtual_daa_score(&self) -> u64 { self.native.get_virtual_daa_score() }
            fn get_sink_blue_score(&self) -> u64 { self.native.get_sink_blue_score() }
            fn calculate_transaction_non_contextual_masses(&self, tx: &Transaction) -> NonContextualMasses {
                self.native.calculate_transaction_non_contextual_masses(tx)
            }
            fn calculate_transaction_contextual_masses(&self, tx: &MutableTransaction) -> Option<ContextualMasses> {
                self.native.calculate_transaction_contextual_masses(tx)
            }
            fn validate_mempool_transaction(&self, tx: &mut MutableTransaction, args: &TransactionValidationArgs) -> TxResult<()> {
                self.native.validate_mempool_transaction(tx, args)
            }
            fn validate_mempool_transactions_in_parallel(
                &self, txs: &mut [MutableTransaction], args: &TransactionValidationBatchArgs,
            ) -> Vec<TxResult<()>> {
                if txs.iter().any(|tx| tx.id() == self.cancel) {
                    assert!(!self.observed.swap(true, Ordering::SeqCst));
                    assert_eq!(self.manager.template_revision.load(Ordering::Acquire), 1);
                    assert_eq!(self.manager.counters.snapshot().high_priority_tx_counts, 1);
                    assert!(self.manager.mempool.try_read().is_some());
                    assert!(self.manager.block_template_cache.lock(self.native.get_virtual_state_approx_id())
                        .get_immutable_cached_template().is_none());
                    let refill = ExecRefill {
                        deadline: Instant::now() + Duration::from_secs(10),
                        select: &|_, _| Default::default(),
                        deferred: Default::default(),
                    };
                    let candidate = self.manager.template_for_producer(self.native, self.miner, TemplatePurpose::RealtimeTx(&refill)).unwrap();
                    assert_eq!(candidate.block.transactions[1].id(), self.order);
                }
                self.native.validate_mempool_transactions_in_parallel(txs, args)
            }
        }

        for batch in [false, true] {
            let (manager, native, order, _) = fixture();
            let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
            let child = cancel(&order);
            let probe = Probe {
                manager: &manager, native: &native, miner: &miner, order: order.id(), cancel: child.id(), observed: AtomicBool::new(false),
            };
            manager.validate_and_insert_transaction(&native, child, Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden).unwrap();
            assert!(manager.has_transaction(&probe.cancel, TransactionQuery::OrphansOnly));
            assert_eq!(manager.get_block_template(&native, &miner).unwrap().block.transactions.len(), 1);
            if batch {
                let results = manager.validate_and_insert_transaction_batch(
                    &probe, vec![order], Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden,
                );
                assert_eq!(results.len(), 2);
                assert!(results.iter().all(Result::is_ok));
            } else {
                manager.validate_and_insert_transaction(&probe, order, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
            }
            assert!(manager.has_transaction(&probe.cancel, TransactionQuery::TransactionsOnly));
            assert!(probe.observed.load(Ordering::SeqCst));
            assert_eq!(manager.template_revision.load(Ordering::Acquire), 2);
            let counts = manager.counters.snapshot();
            assert_eq!((counts.high_priority_tx_counts, counts.low_priority_tx_counts), (1, 1));
        }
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
                let fresh = manager.template_for_producer(&consensus, &miner, TemplatePurpose::RealtimeTx(&refill)).unwrap();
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
    fn delayed_parent_keeps_its_promoted_cancel_out_of_templates_until_admission() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        for tx in [&order, &child] {
            manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
        }
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        let baseline = cursor.bytes;
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
        consensus.set_status(
            order.id(),
            Err(TxRuleError::LocalNativeStateContextUnavailable(
                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            )),
        );
        for _ in 0..2 {
            assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
            assert_eq!(cursor.retry.len(), 2);
            assert_eq!(cursor.bytes, baseline + order_size(&order) + order_size(&child));
            assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
            assert_eq!(manager.mempool.read().ready_transaction_count(), 0);
        }
        consensus.set_status(order.id(), Ok(()));
        let relay = apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert_eq!(relay, vec![Arc::new(order)]);
        assert!(manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
        assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
        assert!(cursor.retry.is_empty());
        assert_eq!(cursor.bytes, baseline);
    }

    #[test]
    fn expired_parent_cannot_leave_its_cancel_ready_after_rollback() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        for tx in [&order, &child] {
            manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
        }
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        let baseline = cursor.bytes;
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        consensus.set_palw_market_carrier_refusal(order.id(), Some("expired".into()));
        assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
        assert_eq!(manager.mempool.read().ready_transaction_count(), 0);
        assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
        assert!(cursor.retry.is_empty());
        assert_eq!(cursor.bytes, baseline);
    }

    #[test]
    fn receipt_only_parent_detaches_after_reselection_under_a_new_witness() {
        let (manager, mut consensus, order, _) = fixture();
        let child = cancel(&order);
        let mut cursor = Cursor::default();
        manager.validate_and_insert_transaction(&consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden)
            .unwrap();
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        let baseline = cursor.bytes;
        let revision = || manager.template_revision.load(std::sync::atomic::Ordering::Acquire);
        let before = revision();
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        assert_eq!(revision(), before + 1, "promotion already published the selected receipt");
        assert!(cursor.chain.back().unwrap().orders.is_empty());
        let pooled = manager.get_transaction(&child.id(), TransactionQuery::TransactionsOnly).unwrap().tx;
        let mut witness = order.clone();
        witness.inputs[0].signature_script.push(0);
        witness.finalize();
        assert_eq!(witness.id(), order.id());
        consensus.selected_receipts.insert(h(4), vec![witness]);
        assert!(apply(&manager, &mut consensus, &mut cursor, 4, 2).unwrap().is_empty());
        assert!(manager.mempool.read().still_pooled(&pooled));
        assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
        assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
        assert_eq!(cursor.retry.len(), 1);
        assert_eq!(cursor.retry[0].tx.id(), child.id());
        assert_eq!(cursor.bytes, baseline + order_size(&child));
        // Only a real source of the original output can restore the child.
        consensus.add_transaction(order.clone(), 100);
        consensus.selected_receipts.insert(h(5), vec![order]);
        assert!(apply(&manager, &mut consensus, &mut cursor, 5, 2).unwrap().is_empty());
        assert!(manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
        assert!(cursor.retry.is_empty());
        assert_eq!(cursor.bytes, baseline + cursor.chain.back().unwrap().bytes);
    }

    #[test]
    fn accepted_cancel_waits_for_its_receipt_only_parent_across_one_or_two_detaches() {
        for separate in [false, true] {
            let (manager, mut consensus, order, _) = fixture();
            let mut cursor = Cursor::default();
            let child = cancel(&order);
            manager.validate_and_insert_transaction(&consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden)
                .unwrap();
            consensus.selected_receipts.insert(h(2), vec![]);
            consensus.selected_receipts.insert(h(3), vec![order.clone()]);
            consensus.selected_receipts.insert(h(4), vec![child.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            let baseline = cursor.bytes;
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            let signed = manager.get_transaction(&child.id(), TransactionQuery::TransactionsOnly).unwrap().tx;
            apply(&manager, &mut consensus, &mut cursor, 4, 3).unwrap();
            assert!(manager.has_accepted_transaction(&child.id()));
            assert_eq!(manager.transaction_count(TransactionQuery::All), 0);

            if separate {
                // The second detach must also find a previously deferred child.
                consensus.set_status(
                    child.id(),
                    Err(TxRuleError::LocalNativeStateContextUnavailable(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    )),
                );
                assert!(apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap().is_empty());
                assert_eq!(cursor.retry.len(), 1);
                assert!(!cursor.retry[0].descendant);
                consensus.set_status(child.id(), Ok(()));
            }

            for _ in 0..2 {
                assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
                assert!(!manager.has_accepted_transaction(&child.id()));
                assert!(!manager.has_accepted_transaction(&order.id()));
                assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
                assert_eq!(cursor.retry.len(), 1);
                let pending = &cursor.retry[0];
                assert!(pending.descendant && !pending.passive);
                assert_eq!(pending.priority, Priority::Low);
                assert_eq!(pending.tx, signed);
                assert_eq!(cursor.bytes, baseline + order_size(&signed));
            }

            // A real reselected parent may have a different witness. The
            // cancel must use its original witness and be relayed only once.
            let mut witness = order.clone();
            witness.inputs[0].signature_script.push(0);
            witness.finalize();
            assert_eq!(witness.id(), order.id());
            consensus.add_transaction(witness.clone(), 100);
            consensus.selected_receipts.insert(h(5), vec![witness]);
            assert_eq!(apply(&manager, &mut consensus, &mut cursor, 5, 2).unwrap(), vec![signed]);
            assert!(apply(&manager, &mut consensus, &mut cursor, 5, 2).unwrap().is_empty());
            assert!(cursor.retry.is_empty());
            assert_eq!(cursor.bytes, baseline + cursor.chain.back().unwrap().bytes);
            assert!(manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
            assert!(!manager.has_transaction(&order.id(), TransactionQuery::All));
        }
    }

    #[test]
    fn promotion_withdrawal_never_exceeds_the_local_undo_budget() {
        for fits in [false, true] {
            let (manager, mut consensus, order, _) = fixture();
            let mut cursor = Cursor::default();
            let child = cancel(&order);
            for tx in [&order, &child] {
                manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                    .unwrap();
            }
            consensus.selected_receipts.insert(h(3), vec![order.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            let limit = cursor.bytes + order_size(&child) - usize::from(!fits);
            cursor.detach_to(&mut manager.mempool.write(), 0, &[], limit).unwrap();
            assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
            assert_eq!(cursor.retry.len(), 1 + usize::from(fits));
            assert_eq!(cursor.bytes, order_size(&order) + if fits { order_size(&child) } else { 0 });
            assert!(cursor.bytes <= limit);
        }
    }

    #[test]
    fn partial_orphan_forgets_detached_receipt_input_before_the_other_input_arrives() {
        let (manager, mut consensus, order, _) = fixture();
        let mut child = cancel(&order);
        let mut second = child.inputs[0].clone();
        second.previous_outpoint.transaction_id = h(41);
        child.inputs.push(second);
        child.finalize();
        let mut cursor = Cursor::default();
        manager.validate_and_insert_transaction(&consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden)
            .unwrap();
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![order]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        let partial = || manager.get_transaction(&child.id(), TransactionQuery::OrphansOnly).unwrap();
        assert!(partial().entries[0].is_some());
        assert!(partial().entries[1].is_none());
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert!(partial().entries.iter().all(Option::is_none));
    }

    #[test]
    fn conflict_on_replacement_branch_holds_both_selected_and_promoted_cancels_until_detach() {
        for selected_child in [false, true] {
            let (manager, mut consensus, order, competitor) = fixture();
            let child = cancel(&order);
            let mut cursor = Cursor::default();
            for tx in [&order, &child] {
                manager
                    .validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                    .unwrap();
            }
            consensus.selected_receipts.insert(h(2), vec![]);
            consensus.selected_receipts.insert(h(3), vec![order.clone()]);
            consensus.selected_receipts.insert(h(4), vec![child.clone()]);
            consensus.selected_receipts.insert(h(5), vec![competitor.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            let baseline = cursor.bytes;
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            if selected_child {
                apply(&manager, &mut consensus, &mut cursor, 4, 3).unwrap();
            } else {
                assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
            }
            assert!(apply(&manager, &mut consensus, &mut cursor, 5, 2).unwrap().is_empty());
            assert!(cursor.retry.is_empty());
            assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
            assert_eq!(cursor.chain.back().unwrap().orders.len(), 2);
            assert!(!manager.has_accepted_transaction(&child.id()));
            assert!(manager.has_accepted_transaction(&competitor.id()));
            let relay = apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            assert_eq!(relay, vec![Arc::new(order), Arc::new(child)]);
            assert_eq!(manager.mempool.read().ready_transaction_count(), 1);
            assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
            assert_eq!(cursor.bytes, baseline);
        }
    }

    #[test]
    fn pending_conflicts_follow_reverse_dependencies_and_stop_at_an_accepted_witness() {
        let (_, _, order, competitor) = fixture();
        let child = cancel(&order);
        let grandchild = cancel(&child);
        let mut witness = order.clone();
        witness.inputs[0].signature_script.push(0);
        witness.finalize();
        assert_eq!(witness.id(), order.id());
        let retry = [&grandchild, &child, &witness, &order]
            .into_iter()
            .map(|tx| Order { tx: Arc::new(tx.clone()), priority: Priority::Low, uncertain: false, descendant: false, passive: false })
            .collect::<VecDeque<_>>();
        let ids = pending_conflicts(&retry, &[(competitor.id(), competitor.outputs.len())], &[competitor]);
        assert_eq!(ids, HashSet::from([order.id(), child.id(), grandchild.id()]));
        assert!(pending_conflicts(&retry, &[(order.id(), order.outputs.len())], &[order]).is_empty());
    }

    #[test]
    fn stale_writer_never_withdraws_a_receipt_even_after_return_to_the_same_tip() {
        struct Replaced<'a> {
            manager: &'a MiningManager,
            tip: BlockHash,
            writer_generation: Option<u64>,
            replacement: &'a Transaction,
        }
        impl ConsensusApi for Replaced<'_> {
            fn palw_exec_mempool_tip_v1(&self) -> io::Result<Publication> {
                assert!(self.manager.mempool.try_read().is_some());
                Ok((4, self.tip))
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                if self.manager.mempool.try_read().is_none() { self.writer_generation } else { Some(4) }
            }
            fn palw_exec_mempool_transactions_v1(
                &self, block: BlockHash, visit: &mut dyn FnMut(&Transaction) -> io::Result<()>,
            ) -> io::Result<()> {
                assert!(self.manager.mempool.try_read().is_some());
                assert_eq!(block, h(4));
                visit(self.replacement)
            }
        }

        let (manager, mut consensus, order, replacement) = fixture();
        let mut cursor = Cursor::default();
        manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        consensus.selected_receipts.insert(h(2), vec![]);
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
        let bytes = cursor.bytes;
        for writer_generation in [None, Some(6)] {
            // Rollback alone, replacement fork, and a straight extension.
            for (target, parent) in [(2, 1), (4, 2), (4, 3)] {
                let probe = Replaced { manager: &manager, tip: h(target), writer_generation, replacement: &replacement };
                let error = manager.reconcile_selected(&probe, &mut cursor, (4, probe.tip), 8, |block| {
                    Ok(Some(Link { block, parent: h(parent), daa: 100 }))
                }).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::WouldBlock);
                cursor.active_or_unknown = true;
                assert!(matches!(manager.suspend_selected(&probe, &mut cursor, Some(4), None), Refresh::Selected(_)));
                assert!(cursor.active_or_unknown);
                assert_eq!(cursor.tip(), Some(h(3)));
                assert_eq!(cursor.bytes, bytes);
                assert!(cursor.retry.is_empty());
                assert!(manager.has_accepted_transaction(&order.id()));
                assert!(!manager.has_accepted_transaction(&replacement.id()));
            }
        }
        consensus.selected_tip = Some((6, h(2)));
        assert!(matches!(manager.suspend_selected(&consensus, &mut cursor, Some(6), None), Refresh::Legacy(6)));
        assert!(!cursor.active_or_unknown);
        assert_eq!(cursor.retry.len(), 1);
        assert!(!manager.has_accepted_transaction(&order.id()));
    }

    #[test]
    fn elapsed_slot_does_not_apply_a_ready_receipt_or_discard_a_retry() {
        use std::time::Instant;
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        consensus.selected_receipts.insert(h(2), vec![order.clone()]);
        consensus.selected_tip = Some((2, h(2)));
        manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        let deadline = Some(Instant::now());
        let result = manager.reconcile_selected_until(
            &consensus, &mut cursor, (2, h(2)), 8, deadline, || Ok(()),
            |block| Ok(Some(Link { block, parent: h(1), daa: 100 })),
        );
        assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(cursor.tip().is_none());
        assert!(!manager.has_accepted_transaction(&order.id()));
        let busy = manager.mempool.read();
        assert!(matches!(manager.receipt_writer(&consensus, 2, deadline), Err(e) if e.kind() == ErrorKind::TimedOut));
        drop(busy);
        assert!(retry_guard(2, deadline)(&consensus).is_err());
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        assert!(manager.has_accepted_transaction(&order.id()));
        // Resume after a rollback with an already queued signed order.
        consensus.selected_tip = Some((3, h(1)));
        assert!(matches!(manager.suspend_selected(&consensus, &mut cursor, Some(3), None), Refresh::Legacy(3)));
        let result = manager.reconcile_selected_until(
            &consensus, &mut cursor, (3, h(1)), 8, deadline, || Ok(()), |_| Ok(None),
        );
        assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(cursor.retry.front().unwrap().tx.id(), order.id());
        assert!(!manager.has_transaction(&order.id(), TransactionQuery::TransactionsOnly));
    }

    #[test]
    fn expiry_after_staging_never_detaches_the_selected_order() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Staged {
            expired: AtomicBool,
            replacement: Transaction,
        }
        impl ConsensusApi for Staged {
            fn palw_exec_mempool_tip_v1(&self) -> io::Result<Publication> { Ok((3, h(3))) }
            fn palw_exec_mempool_transactions_v1(
                &self, block: BlockHash, visit: &mut dyn FnMut(&Transaction) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!(block, h(3));
                visit(&self.replacement)?;
                self.expired.store(true, Ordering::SeqCst);
                Ok(())
            }
        }
        let (manager, mut consensus, order, replacement) = fixture();
        let mut cursor = Cursor::default();
        manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        consensus.selected_receipts.insert(h(2), vec![order.clone()]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        let before = cursor.bytes;
        let staged = Staged { expired: AtomicBool::new(false), replacement };
        let error = manager.reconcile_selected_until(
            &staged, &mut cursor, (3, h(3)), 8, None,
            || if staged.expired.load(Ordering::SeqCst) { Err(ErrorKind::TimedOut.into()) } else { Ok(()) },
            |block| Ok(Some(Link { block, parent: h(1), daa: 100 })),
        ).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert_eq!(cursor.tip(), Some(h(2)));
        assert_eq!(cursor.bytes, before);
        assert!(cursor.retry.is_empty());
        assert!(manager.has_accepted_transaction(&order.id()));
    }

    #[test]
    fn expiry_between_receipts_resumes_at_first_unapplied_cancel() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        consensus.selected_receipts.insert(h(2), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        consensus.selected_receipts.insert(h(3), vec![order.clone()]);
        consensus.selected_receipts.insert(h(4), vec![child.clone()]);
        consensus.selected_tip = Some((4, h(4)));
        let result = manager.reconcile_selected_until(
            &consensus, &mut cursor, (4, h(4)), 8, None,
            || if manager.has_accepted_transaction(&order.id()) { Err(ErrorKind::TimedOut.into()) } else { Ok(()) },
            |block| Ok(Some(Link { block, parent: if block == h(4) { h(3) } else { h(2) }, daa: 100 })),
        );
        assert!(matches!(result, Err(e) if e.kind() == ErrorKind::TimedOut));
        assert_eq!(cursor.tip(), Some(h(3)));
        assert!(!manager.has_accepted_transaction(&child.id()));
        apply(&manager, &mut consensus, &mut cursor, 4, 3).unwrap();
        assert_eq!(cursor.tip(), Some(h(4)));
        assert_eq!(cursor.chain.iter().filter(|e| e.block == h(3)).count(), 1);
        assert!(manager.has_accepted_transaction(&child.id()));
    }

    #[test]
    fn replaying_multiple_receipts_never_relays_a_cancel_mined_on_the_same_suffix() {
        let (manager, mut consensus, order, _) = fixture();
        let mut cursor = Cursor::default();
        let child = cancel(&order);
        consensus.selected_receipts.insert(h(2), vec![]);
        apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
        manager
            .validate_and_insert_transaction(&consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden)
            .unwrap();
        assert!(manager.has_transaction(&child.id(), TransactionQuery::OrphansOnly));
        consensus.selected_receipts.insert(h(3), vec![order]);
        consensus.selected_receipts.insert(h(4), vec![child.clone()]);
        consensus.selected_tip = Some((4, h(4)));
        let relay = manager
            .reconcile_selected(&consensus, &mut cursor, (4, h(4)), 8, |block| {
                Ok(Some(Link { block, parent: if block == h(4) { h(3) } else { h(2) }, daa: 100 }))
            })
            .unwrap();
        assert!(relay.is_empty());
        assert!(manager.has_accepted_transaction(&child.id()));
        assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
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
    fn expired_invalid_batch_cannot_remove_an_order_or_its_cancel() {
        use std::time::{Duration, Instant};
        let (manager, consensus, order, _) = fixture();
        let child = cancel(&order);
        for tx in [&order, &child] {
            manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
        }
        let rejected = || HashMap::from([(order.id(), TxRuleError::PalwModelMarketNotEligible("old slot".into()))]);
        let reader = manager.mempool.read();
        let admissions = reader.order_admissions;
        let deadline = Some(Instant::now() + Duration::from_millis(5));
        let cleanup = || manager.remove_invalid_for_attempt(rejected(), admissions, deadline, PoolView::capture(&consensus));
        assert!(matches!(cleanup(), Err(BlockRuleError::LocalExecTemplateExpired)));
        drop(reader);
        // Reusing the same deadline with a free writer is still too late.
        assert!(matches!(cleanup(), Err(BlockRuleError::LocalExecTemplateExpired)));
        for tx in [&order, &child] {
            assert!(manager.has_transaction(&tx.id(), TransactionQuery::TransactionsOnly));
        }
        manager.remove_invalid_for_attempt(rejected(), admissions, None, PoolView::capture(&consensus)).unwrap();
        for tx in [&order, &child] {
            assert!(!manager.has_transaction(&tx.id(), TransactionQuery::TransactionsOnly));
        }
    }

    // Model a publication change only at the point where the writer
    // becomes available, without sleeping or changing a selected block ID.
    struct WriterChange<'a> {
        manager: &'a MiningManager,
        native: &'a ConsensusMock,
        writer_generation: Option<u64>,
    }

    impl ConsensusApi for WriterChange<'_> {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            if self.manager.mempool.try_read().is_none() { self.writer_generation } else { Some(4) }
        }

        fn palw_market_carrier_refusals_v1(&self, txs: &[Arc<Transaction>]) -> Vec<Option<String>> {
            assert!(self.manager.mempool.try_read().is_some());
            self.native.palw_market_carrier_refusals_v1(txs)
        }

        fn populate_mempool_transactions_in_parallel(
            &self, txs: &mut [MutableTransaction],
        ) -> Vec<kaspa_consensus_core::errors::tx::TxResult<()>> {
            assert!(self.manager.mempool.try_read().is_some());
            self.native.populate_mempool_transactions_in_parallel(txs)
        }
    }

    #[test]
    fn old_view_cannot_delete_an_unchanged_order_or_cancel_during_template_cleanup_or_sweep() {
        let (manager, consensus, order, _) = fixture();
        let child = cancel(&order);
        for row in [&order, &child] {
            manager.validate_and_insert_transaction(&consensus, row.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        }
        let id = order.id();
        consensus.set_palw_market_carrier_refusal(id, Some("previous branch".into()));
        let witness = manager.get_transaction(&id, TransactionQuery::TransactionsOnly).unwrap().tx;
        let sweep = || PalwCarrierSweepV1 { h1: vec![], market: vec![(id, witness.clone())] };
        for writer_generation in [None, Some(6)] {
            let probe = WriterChange { manager: &manager, native: &consensus, writer_generation };
            let rejected = HashMap::from([(id, TxRuleError::PalwModelMarketNotEligible("previous branch".into()))]);
            manager.remove_invalid_block_template_transactions(&probe, rejected).unwrap();
            assert_eq!(manager.evict_palw_refused_carriers(&probe, sweep()), 0);
            assert!(manager.mempool.read().still_pooled(&witness));
            assert!(manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
        }
        let stable = WriterChange { manager: &manager, native: &consensus, writer_generation: Some(4) };
        assert_eq!(manager.evict_palw_refused_carriers(&stable, sweep()), 1);
        assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
    }

    #[test]
    fn a_stale_revalidation_cannot_rebroadcast_or_remove_the_original() {
        let (manager, consensus, order, _) = fixture();
        let id = order.id();
        manager.validate_and_insert_transaction(&consensus, order, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        let replay = |writer_generation| {
            let probe = WriterChange { manager: &manager, native: &consensus, writer_generation };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            manager.revalidate_high_priority_transactions(&probe, tx);
            rx.try_recv().ok()
        };
        assert_eq!(replay(Some(5)), None);
        assert_eq!(replay(Some(4)), Some(vec![id]));
        consensus.set_status(id, Err(TxRuleError::MissingTxOutpoints));
        assert_eq!(replay(None), None);
        assert!(manager.has_transaction(&id, TransactionQuery::All));
        assert_eq!(replay(Some(4)), None);
        assert!(!manager.has_transaction(&id, TransactionQuery::All));
    }

    #[test]
    fn a_changed_first_page_does_not_suppress_an_independent_rebroadcast() {
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Pages<'a> {
            native: &'a ConsensusMock,
            calls: AtomicU64,
            seen: std::sync::Mutex<Vec<TransactionId>>,
        }
        impl ConsensusApi for Pages<'_> {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                Some(self.calls.load(Ordering::SeqCst).min(1))
            }

            fn populate_mempool_transactions_in_parallel(
                &self, rows: &mut [MutableTransaction],
            ) -> Vec<kaspa_consensus_core::errors::tx::TxResult<()>> {
                assert_eq!(rows.len(), 1);
                self.seen.lock().unwrap().push(rows[0].id());
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.native.populate_mempool_transactions_in_parallel(rows)
            }
        }
        let (mut manager, consensus, order, _) = fixture();
        let funding = Transaction::new(
            TX_VERSION, vec![], vec![TransactionOutput::new(501 * SOMPI_PER_KASPA, op_true_script().0)],
            0, SUBNETWORK_ID_NATIVE, 0, vec![],
        );
        let other = create_transaction(&funding, 100_000);
        consensus.add_transaction(funding, 1);
        for row in [order, other] {
            manager.validate_and_insert_transaction(&consensus, row, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        }
        // Force one transaction per page after ordinary admission.
        Arc::make_mut(&mut manager.config).maximum_mass_per_block = 1;
        let probe = Pages { native: &consensus, calls: AtomicU64::new(0), seen: Default::default() };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        manager.revalidate_high_priority_transactions(&probe, tx);
        let ids = probe.seen.into_inner().unwrap();
        assert_eq!(ids.len(), 2);
        assert!(manager.has_transaction(&ids[0], TransactionQuery::TransactionsOnly));
        assert_eq!(rx.try_recv().unwrap(), vec![ids[1]]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn revalidation_tracks_the_actual_parent_witness_across_pool_changes() {
        let (manager, consensus, order, _) = fixture();
        let child = cancel(&order);
        let mut other = order.clone();
        other.inputs[0].signature_script.push(0);
        other.finalize();
        assert_eq!(order.id(), other.id());
        manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        let before = [manager.mempool.read().pooled_witness(&order.id()).cloned()];
        assert!(before[0].is_some());
        assert!(pool_view::same_parents(&manager.mempool.read(), &child, &before));
        manager.mempool.write().remove_transaction(&order.id(), false, TxRemovalReason::Muted, "").unwrap();
        assert!(!pool_view::same_parents(&manager.mempool.read(), &child, &before));
        assert!(pool_view::same_parents(&manager.mempool.read(), &child, &[None]));
        manager.validate_and_insert_transaction(&consensus, other, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap();
        assert!(!pool_view::same_parents(&manager.mempool.read(), &child, &before));
        assert!(!pool_view::same_parents(&manager.mempool.read(), &child, &[None]));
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
        manager.remove_invalid_for_attempt(stale, snapshot, None, PoolView::capture(&consensus)).unwrap();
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
    fn readmission_rechecks_the_publication_after_validation_and_under_the_pool_writer() {
        use kaspa_consensus_core::{errors::tx::TxResult, mass::{ContextualMasses, NonContextualMasses}};
        use std::sync::atomic::{AtomicBool, Ordering};

        // Move at exact points in the ordinary admission path without a
        // scheduler race. A post-insertion check alone leaves a stale order
        // in the pool even if the receipt cursor itself has not advanced.
        struct Probe<'a> {
            manager: &'a MiningManager,
            native: &'a ConsensusMock,
            validated: AtomicBool,
            pin_only: bool,
        }
        impl Probe<'_> {
            fn publication(&self) -> Publication {
                let mut view = self.native.selected_tip.unwrap();
                if !self.pin_only && self.validated.load(Ordering::SeqCst) {
                    view.0 += 1;
                }
                view
            }
        }
        impl ConsensusApi for Probe<'_> {
            fn palw_exec_mempool_tip_v1(&self) -> io::Result<Publication> {
                assert!(self.manager.mempool.try_read().is_some(), "full publication read under pool writer");
                Ok(self.publication())
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                if self.pin_only && self.validated.load(Ordering::SeqCst) && self.manager.mempool.try_read().is_none() {
                    return None;
                }
                Some(self.publication().0)
            }
            fn get_virtual_daa_score(&self) -> u64 { self.native.get_virtual_daa_score() }
            fn get_sink_blue_score(&self) -> u64 { self.native.get_sink_blue_score() }
            fn calculate_transaction_non_contextual_masses(&self, tx: &Transaction) -> NonContextualMasses {
                self.native.calculate_transaction_non_contextual_masses(tx)
            }
            fn calculate_transaction_contextual_masses(&self, tx: &MutableTransaction) -> Option<ContextualMasses> {
                self.native.calculate_transaction_contextual_masses(tx)
            }
            fn validate_mempool_transaction(&self, tx: &mut MutableTransaction, args: &TransactionValidationArgs) -> TxResult<()> {
                self.native.validate_mempool_transaction(tx, args)?;
                self.validated.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        use kaspa_consensus_core::palw_state_v2::moe3_order::{Order as MarketOrder, Side};
        for pin_only in [false, true] {
            let (manager, mut consensus, mut order, _) = fixture();
            let side = if pin_only {
                Side::Transfer { recipient: h(14), atoms: 100, nonce: 1 }
            } else {
                Side::Cancel { period: 1, target: h(15), nonce: 2 }
            };
            order.payload = MarketOrder { genesis: h(11), model: h(12), bond: None, deadline: 1000, side }.payload();
            order.finalize();
            let mut cursor = Cursor::default();
            manager.validate_and_insert_transaction(&consensus, order.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                .unwrap();
            consensus.selected_receipts.insert(h(2), vec![]);
            consensus.selected_receipts.insert(h(3), vec![order.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            let baseline = cursor.bytes;
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            consensus.selected_tip = Some((4, h(2)));
            let probe = Probe { manager: &manager, native: &consensus, validated: AtomicBool::new(false), pin_only };
            let pending = manager.reconcile_selected(&probe, &mut cursor, (4, h(2)), 8, |_| unreachable!());
            assert_eq!(pending.unwrap_err().kind(), ErrorKind::WouldBlock);
            assert!(probe.validated.load(Ordering::SeqCst));
            assert_eq!(manager.transaction_count(TransactionQuery::All), 0);
            assert_eq!(cursor.retry.len(), 1);
            assert_eq!(cursor.retry[0].tx.as_ref(), &order);
            assert_eq!(cursor.bytes, baseline + order_size(&order));

            consensus.selected_tip = Some((5, h(2)));
            let relay = manager.reconcile_selected(&consensus, &mut cursor, (5, h(2)), 8, |_| unreachable!()).unwrap();
            assert_eq!(relay, vec![Arc::new(order)]);
            assert!(cursor.retry.is_empty());
            assert_eq!(cursor.bytes, baseline);
            assert!(manager.reconcile_selected(&consensus, &mut cursor, (5, h(2)), 8, |_| unreachable!()).unwrap().is_empty());
        }
    }

    #[test]
    fn readmission_rechecks_parent_sources_without_stalling_an_independent_order() {
        use kaspa_consensus_core::{errors::tx::TxResult, mass::{ContextualMasses, NonContextualMasses}};

        // Change only the pool while the detached cancel is outside its
        // read lock. The selected generation and SecurityParent stay fixed.
        struct Probe<'a> {
            manager: &'a MiningManager,
            native: &'a ConsensusMock,
            parent: &'a Transaction,
            child: TransactionId,
            before: bool,
            after: bool,
        }
        impl ConsensusApi for Probe<'_> {
            fn palw_exec_mempool_tip_v1(&self) -> io::Result<Publication> { self.native.palw_exec_mempool_tip_v1() }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { self.native.palw_producer_read_generation_v1() }
            fn get_virtual_daa_score(&self) -> u64 { self.native.get_virtual_daa_score() }
            fn get_sink_blue_score(&self) -> u64 { self.native.get_sink_blue_score() }
            fn calculate_transaction_non_contextual_masses(&self, tx: &Transaction) -> NonContextualMasses {
                self.native.calculate_transaction_non_contextual_masses(tx)
            }
            fn calculate_transaction_contextual_masses(&self, tx: &MutableTransaction) -> Option<ContextualMasses> {
                self.native.calculate_transaction_contextual_masses(tx)
            }
            fn validate_mempool_transaction(&self, tx: &mut MutableTransaction, args: &TransactionValidationArgs) -> TxResult<()> {
                let verdict = self.native.validate_mempool_transaction(tx, args);
                if tx.id() == self.child {
                    assert_eq!(verdict.is_ok(), self.before);
                    if self.before {
                        self.manager.mempool.try_write().unwrap()
                            .remove_transaction(&self.parent.id(), false, TxRemovalReason::Muted, "").unwrap();
                    }
                    if self.after {
                        let mut replacement = self.parent.clone();
                        replacement.inputs[0].signature_script.push(0);
                        replacement.finalize();
                        assert_eq!(replacement.id(), self.parent.id());
                        self.manager.validate_and_insert_transaction(
                            self.native, replacement, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden,
                        ).unwrap();
                    }
                }
                verdict
            }
        }

        for (before, after) in [(true, false), (true, true), (false, true)] {
            let (manager, mut consensus, order, competitor) = fixture();
            let child = cancel(&order);
            let funding = Transaction::new(
                TX_VERSION, vec![], vec![TransactionOutput::new(300 * SOMPI_PER_KASPA, op_true_script().0)],
                0, SUBNETWORK_ID_NATIVE, 0, vec![],
            );
            let mut other = create_transaction(&funding, 100_000);
            other.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
            other.payload = TAG.to_vec();
            other.finalize();
            consensus.add_transaction(funding, 1);
            for tx in [&order, &child, &other] {
                manager.validate_and_insert_transaction(&consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                    .unwrap();
            }
            let mut cursor = Cursor::default();
            consensus.selected_receipts.insert(h(2), vec![]);
            consensus.selected_receipts.insert(h(3), vec![competitor, other.clone()]);
            apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap();
            let baseline = cursor.bytes;
            apply(&manager, &mut consensus, &mut cursor, 3, 2).unwrap();
            for tx in [&child, &other] {
                consensus.set_status(
                    tx.id(),
                    Err(TxRuleError::LocalNativeStateContextUnavailable(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    )),
                );
            }
            assert_eq!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap(), vec![Arc::new(order.clone())]);
            assert_eq!(cursor.retry.len(), 2);
            assert_eq!(cursor.retry[0].tx.id(), child.id());
            consensus.set_status(child.id(), Ok(()));
            consensus.set_status(other.id(), Ok(()));
            if !before {
                manager.mempool.write().remove_transaction(&order.id(), false, TxRemovalReason::Muted, "").unwrap();
            }
            let probe = Probe { manager: &manager, native: &consensus, parent: &order, child: child.id(), before, after };
            let relay = manager.reconcile_selected(&probe, &mut cursor, (2, h(2)), 8, |_| unreachable!()).unwrap();
            assert_eq!(relay, vec![Arc::new(other)]);
            assert_eq!(cursor.retry.len(), 1);
            assert_eq!(cursor.retry[0].tx.as_ref(), &child);
            assert_eq!(cursor.bytes, baseline + order_size(&child));
            assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
            if !after {
                manager.validate_and_insert_transaction(&consensus, order, Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden)
                    .unwrap();
            }
            assert_eq!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap(), vec![Arc::new(child)]);
            assert!(cursor.retry.is_empty());
            assert_eq!(cursor.bytes, baseline);
            assert!(apply(&manager, &mut consensus, &mut cursor, 2, 1).unwrap().is_empty());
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
        cursor.suspend(&mut manager.mempool.write(), manager.config.mempool_size_limit).unwrap();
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
        manager.remove_invalid_block_template_transactions(&consensus, HashMap::from([(order.id(), TxRuleError::MissingTxOutpoints)])).unwrap();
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
        manager.remove_invalid_block_template_transactions(&consensus, HashMap::from([(order.id(), TxRuleError::MissingTxOutpoints)])).unwrap();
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
