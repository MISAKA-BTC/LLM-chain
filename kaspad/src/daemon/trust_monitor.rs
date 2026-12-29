//! Idle checks share the adopted generation and its clock with active
//! issuers. They do not depend on peers, an RPC request, or a live duty.
use kaspa_consensus::model::stores::gc2_bootstrap::trust::{Observation, Watch};
use kaspa_core::{
    info,
    task::service::{AsyncService, AsyncServiceFuture},
    warn,
};
use kaspa_utils::triggers::SingleTrigger;
use std::{io, sync::Arc, time::Duration};

// Operational wake-up ceiling for the local marker, never a ledger clock.
const CUSTODY_CHECK: Duration = Duration::from_secs(30);

pub(super) struct TrustMonitor {
    watch: Watch,
    shutdown: SingleTrigger,
}

impl TrustMonitor {
    pub(super) fn new(watch: Watch) -> Self {
        Self { watch, shutdown: SingleTrigger::default() }
    }
}

async fn run(shutdown: SingleTrigger, inspect: impl Fn() -> io::Result<(Observation, Duration)> + Clone + Send + 'static) {
    let mut last = None;
    let mut failed = false;
    while !shutdown.listener.is_triggered() {
        let check = inspect.clone();
        let stopping = shutdown.listener.clone();
        // Await even on shutdown. Dropping a spawn_blocking handle could
        // leave a write to the stop archive running after service exit.
        let observed = tokio::task::spawn_blocking(move || (!stopping.is_triggered()).then(check)).await;
        let delay = match observed {
            Ok(None) => break,
            Ok(Some(Ok((state, due)))) => {
                if failed || last != Some(state) {
                    match state {
                        Observation::Held => warn!("[gc2-bootstrap] protection stop active; retaining evidence for inspection"),
                        Observation::Missing => warn!("[gc2-bootstrap] independent distribution unavailable for new imports"),
                        Observation::Candidate(hash) => {
                            info!("[gc2-bootstrap] unverified successor {hash}; no change to approved pins")
                        }
                        Observation::Current => info!("[gc2-bootstrap] distribution matches the verified owner"),
                        Observation::Pending => info!("[gc2-bootstrap] awaiting publication of the verified owner"),
                    }
                }
                failed = false;
                last = Some(state);
                due.min(CUSTODY_CHECK)
            }
            Ok(Some(Err(error))) => {
                if !failed {
                    warn!("[gc2-bootstrap] custody check refused: {error}");
                }
                failed = true;
                CUSTODY_CHECK
            }
            Err(error) => {
                if !failed {
                    warn!("[gc2-bootstrap] monitor task failed: {error}");
                }
                failed = true;
                CUSTODY_CHECK
            }
        };
        tokio::select! {
            biased;
            _ = shutdown.listener.clone() => break,
            _ = tokio::time::sleep(delay) => {}
        }
    }
}

impl AsyncService for TrustMonitor {
    fn ident(self: Arc<Self>) -> &'static str {
        "gc2-bootstrap-monitor"
    }

    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            let watch = self.watch;
            run(self.shutdown.clone(), move || watch.observe()).await;
            Ok(())
        })
    }

    fn signal_exit(self: Arc<Self>) {
        self.shutdown.trigger.trigger();
    }

    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        // AsyncRuntime joins all start futures before this hook.
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test]
    async fn stopped_before_start_never_dispatches_a_check() {
        let shutdown = SingleTrigger::new();
        shutdown.trigger.trigger();
        run(shutdown, || panic!("shutdown must win before dispatch")).await;
    }

    #[tokio::test]
    async fn the_monitor_keeps_observing_when_imports_or_signing_are_held() {
        let shutdown = SingleTrigger::new();
        let finish = shutdown.trigger.clone();
        let checks = Arc::new(AtomicUsize::new(0));
        let current = checks.clone();
        run(shutdown, move || {
            let state = match current.fetch_add(1, Ordering::SeqCst) {
                0 => Observation::Missing,
                1 => Observation::Held,
                _ => {
                    finish.trigger();
                    Observation::Held
                }
            };
            Ok((state, Duration::ZERO))
        })
        .await;
        assert_eq!(checks.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn stopping_waits_for_the_in_flight_check_without_dispatching_a_second_one() {
        let shutdown = SingleTrigger::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let (begun, started) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let gate = Arc::new(Mutex::new(Some((begun, wait))));
        let running = tokio::spawn(run(shutdown.clone(), move || {
            count.fetch_add(1, Ordering::SeqCst);
            let (begun, wait) = gate.lock().unwrap().take().unwrap();
            begun.send(()).unwrap();
            wait.recv().unwrap();
            Ok((Observation::Current, Duration::ZERO))
        }));
        started.await.unwrap();
        shutdown.trigger.trigger();
        tokio::task::yield_now().await;
        assert!(!running.is_finished());
        release.send(()).unwrap();
        running.await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
