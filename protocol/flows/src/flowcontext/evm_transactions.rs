//! kaspa-pq EVM Lane v0.4 (§14.2): pending-EVM-tx inv spread.
//!
//! Mirrors [`super::transactions::TransactionsSpread`] but is deliberately
//! LOWER priority than UTXO tx gossip (§14.2 network rules): its own queue
//! (no shared budget with UTXO invs), a 4x longer batching interval, and a
//! receiver-side overflow policy of Drop (see `IncomingRouteOverflowPolicy`),
//! so EVM gossip sheds under pressure instead of competing with UTXO traffic.
//!
//! Invs are only sent to peers that negotiated protocol ≥ 101: older peers
//! have no route for the EVM message types and routing an unknown type
//! disconnects them.

use super::process_queue::ProcessQueue;
use crate::flow_context::PROTOCOL_VERSION_EVM_RELAY;
use kaspa_consensus_core::api::ConsensusApi;
use kaspa_consensusmanager::{ConsensusManager, ConsensusProxy};
use kaspa_core::debug;
use kaspa_hashes::EvmH256;
use kaspa_mining::evm_mempool::EVM_MEMPOOL_MAX_TXS;
use kaspa_p2p_lib::{
    Hub, make_message,
    pb::{InvEvmTransactionsMessage, kaspad_message::Payload},
};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Weak;
use std::time::Duration;
use tokio::{sync::Notify, time::Instant};

/// §14.2 low-priority cadence: EVM invs batch 4x longer than UTXO tx invs (500ms).
const BROADCAST_INTERVAL: Duration = Duration::from_millis(2000);
/// Cap on hashes per EVM tx inv message. The EVM mempool holds at most 4096
/// txs, so one inv message can always announce a meaningful pool fraction.
pub(crate) const MAX_INV_PER_EVM_TX_INV_MSG: usize = 512;

/// One consumer owned by the P2P service. Notify stores a wakeup, not work.
/// Neither the publisher nor a peer submitting a hash waits on ledger or hub I/O.
pub struct EvmTransactionsSpread {
    pending: Mutex<Pending>,
    changed: Notify,
}

struct Pending {
    hashes: ProcessQueue<EvmH256>,
    deadline: Instant,
    retry: bool,
}

impl Pending {
    fn new(now: Instant) -> Self {
        Self { hashes: ProcessQueue::new(), deadline: now + BROADCAST_INTERVAL, retry: false }
    }

    fn enqueue(&mut self, incoming: impl IntoIterator<Item = EvmH256>) {
        // Shed excess hints only. The periodic inventory comes from the actual
        // mempool. At most one more pool-sized batch is in flight.
        for hash in incoming {
            if self.hashes.len() == EVM_MEMPOOL_MAX_TXS {
                break;
            }
            self.hashes.enqueue_chunk([hash]);
        }
    }

    fn due(&self, now: Instant) -> Option<Instant> {
        if self.hashes.is_empty() {
            None
        } else if !self.retry && self.hashes.len() >= MAX_INV_PER_EVM_TX_INV_MSG {
            Some(now)
        } else {
            Some(self.deadline)
        }
    }

    fn take(&mut self, now: Instant) -> Vec<EvmH256> {
        std::mem::replace(self, Self::new(now)).hashes.into_iter().collect()
    }

    fn defer(&mut self, batch: Vec<EvmH256>, now: Instant) {
        // Preserve arrivals during the read (including a replacement). Even
        // a full batch must back off when the selected view is unavailable.
        self.enqueue(batch);
        self.retry = true;
        self.deadline = now + BROADCAST_INTERVAL;
    }
}

impl EvmTransactionsSpread {
    pub fn new() -> Self {
        Self { pending: Mutex::new(Pending::new(Instant::now())), changed: Notify::new() }
    }

    pub(crate) fn enqueue(&self, incoming: impl IntoIterator<Item = EvmH256>) {
        let mut pending = self.pending.lock();
        let before = pending.hashes.len();
        pending.enqueue(incoming);
        if (before == 0 && !pending.hashes.is_empty())
            || (before < MAX_INV_PER_EVM_TX_INV_MSG && pending.hashes.len() >= MAX_INV_PER_EVM_TX_INV_MSG)
        {
            self.changed.notify_one();
        }
    }

    pub(crate) async fn next_batch(&self) -> EvmBatch {
        loop {
            let changed = self.changed.notified();
            let deadline = {
                let mut pending = self.pending.lock();
                let now = Instant::now();
                match pending.due(now) {
                    Some(at) if at <= now => return EvmBatch { hashes: pending.take(now) },
                    other => other,
                }
            };
            if let Some(at) = deadline {
                tokio::select! {
                    _ = changed => {},
                    _ = tokio::time::sleep_until(at) => {},
                }
            } else {
                changed.await;
            }
        }
    }

    pub(crate) fn defer(&self, batch: EvmBatch) {
        self.pending.lock().defer(batch.hashes, Instant::now());
    }
}

pub(crate) struct EvmBatch {
    hashes: Vec<EvmH256>,
}

fn retain_selected(hashes: &mut Vec<EvmH256>, current: Vec<EvmH256>) {
    let allowed: HashSet<_> = current.into_iter().collect();
    hashes.retain(|id| allowed.contains(id));
}

/// Bind a selected read to its instance, not just its publication counter:
/// two databases can publish the same number. Never retain the read session
/// across fanout, peer lookup or a retry.
pub(crate) struct EvmRelayView {
    api: Weak<dyn ConsensusApi>,
    generation: Option<u64>,
}

impl EvmRelayView {
    pub(crate) fn capture(session: &ConsensusProxy) -> Self {
        Self {
            api: session.weak_consensus_api_v1(),
            generation: session.with_consensus_api_v1(|api| api.palw_producer_read_generation_v1()),
        }
    }

    /// One non-waiting queue admission is the publication point. Messages
    /// already accepted by the transport before a swap cannot be recalled.
    pub(crate) fn try_publish<T>(&self, manager: &ConsensusManager, enqueue: impl FnOnce() -> T) -> Option<T> {
        let generation = self.generation?;
        let api = self.api.upgrade()?;
        // If refused, release any transport reservations after leaving the guard.
        let mut pending = Some(enqueue);
        manager.try_with_current_consensus_v1(api.as_ref(), || {
            if api.palw_producer_read_generation_v1() != Some(generation) {
                return None;
            }
            pending.take().map(|send| send())
        })?
    }
}

impl EvmBatch {
    pub(crate) fn send(
        mut self,
        hub: &Hub,
        manager: &ConsensusManager,
        selected: Option<(EvmRelayView, Vec<EvmH256>)>,
    ) -> Result<(), Self> {
        let view = selected.map(|(view, current)| {
            retain_selected(&mut self.hashes, current);
            view
        });
        for chunk in self.hashes.chunks(MAX_INV_PER_EVM_TX_INV_MSG) {
            let hashes = chunk.iter().map(|h| h.as_bytes().to_vec()).collect::<Vec<_>>();
            debug!("EVM transaction propagation: broadcasting {} transactions", hashes.len());
            let msg = make_message!(Payload::InvEvmTransactions, InvEvmTransactionsMessage { hashes });
            for router in hub.routers_with_min_version(PROTOCOL_VERSION_EVM_RELAY) {
                let Ok(enqueue) = router.prepare_enqueue(msg.clone()) else { continue };
                // Congestion remains best effort. On a swap, stop the fanout
                // and reselect these hints after the existing retry delay.
                if let Some(view) = &view {
                    if view.try_publish(manager, enqueue).is_none() {
                        return Err(self);
                    }
                } else {
                    enqueue();
                }
            }
        }
        Ok(())
    }
}

#[test]
fn delayed_batch_preserves_live_order_without_reviving_replaced_hashes() {
    let h = |byte| EvmH256::from_bytes([byte; 32]);
    let mut batch = vec![h(3), h(2), h(1)];
    retain_selected(&mut batch, vec![h(1), h(3), h(4)]);
    assert_eq!(batch, [h(3), h(1)]);
    retain_selected(&mut batch, Vec::new());
    assert!(batch.is_empty());
}

#[cfg(test)]
mod scheduling {
    use super::*;

    fn id(n: usize) -> EvmH256 {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
        EvmH256::from_bytes(bytes)
    }

    #[test]
    fn sparse_tail_keeps_its_deadline_and_only_unique_ids_advance_a_full_batch() {
        let start = Instant::now();
        let mut queue = Pending::new(start);
        assert_eq!(queue.due(start), None);
        queue.enqueue((0..511).map(id));
        queue.enqueue([id(0)]);
        let before = start + BROADCAST_INTERVAL - Duration::from_millis(1);
        assert_eq!(queue.due(before), Some(start + BROADCAST_INTERVAL));
        queue.enqueue([id(511)]);
        assert_eq!(queue.due(before), Some(before));
        assert_eq!(queue.take(before).len(), 512);
        queue.enqueue([id(512)]);
        assert_eq!(queue.due(before), Some(before + BROADCAST_INTERVAL));
    }

    #[test]
    fn failed_selected_read_preserves_arrivals_and_backs_off_at_capacity() {
        let start = Instant::now();
        let mut queue = Pending::new(start);
        queue.enqueue((0..512).map(id));
        let batch = queue.take(start);
        queue.enqueue([id(512), id(12)]);
        let failed = start + Duration::from_secs(4);
        queue.defer(batch, failed);
        assert_eq!(queue.due(failed), Some(failed + BROADCAST_INTERVAL));
        queue.enqueue((512..=EVM_MEMPOOL_MAX_TXS).map(id));
        assert_eq!(queue.due(failed), Some(failed + BROADCAST_INTERVAL));
        let batch = queue.take(failed + BROADCAST_INTERVAL);
        assert_eq!(batch.len(), EVM_MEMPOOL_MAX_TXS);
        assert_eq!(batch[..3], [id(512), id(12), id(0)]);
        assert!(!batch.contains(&id(EVM_MEMPOOL_MAX_TXS)));
        assert_eq!(queue.due(failed + BROADCAST_INTERVAL), None);
    }

    #[tokio::test]
    async fn idle_consumer_wakes_without_a_block_and_leaves_later_arrivals_queued() {
        let spread = EvmTransactionsSpread::new();
        let batch = spread.next_batch();
        tokio::pin!(batch);
        assert!(futures::poll!(&mut batch).is_pending());
        spread.enqueue((0..512).map(id));
        let std::task::Poll::Ready(first) = futures::poll!(&mut batch) else { panic!("full inventory still waiting") };
        spread.enqueue([id(0), id(513)]);
        assert_eq!(first.hashes.len(), 512);
        assert_eq!(spread.pending.lock().take(Instant::now()), [id(0), id(513)]);
    }
}
