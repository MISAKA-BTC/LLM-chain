//! Local, nonblocking limits on unverified mempool submissions. They do
//! not participate in block validation. No queue lock spans a wait or a
//! mempool operation. A permit follows the row into the blocking worker
//! and, when inputs are missing, remains with the orphan until promotion
//! or eviction. Reconnecting from another port does not buy a fresh quota.
use super::{MiningManager, MiningManagerError, MiningManagerProxy, MiningManagerResult, Transaction, TransactionId};
use kaspa_consensus_core::{
    config::params::Params,
    pq_accounts::auth_limits::{self, TX_MAX},
    subnets::SUBNETWORK_ID_NATIVE,
};
use parking_lot::Mutex;
use std::{collections::HashMap, net::IpAddr, sync::Arc};

// RPC and submissions without a transport identity share one local bucket.
// P2P keys come from the socket, never a claimed identity or the fee payer.
type Peer = Option<IpAddr>;
const PEER: Load = Load { rows: 64, units: 512 };
const GLOBAL: Load = Load { rows: 1024, units: 8192 };
const BUSY: &str = "local unverified transaction queue full; retry after validation";

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Load {
    rows: u64,
    units: u64,
}
impl Load {
    fn admits(self, units: u64, limit: Self) -> bool {
        self.rows < limit.rows && units <= limit.units - self.units
    }
    fn add(&mut self, units: u64) {
        self.rows += 1;
        self.units += units;
    }
    fn remove(&mut self, units: u64) {
        self.rows -= 1;
        self.units -= units;
    }
}

#[derive(Default)]
struct Balances {
    total: Load,
    by_peer: HashMap<Peer, Load>,
}

impl Balances {
    fn reserve(&mut self, peer: Peer, units: u64, per_peer: Load, global: Load) -> MiningManagerResult<()> {
        if !self.total.admits(units, global) || !self.by_peer.get(&peer).copied().unwrap_or_default().admits(units, per_peer) {
            return Err(MiningManagerError::LocalSubmissionWithheld(BUSY.into()));
        }
        self.by_peer.entry(peer).or_default().add(units);
        self.total.add(units);
        Ok(())
    }
    fn release(&mut self, peer: Peer, units: u64) {
        self.total.remove(units);
        let used = self.by_peer.get_mut(&peer).expect("live permit owns its peer entry");
        used.remove(units);
        if used.rows == 0 {
            self.by_peer.remove(&peer);
        }
    }
}

#[derive(Default)]
pub(super) struct Queue {
    all: Balances,
    orphans: Balances,
}

/// Opaque and deliberately not Clone. In particular, cancelling the
/// submitting future does not release a worker that is already running.
#[must_use]
pub struct Permit {
    queue: Arc<Mutex<Queue>>,
    peer: Peer,
    units: u64,
    orphan: bool,
}

impl Permit {
    fn acquire(queue: &Arc<Mutex<Queue>>, peer: Peer, units: u64) -> MiningManagerResult<Self> {
        let peer = peer.map(|address| address.to_canonical());
        queue.lock().all.reserve(peer, units, PEER, GLOBAL)?;
        Ok(Self { queue: queue.clone(), peer, units, orphan: false })
    }

    // A queue entirely pinned by missing parents could never process
    // those same parents. Leave room for one maximum-size source.
    pub(super) fn keep_orphan(&mut self) -> MiningManagerResult<()> {
        if self.orphan {
            return Ok(());
        }
        let spare_parent = |limit: Load| Load { rows: limit.rows - 1, units: limit.units - TX_MAX.units };
        self.queue.lock().orphans.reserve(self.peer, self.units, spare_parent(PEER), spare_parent(GLOBAL))?;
        self.orphan = true;
        Ok(())
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut book = self.queue.lock();
        book.all.release(self.peer, self.units);
        if self.orphan {
            book.orphans.release(self.peer, self.units);
        }
    }
}

fn native_units(tx: &Transaction) -> u64 {
    // State-dependent reopens cannot be known at ingress. Budget the
    // whole per-tx ceiling for such rows, not just their carrier inputs.
    if tx.subnetwork_id == SUBNETWORK_ID_NATIVE {
        auth_limits::native_static(tx).map_or(TX_MAX.units, |usage| usage.units)
    } else {
        TX_MAX.units
    }
}

pub struct Batch {
    queue: Option<Arc<Mutex<Queue>>>,
    peer: Peer,
    pub(super) transactions: Vec<Transaction>,
    pub(super) permits: HashMap<TransactionId, Permit>,
}

impl Batch {
    pub fn len(&self) -> usize {
        self.transactions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
    }

    /// A refusal holds neither the transaction nor a negative entry.
    pub fn push(&mut self, tx: Transaction) -> bool {
        if let Some(queue) = &self.queue {
            let std::collections::hash_map::Entry::Vacant(row) = self.permits.entry(tx.id()) else { return false };
            let Ok(permit) = Permit::acquire(queue, self.peer, native_units(&tx)) else { return false };
            row.insert(permit);
        }
        self.transactions.push(tx);
        true
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Transaction) -> bool) {
        self.transactions.retain(|tx| {
            if keep(tx) {
                return true;
            }
            self.permits.remove(&tx.id());
            false
        });
    }

    pub(super) fn belongs_to(&self, manager: &MiningManager) -> bool {
        match (manager.pending.get(), &self.queue) {
            (None, None) => true,
            (Some(current), Some(saved)) => Arc::ptr_eq(current, saved),
            _ => false,
        }
    }
}

impl MiningManager {
    pub(super) fn pending_batch(&self, peer: Peer) -> Batch {
        Batch { queue: self.pending.get().cloned(), peer, transactions: Vec::new(), permits: HashMap::new() }
    }

    pub(super) fn pending_native(&self, tx: &Transaction) -> MiningManagerResult<Option<Permit>> {
        self.pending.get().map(|q| Permit::acquire(q, None, native_units(tx))).transpose()
    }

    pub(super) fn pending_rows(&self, rows: Vec<Transaction>) -> Batch {
        let mut batch = self.pending_batch(None);
        if batch.queue.is_none() {
            batch.transactions = rows;
        } else {
            for tx in rows {
                batch.push(tx);
            }
        }
        batch
    }
}

impl MiningManagerProxy {
    /// This is local admission only. Track from startup for the approved
    /// network, including orphans which may survive the scheduled cut.
    /// Never reset the queue on a reorg or consensus instance replacement.
    pub fn observe_auth_queue(&self, params: &Params) {
        if !matches!(auth_limits::scheduled(params), Ok(None)) {
            self.inner.pending.get_or_init(Default::default);
        }
    }

    pub fn pending_peer_batch(&self, peer: IpAddr) -> Batch {
        self.inner.pending_batch(Some(peer))
    }

    #[cfg(feature = "evm")]
    pub fn pending_evm(&self, peer: Peer, raw: &[u8]) -> Result<Option<Permit>, crate::evm_mempool::EvmMempoolError> {
        let Some(queue) = self.inner.pending.get() else { return Ok(None) };
        let units = auth_limits::waiting_evm_units(raw).unwrap_or(TX_MAX.units);
        Permit::acquire(queue, peer, units).map(Some).map_err(|_| crate::evm_mempool::EvmMempoolError::StateUnavailable(BUSY.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(i: u8) -> IpAddr {
        Ipv4Addr::new(192, 0, 2, i).into()
    }

    #[test]
    fn mapped_reconnect_and_local_retries_share_the_original_pending_balance() {
        let queue = Arc::new(Mutex::new(Queue::default()));
        let mapped = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        let mut holds: Vec<_> = (0..4).map(|_| Permit::acquire(&queue, Some(ip(1)), 128).unwrap()).collect();
        assert!(matches!(Permit::acquire(&queue, Some(mapped), 1), Err(MiningManagerError::LocalSubmissionWithheld(_))));
        let other = Permit::acquire(&queue, Some(ip(2)), 1).unwrap();
        drop(holds.pop());
        let retry = Permit::acquire(&queue, Some(mapped), 128).unwrap();
        drop((retry, other, holds));
        assert!(queue.lock().all.by_peer.is_empty());
        assert_eq!(queue.lock().all.total, Load::default());
    }

    #[test]
    fn blocked_parent_keeps_its_origin_until_recheck_and_leaves_room_for_parent() {
        use super::super::{MiningCounters, Orphan, Priority, RbfPolicy, TransactionQuery};
        use crate::testutils::consensus_mock::ConsensusMock;
        use kaspa_consensus_core::{
            constants::{SOMPI_PER_KASPA, TX_VERSION},
            tx::TransactionOutput,
        };
        use kaspa_txscript::test_helpers::{create_transaction, op_true_script};
        let consensus = ConsensusMock::new();
        let manager = MiningManager::new(1_000, false, 500_000, None, Arc::new(MiningCounters::default()));
        let queue = manager.pending.get_or_init(Default::default);
        let funding = Transaction::new(
            TX_VERSION,
            vec![],
            vec![TransactionOutput::new(500 * SOMPI_PER_KASPA, op_true_script().0)],
            0,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let parent = create_transaction(&funding, 100_000);
        let child = create_transaction(&parent, 100_000);
        consensus.add_transaction(funding, 1);
        let mut first = manager.pending_batch(Some(ip(1)));
        assert!(first.push(child.clone()));
        let _ = manager.validate_pending_batch(&consensus, first, Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden);
        assert!(manager.get_transaction(&child.id(), TransactionQuery::OrphansOnly).is_some());
        assert_eq!(queue.lock().orphans.by_peer[&Some(ip(1))].rows, 1);
        let mut next = manager.pending_batch(Some(ip(1)));
        assert!(next.push(parent));
        let _ = manager.validate_pending_batch(&consensus, next, Priority::Low, Orphan::Allowed, RbfPolicy::Forbidden);
        assert!(manager.get_transaction(&child.id(), TransactionQuery::TransactionsOnly).is_some());
        assert!(queue.lock().orphans.by_peer.is_empty());
        assert_eq!(queue.lock().all.total, Load::default());
    }

    #[cfg(feature = "evm")]
    #[test]
    fn each_pending_f003_duplicate_keeps_its_own_units_until_worker_completion() {
        use super::super::MiningCounters;
        use kaspa_consensus_core::evm::F003_VERIFY_GAS;
        let manager = Arc::new(MiningManager::new(1_000, false, 500_000, None, Arc::new(MiningCounters::default())));
        let queue = manager.pending.get_or_init(Default::default);
        let proxy = MiningManagerProxy::new(manager.clone());
        let wire = |gas: u64| {
            let mut raw = b"LMC-EVM2".to_vec();
            raw.resize(208, 0); // through signed expiry
            raw.push(1);
            raw.extend([0; 20 + 32]);
            raw.extend(gas.to_be_bytes());
            raw.resize(raw.len() + 32 + 4 + 897 + 666, 0);
            raw
        };
        let wide = wire(F003_VERIFY_GAS);
        let light = wire(F003_VERIFY_GAS - 1);
        assert_eq!(auth_limits::waiting_evm_units(&wide).unwrap(), TX_MAX.units);
        assert_eq!(auth_limits::waiting_evm_units(&light).unwrap(), 1);
        let peer = Some(ip(1));
        let mut held: Vec<_> = (0..4).map(|_| proxy.pending_evm(peer, &wide).unwrap().unwrap()).collect();
        assert_eq!(queue.lock().all.total, Load { rows: 4, units: PEER.units });
        assert!(proxy.pending_evm(peer, &light).is_err());
        drop(held.pop());
        let one = proxy.pending_evm(peer, &light).unwrap().unwrap();
        assert_eq!(queue.lock().all.total, Load { rows: 4, units: 3 * TX_MAX.units + 1 });
        assert!(proxy.pending_evm(peer, &wide).is_err());
        drop((one, held));
        assert_eq!(queue.lock().all.total, Load::default());
    }

    #[cfg(feature = "evm")]
    #[test]
    fn evm_and_relay_wait_on_the_same_source_and_release_cancelled_rows() {
        use super::super::MiningCounters;
        use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
        let manager = Arc::new(MiningManager::new(1_000, false, 500_000, None, Arc::new(MiningCounters::default())));
        let queue = manager.pending.get_or_init(Default::default);
        let proxy = MiningManagerProxy::new(manager.clone());
        let mut held = proxy.pending_peer_batch(ip(1));
        for i in 0u8..4 {
            assert!(held.push(Transaction::new(0, vec![], vec![], u64::from(i), SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![i])));
        }
        assert!(matches!(proxy.pending_evm(Some(ip(1)), &[]), Err(crate::evm_mempool::EvmMempoolError::StateUnavailable(_))));
        held.retain(|tx| tx.payload[0] != 2);
        let evm = proxy.pending_evm(Some(ip(1)), &[]).unwrap();
        assert_eq!(queue.lock().all.total.units, PEER.units);
        drop(held);
        assert_eq!(queue.lock().all.total.units, TX_MAX.units);
        drop(evm);
        assert!(queue.lock().all.by_peer.is_empty());
    }

    #[test]
    fn orphan_pressure_cannot_permanently_occupy_the_parent_slot() {
        let queue = Arc::new(Mutex::new(Queue::default()));
        let mut pins = Vec::new();
        for _ in 0..3 {
            let mut lease = Permit::acquire(&queue, None, TX_MAX.units).unwrap();
            lease.keep_orphan().unwrap();
            lease.keep_orphan().unwrap();
            pins.push(lease);
        }
        let mut full = Permit::acquire(&queue, None, TX_MAX.units).unwrap();
        assert!(full.keep_orphan().is_err());
        drop(full);
        let parent = Permit::acquire(&queue, None, TX_MAX.units).unwrap();
        drop((parent, pins));
        assert_eq!(queue.lock().all.total, Load::default());
        assert_eq!(queue.lock().orphans.total, Load::default());
    }

    #[test]
    fn per_source_and_global_counts_and_work_are_independent_and_inclusive() {
        for (rows, units) in [(64, 1), (4, 128)] {
            let queue = Arc::new(Mutex::new(Queue::default()));
            let mut leases = Vec::new();
            for i in 1..=16 {
                for _ in 0..rows {
                    leases.push(Permit::acquire(&queue, Some(ip(i)), units).unwrap());
                }
                assert!(Permit::acquire(&queue, Some(ip(i)), 1).is_err());
            }
            assert!(Permit::acquire(&queue, None, 1).is_err());
            drop(leases.pop());
            leases.push(Permit::acquire(&queue, None, units).unwrap());
            drop(leases);
            assert_eq!(queue.lock().all.total, Load::default());
        }
    }
}
