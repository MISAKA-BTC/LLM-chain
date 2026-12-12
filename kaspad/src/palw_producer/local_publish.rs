//! A node-local publication turn for co-located paid Devnet lanes. Neither
//! the network nor consensus takes this lock. Competing work stays parallel.
use std::sync::Arc;
use tokio::sync::{Mutex, MutexGuard};

#[derive(Clone, Default)]
pub(crate) struct LocalPublish(Arc<Mutex<()>>);

impl LocalPublish {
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
