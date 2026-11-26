use super::process_queue::ProcessQueue;
use kaspa_consensus_core::tx::TransactionId;
use kaspa_core::debug;
use kaspa_p2p_lib::{
    Hub, make_message,
    pb::{InvTransactionsMessage, KaspadMessage, kaspad_message::Payload},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::RwLock;

/// Interval between mempool scanning tasks (in seconds)
const SCANNING_TASK_INTERVAL: u64 = 10;
const REBROADCAST_FREQUENCY: u64 = 3;
const BROADCAST_INTERVAL: Duration = Duration::from_millis(500);
pub(crate) const MAX_INV_PER_TX_INV_MSG: usize = 131_072;

pub struct TransactionsSpread {
    hub: Hub,
    last_scanning_time: Instant,
    scanning_task_running: bool,
    scanning_job_count: u64,
    transaction_ids: ProcessQueue<TransactionId>,
    last_broadcast_time: Instant,
    timer_armed: bool,
    unthrottled: std::collections::HashSet<TransactionId>,
}

impl TransactionsSpread {
    pub fn new(hub: Hub) -> Self {
        Self {
            hub,
            last_scanning_time: Instant::now(),
            scanning_task_running: false,
            scanning_job_count: 0,
            transaction_ids: ProcessQueue::new(),
            last_broadcast_time: Instant::now(),
            timer_armed: false,
            unthrottled: Default::default(),
        }
    }

    /// Returns true if the time has come for running the task of scanning mempool transactions
    /// and if so, mark the task as running.
    pub fn should_run_mempool_scanning_task(&mut self) -> bool {
        let now = Instant::now();
        if self.scanning_task_running || now < self.last_scanning_time + Duration::from_secs(SCANNING_TASK_INTERVAL) {
            return false;
        }
        let delta = now.checked_duration_since(self.last_scanning_time).expect("verified above");
        // Keep the launching times aligned to exact intervals. Note that `delta=10.1` seconds will result in
        // adding 10 seconds to last scan time, while `delta=11` will result in adding 20 (assuming scanning
        // interval is 10 seconds).
        self.last_scanning_time += Duration::from_secs(delta.as_secs().div_ceil(SCANNING_TASK_INTERVAL) * SCANNING_TASK_INTERVAL);

        self.scanning_job_count += 1;
        self.scanning_task_running = true;
        true
    }

    /// Returns true if the time for a rebroadcast of the mempool high priority transactions has come.
    pub fn should_rebroadcast(&self) -> bool {
        self.scanning_job_count.is_multiple_of(REBROADCAST_FREQUENCY)
    }

    pub fn mempool_scanning_job_count(&self) -> u64 {
        self.scanning_job_count
    }

    pub fn mempool_scanning_is_done(&mut self) {
        assert!(self.scanning_task_running, "no stop without a matching start");
        self.scanning_task_running = false;
    }

    /// Arm one deadline for the burst tail. A capacity flush can move the deadline
    /// while the timer sleeps, so recheck it under the same lock as the queue.
    pub async fn broadcast_transactions<I: IntoIterator<Item = TransactionId>>(
        shared: &Arc<RwLock<Self>>,
        transaction_ids: I,
        should_throttle: bool,
    ) {
        let mut spread = shared.write().await;
        let Self { transaction_ids: queue, unthrottled, .. } = &mut *spread;
        queue.enqueue_chunk(transaction_ids.into_iter().inspect(|id| {
            if !should_throttle {
                unthrottled.insert(*id);
            }
        }));
        if queue.is_empty() {
            return;
        }
        let deadline = spread.last_broadcast_time + BROADCAST_INTERVAL;
        if Instant::now() >= deadline || spread.transaction_ids.len() >= MAX_INV_PER_TX_INV_MSG {
            spread.flush().await;
        } else if !spread.timer_armed {
            spread.timer_armed = true;
            let weak = Arc::downgrade(shared);
            tokio::spawn(async move {
                let mut deadline = deadline;
                loop {
                    tokio::time::sleep_until(deadline.into()).await;
                    let Some(shared) = weak.upgrade() else { return };
                    let mut spread = shared.write().await;
                    deadline = spread.last_broadcast_time + BROADCAST_INTERVAL;
                    if !spread.transaction_ids.is_empty() && Instant::now() < deadline {
                        continue;
                    }
                    spread.timer_armed = false;
                    if !spread.transaction_ids.is_empty() {
                        spread.flush().await;
                    }
                    return;
                }
            });
        }
    }

    async fn flush(&mut self) {
        while !self.transaction_ids.is_empty() {
            // Group by fan-out so mixed priority cannot amplify throttled announcements.
            // Within each class the deque retains submission order.
            let (mut full, mut limited) = (Vec::new(), Vec::new());
            for id in self.transaction_ids.dequeue_chunk(MAX_INV_PER_TX_INV_MSG) {
                if self.unthrottled.remove(&id) {
                    full.push(id.into());
                } else {
                    limited.push(id.into());
                }
            }
            for (throttle, ids) in [(false, full), (true, limited)] {
                if ids.is_empty() {
                    continue;
                }
                debug!("Transaction propagation: broadcasting {} transactions", ids.len());
                let msg = make_message!(Payload::InvTransactions, InvTransactionsMessage { ids });
                self.broadcast(msg, throttle).await;
            }
        }
        self.last_broadcast_time = Instant::now();
    }

    async fn broadcast(&self, msg: KaspadMessage, should_throttle: bool) {
        if should_throttle {
            // TODO: Figure out a better number
            self.hub.broadcast_to_some_peers(msg, 8).await
        } else {
            self.hub.broadcast(msg, None).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_p2p_lib::{Adaptor, ConnectionInitializer, IncomingRoute, KaspadMessagePayloadType, Router, common::ProtocolError};
    use tokio::sync::mpsc;

    struct InvReceiver(mpsc::UnboundedSender<IncomingRoute>);

    #[async_trait::async_trait]
    impl ConnectionInitializer for InvReceiver {
        async fn initialize_connection(&self, router: Arc<Router>) -> Result<(), ProtocolError> {
            let route = router.subscribe(vec![KaspadMessagePayloadType::InvTransactions]);
            self.0.send(route).unwrap();
            router.start();
            Ok(())
        }
    }

    #[tokio::test]
    async fn idle_native_batch_reaches_peer_without_another_submit_or_block() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let (server_tx, mut server_rx) = mpsc::unbounded_channel();
        let server = Adaptor::bidirectional(
            address.to_string().parse().unwrap(),
            Hub::new(),
            Arc::new(InvReceiver(server_tx)),
            Default::default(),
        )
        .unwrap();
        let hub = Hub::new();
        let (client_tx, _client_rx) = mpsc::unbounded_channel();
        let client = Adaptor::client_only(hub.clone(), Arc::new(InvReceiver(client_tx)), Default::default());
        client.connect_peer_with_retries(address.to_string(), 10, Duration::from_millis(20)).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut incoming = server_rx.recv().await.unwrap();
            while hub.peers_query(true) != 1 {
                tokio::task::yield_now().await;
            }
            let shared = Arc::new(RwLock::new(TransactionsSpread::new(hub)));
            let request = TransactionId::from_u64_word(1);
            let answer = TransactionId::from_u64_word(2);
            TransactionsSpread::broadcast_transactions(&shared, [request], true).await;
            TransactionsSpread::broadcast_transactions(&shared, [request, answer], false).await;
            assert!(shared.read().await.timer_armed);
            let msg = incoming.recv().await.unwrap();
            let Some(Payload::InvTransactions(inv)) = msg.payload else { panic!("expected native inv") };
            assert_eq!(inv.ids, vec![request.into(), answer.into()]);

            // The next low-rate submit must rearm delivery after the first timer exits.
            TransactionsSpread::broadcast_transactions(&shared, [answer, answer], true).await;
            let msg = incoming.recv().await.unwrap();
            let Some(Payload::InvTransactions(inv)) = msg.payload else { panic!("expected retry inv") };
            assert_eq!(inv.ids, vec![answer.into()]);
        })
        .await
        .expect("batch did not reach the idle peer");
        client.close().await;
        server.close().await;
    }
}
