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
use std::collections::HashSet;
use kaspa_core::debug;
use kaspa_hashes::EvmH256;
use kaspa_p2p_lib::{
    Hub, make_message,
    pb::{InvEvmTransactionsMessage, kaspad_message::Payload},
};
use std::time::{Duration, Instant};

/// §14.2 low-priority cadence: EVM invs batch 4x longer than UTXO tx invs (500ms).
const BROADCAST_INTERVAL: Duration = Duration::from_millis(2000);
/// Cap on hashes per EVM tx inv message. The EVM mempool holds at most 4096
/// txs, so one inv message can always announce a meaningful pool fraction.
pub(crate) const MAX_INV_PER_EVM_TX_INV_MSG: usize = 512;

pub struct EvmTransactionsSpread {
    hub: Hub,
    tx_hashes: ProcessQueue<EvmH256>,
    last_broadcast_time: Instant,
}

impl EvmTransactionsSpread {
    pub fn new(hub: Hub) -> Self {
        Self { hub, tx_hashes: ProcessQueue::new(), last_broadcast_time: Instant::now() }
    }

    /// Release the queue lock before consulting the selected ledger or the network.
    /// A periodic reannouncement will retry retained entries if the read is interrupted.
    pub(crate) fn take_due(&mut self, incoming: impl IntoIterator<Item = EvmH256>) -> Option<EvmBatch> {
        self.tx_hashes.enqueue_chunk(incoming);
        let now = Instant::now();
        if self.tx_hashes.is_empty()
            || (now < self.last_broadcast_time + BROADCAST_INTERVAL && self.tx_hashes.len() < MAX_INV_PER_EVM_TX_INV_MSG)
        {
            return None;
        }
        self.last_broadcast_time = now;
        let hashes = std::mem::replace(&mut self.tx_hashes, ProcessQueue::new()).into_iter().collect();
        Some(EvmBatch { hub: self.hub.clone(), hashes })
    }
}

pub(crate) struct EvmBatch {
    hub: Hub,
    hashes: Vec<EvmH256>,
}

fn retain_selected(hashes: &mut Vec<EvmH256>, current: Vec<EvmH256>) {
    let allowed: HashSet<_> = current.into_iter().collect();
    hashes.retain(|id| allowed.contains(id));
}

impl EvmBatch {
    pub(crate) async fn send(mut self, selected: Option<Vec<EvmH256>>) {
        if let Some(current) = selected {
            retain_selected(&mut self.hashes, current);
        }
        for chunk in self.hashes.chunks(MAX_INV_PER_EVM_TX_INV_MSG) {
            let hashes = chunk.iter().map(|h| h.as_bytes().to_vec()).collect::<Vec<_>>();
            debug!("EVM transaction propagation: broadcasting {} transactions", hashes.len());
            let msg = make_message!(Payload::InvEvmTransactions, InvEvmTransactionsMessage { hashes });
            self.hub.broadcast_to_peers_with_min_version(msg, PROTOCOL_VERSION_EVM_RELAY).await;
        }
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
