//! New pool arrivals do not change the selected parent. Keep doing PoW while
//! checking for an eligible nonempty replacement of a coinbase-only template.
//! The normal builder and heartbeat adapter are the only transaction selectors.
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::task::{JoinError, JoinHandle};

#[derive(Default, Clone)]
pub(super) struct Refresh(Arc<AtomicBool>);
impl Refresh {
    #[cfg(feature = "private-integration-clock")]
    pub(super) fn final_reply(&self, current: impl Fn() -> bool, verified: impl FnOnce() -> Option<u64>) -> Option<u64> {
        if !self.requested() || !current() {
            return None;
        }
        verified().filter(|_| current())
    }

    pub(super) fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(super) async fn join<T>(
        &self,
        mut grind: JoinHandle<T>,
        watch: bool,
        better: impl Future<Output = ()>,
    ) -> Result<T, JoinError> {
        if !watch {
            return grind.await;
        }
        tokio::select! {
            biased;
            result=&mut grind => result,
            ()=better => {
                // Stop only at the next normal cancellation boundary. A
                // solution returned by a running nonce window always wins.
                self.0.store(true,Ordering::Release);
                grind.await
            }
        }
    }
}

pub(super) async fn on_admission<F: Future<Output = bool>>(
    mut seen: (u64, u64),
    sample: impl Fn() -> (u64, u64),
    mut rebuild: impl FnMut() -> F,
) {
    loop {
        // Coalesce a group of arrivals. An unchanged or still ineligible
        // group does not interrupt the current nonce search.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let now = sample();
        if seen == now {
            continue;
        }
        seen = now;
        if rebuild().await {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "private-integration-clock")]
    #[test]
    fn final_window_keeps_only_verified_replies_for_the_original_parent() {
        let refresh = Refresh::default();
        assert_eq!(refresh.final_reply(|| true, || panic!("no refresh")), None);
        refresh.0.store(true, Ordering::Release);
        assert_eq!(refresh.final_reply(|| false, || panic!("parent moved")), None);
        assert_eq!(refresh.final_reply(|| true, || None), None);
        assert_eq!(refresh.final_reply(|| true, || Some(37)), Some(37));
        let checks = std::cell::Cell::new(0);
        assert_eq!(
            refresh.final_reply(
                || {
                    checks.set(checks.get() + 1);
                    checks.get() == 1
                },
                || Some(17)
            ),
            None
        );
    }

    use std::sync::atomic::AtomicUsize;
    #[tokio::test]
    async fn completed_solution_and_disabled_watch_never_discard_a_nonce() {
        let refresh = Refresh::default();
        let h = tokio::spawn(async { 7 });
        while !h.is_finished() {
            tokio::task::yield_now().await;
        }
        assert_eq!(refresh.join(h, true, async {}).await.unwrap(), 7);
        assert!(!refresh.requested());
        let h = tokio::spawn(async { 8 });
        assert_eq!(refresh.join(h, false, async { panic!("must not probe") }).await.unwrap(), 8);
        assert!(!refresh.requested());
    }

    #[tokio::test]
    async fn later_eligible_body_signals_only_at_a_window_boundary() {
        let refresh = Refresh::default();
        let child = refresh.clone();
        let work = tokio::spawn(async move {
            while !child.requested() {
                tokio::task::yield_now().await;
            }
            9
        });
        let sample = AtomicUsize::new(0);
        let probes = AtomicUsize::new(0);
        let better = on_admission(
            (0, 0),
            || match sample.fetch_add(1, Ordering::SeqCst) {
                0 => (0, 0),
                1 | 2 => (1, 0),
                _ => (1, 5),
            },
            || std::future::ready(probes.fetch_add(1, Ordering::SeqCst) == 1),
        );
        let answer = tokio::time::timeout(Duration::from_secs(5), refresh.join(work, true, better)).await.unwrap().unwrap();
        assert_eq!(answer, 9);
        assert!(refresh.requested());
        assert_eq!(probes.load(Ordering::SeqCst), 2);
    }
}
