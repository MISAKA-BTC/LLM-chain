//! Idle checks share the adopted generation and its clock with active
//! issuers. They do not depend on peers, an RPC request, or a live duty.
use kaspa_consensus::model::stores::gc2_bootstrap::trust::{Observation, Watch};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::Config};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::{
    info,
    task::service::{AsyncService, AsyncServiceFuture},
    warn,
};
use kaspa_p2p_flows::flow_context::FlowContext;
use kaspa_utils::triggers::SingleTrigger;
use std::{
    io,
    sync::{Arc, Weak},
    time::Duration,
};

// Operational wake-up ceiling for the local marker, never a ledger clock.
const CUSTODY_CHECK: Duration = Duration::from_secs(30);

pub(super) struct TrustMonitor {
    watch: Watch,
    config: Arc<Config>,
    flow: Arc<FlowContext>,
    manager: Arc<ConsensusManager>,
    shutdown: SingleTrigger,
}

impl TrustMonitor {
    pub(super) fn new(watch: Watch, config: Arc<Config>, flow: Arc<FlowContext>, manager: Arc<ConsensusManager>) -> Self {
        Self { watch, config, flow, manager, shutdown: SingleTrigger::default() }
    }

    fn selected_read(&self, forward: impl FnOnce(Weak<dyn ConsensusApi>, Hash64, Vec<u8>)) -> io::Result<()> {
        if self.shutdown.listener.is_triggered() || !self.watch.needs_selected_read() {
            return Ok(());
        }
        self.watch.awaiting_selected_reader();
        let Some(_permit) = self.flow.palw_prefix_history().try_public_read_v1() else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        let native = self.manager.consensus();
        let owner = native.unguarded_session().weak_consensus_api_v1();
        let session = native.unguarded_session_blocking();
        if !self.manager.is_current_consensus_v1(&*session) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let checked = self.watch.observe_selected(&self.config.params, &*session, |original, certificate| {
            if self.shutdown.listener.is_triggered() || !self.manager.is_current_consensus_v1(&*session) {
                return;
            }
            // The validator hands off only the exact G2FAULT3 source and
            // locator, once. Never send the retained local envelope.
            forward(owner, original, certificate);
        });
        if !self.manager.is_current_consensus_v1(&*session) {
            self.watch.awaiting_selected_reader();
            return Err(io::ErrorKind::WouldBlock.into());
        }
        checked
    }

    async fn selected(self: Arc<Self>) {
        let mut failed = false;
        let mut reported = false;
        let mut relays = Vec::new();
        while !self.shutdown.listener.is_triggered() {
            let worker = self.clone();
            let result = tokio::task::spawn_blocking(move || {
                let mut deferred = None;
                let status = worker.selected_read(|owner, original, certificate| {
                    deferred = worker.flow.relay_selected_gc2_notice_v3(owner, original, certificate);
                });
                (status, deferred)
            })
            .await
            .map(|(status, deferred)| {
                if let Some(relay) = deferred {
                    relays.push(relay);
                }
                status
            });
            match result {
                Ok(Ok(())) => {
                    if !reported && self.watch.recovery_requested() && !self.shutdown.listener.is_triggered() {
                        info!(
                            "[gc2-bootstrap] selected recovery points and obligations match; still held for cause and payment review"
                        );
                        reported = true;
                    }
                    if failed {
                        info!("[gc2-bootstrap] selected evidence read available again; no clearance");
                    }
                    failed = false;
                }
                Ok(Err(e)) if e.kind() == io::ErrorKind::WouldBlock => {
                    reported = false;
                    if !failed && self.watch.recovery_requested() {
                        warn!("[gc2-bootstrap] recovery review awaiting original inputs or stable generation; hold retained");
                    }
                    failed = true;
                }
                _ => {
                    reported = false;
                    if !failed {
                        warn!("[gc2-bootstrap] selected evidence read refused; preserving local stop state");
                    }
                    failed = true;
                }
            }
            // Retry only unsent queue admissions within the normal custody
            // interval, after releasing the session and public read permit.
            let deadline = tokio::time::Instant::now() + CUSTODY_CHECK;
            tokio::select! {
                biased;
                _ = self.shutdown.listener.clone() => break,
                _ = tokio::time::sleep_until(deadline) => {}
                _ = async {
                    self.flow.drain_gc2_notice_relays_v3(&mut relays).await;
                    tokio::time::sleep_until(deadline).await;
                } => {}
            }
        }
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
            let custody = run(self.shutdown.clone(), move || watch.observe());
            // A local hold can first appear after startup without any
            // external mount. Check demand on each wake, off the custody loop.
            tokio::join!(custody, self.clone().selected());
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
