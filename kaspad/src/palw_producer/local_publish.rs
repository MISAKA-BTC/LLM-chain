//! A node-local publication turn for co-located production lanes. Neither
//! the network nor consensus takes this lock. Competing work stays parallel.
use std::sync::Arc;
use tokio::sync::{Mutex, MutexGuard};

#[derive(Clone, Default)]
pub(crate) struct LocalPublish(Arc<Mutex<()>>);

// Build the node's publication gate once. An EXEC producer serving a
// market can be co-located with a PALW producer without a recovery miner.
pub(crate) struct Lanes {
    pub producer: Option<LocalPublish>,
    pub heartbeat: Option<LocalPublish>,
    pub exec: Option<LocalPublish>,
}

impl Lanes {
    pub(crate) fn new(market: bool, heartbeat: bool, round: bool, paid_devnet: bool) -> Self {
        let gate = LocalPublish::default();
        let recovery = heartbeat && (market || paid_devnet);
        let exec = market && round;
        Self {
            producer: (recovery || exec).then(|| gate.clone()),
            heartbeat: recovery.then(|| gate.clone()),
            exec: exec.then_some(gate),
        }
    }
}

impl LocalPublish {
    // A normal in-flight model attempt can survive a selected descendant.
    // The producer rechecks the original authority and branch under this
    // guard. Do not impose an exact-parent rule on every model attempt.
    pub(crate) async fn ordinary(&self) -> MutexGuard<'_, ()> {
        self.0.lock().await
    }

    /// A recovery worker never queues ahead of ready normal work. A new
    /// parent requires a new template and a new authenticated idle interval.
    pub(crate) async fn recovery(&self, current: impl std::future::Future<Output = bool>) -> Option<MutexGuard<'_, ()>> {
        tokio::task::yield_now().await;
        let turn = self.0.try_lock().ok()?;
        current.await.then_some(turn)
    }

    /// The caller holds the returned guard through virtual processing. Poll
    /// the current-parent check only after the preceding local submit returns.
    pub(crate) async fn enter(&self, current: impl std::future::Future<Output = bool>) -> Option<MutexGuard<'_, ()>> {
        let turn = self.0.lock().await;
        current.await.then_some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test]
    async fn market_exec_rechecks_after_palw_even_without_a_heartbeat_miner() {
        let lanes = Lanes::new(true, false, true, false);
        assert!(lanes.heartbeat.is_none());
        let producer = lanes.producer.unwrap();
        let exec = lanes.exec.unwrap();
        let parent = Cell::new(1);
        let guard = producer.ordinary().await;
        let exec_turn = exec.enter(async { parent.get() == 1 });
        tokio::pin!(exec_turn);
        tokio::select! {
            biased;
            _ = &mut exec_turn => panic!("EXEC passed a co-located model publication"),
            _ = std::future::ready(()) => {}
        }
        parent.set(2);
        drop(guard);
        assert!(exec_turn.await.is_none());
        assert!(exec.enter(async { parent.get() == 2 }).await.is_some());
    }

    #[tokio::test]
    async fn market_lanes_share_one_turn_and_legacy_profiles_keep_their_scope() {
        let lanes = Lanes::new(true, true, true, false);
        let exec = lanes.exec.unwrap();
        let _turn = exec.enter(async { true }).await.unwrap();
        assert!(lanes.producer.unwrap().0.try_lock().is_err());
        assert!(lanes.heartbeat.unwrap().recovery(async { true }).await.is_none());
        let legacy = Lanes::new(false, true, true, false);
        assert!(legacy.producer.is_none() && legacy.heartbeat.is_none() && legacy.exec.is_none());
        let isolated = Lanes::new(false, true, true, true);
        assert!(isolated.producer.is_some() && isolated.heartbeat.is_some() && isolated.exec.is_none());
    }

    #[tokio::test]
    async fn tx05_recovery_defers_to_ready_work_and_rechecks_the_parent() {
        let gate = LocalPublish::default();
        let normal = gate.enter(async { true }).await.unwrap();
        assert!(gate.recovery(async { true }).await.is_none());
        drop(normal);
        assert!(gate.recovery(async { false }).await.is_none());
        assert!(gate.recovery(async { true }).await.is_some());
    }

    #[tokio::test]
    async fn a_second_local_winner_cannot_publish_an_old_parent() {
        let producer = LocalPublish::default();
        let heartbeat = producer.clone();
        let selected = Cell::new(2696);
        let first = producer.enter(async { selected.get() == 2696 }).await.unwrap();
        let checked = Cell::new(false);
        let second = heartbeat.enter(async {
            checked.set(true);
            selected.get() == 2696
        });
        tokio::pin!(second);
        tokio::select! {
            biased;
            _ = &mut second => panic!("heartbeat raced a producer still updating the virtual"),
            _ = std::future::ready(()) => {}
        }
        assert!(!checked.get());
        selected.set(2697);
        drop(first);
        assert!(second.await.is_none());
        assert!(checked.get());
        assert!(heartbeat.enter(async { selected.get() == 2697 }).await.is_some());
    }

    #[tokio::test]
    async fn failed_or_cancelled_work_releases_only_its_own_node() {
        let one = LocalPublish::default();
        let other = LocalPublish::default();
        {
            let pending = one.enter(std::future::pending());
            tokio::pin!(pending);
            tokio::select! {
                biased;
                _ = &mut pending => panic!("pending validation finished"),
                _ = std::future::ready(()) => {}
            }
            assert!(one.0.try_lock().is_err());
            assert!(other.0.try_lock().is_ok());
        }
        assert!(one.0.try_lock().is_ok());
        assert!(one.enter(async { false }).await.is_none());
        assert!(one.0.try_lock().is_ok());
    }
}
