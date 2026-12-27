//! Use the public service lifecycle. A staged worker can acknowledge stop
//! while still holding its simulated DB until the test releases it.
use crate::{
    ConsensusCreationResult, ConsensusCtl, ConsensusFactory, ConsensusInstance, ConsensusManager, DynConsensusCtl, SessionLock,
};
use kaspa_consensus_core::api::ConsensusApi;
use kaspa_core::{core::Core, service::Service};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(10);

#[derive(Default, Clone, Copy)]
struct Progress {
    started: bool,
    stops: usize,
    held: bool,
    finished: bool,
    activations: usize,
    refuse_publication: bool,
    indeterminate: bool,
}

#[derive(Clone, Default)]
struct Worker {
    state: Arc<(Mutex<Progress>, Condvar)>,
}

impl Worker {
    fn update(&self, change: impl FnOnce(&mut Progress)) {
        let (lock, wake) = &*self.state;
        change(&mut lock.lock().unwrap());
        wake.notify_all();
    }

    fn wait(&self, ready: impl Fn(&Progress) -> bool) {
        let (lock, wake) = &*self.state;
        let (progress, _) = wake.wait_timeout_while(lock.lock().unwrap(), LIMIT, |p| !ready(p)).unwrap();
        let completed = ready(&progress);
        drop(progress);
        assert!(completed, "worker lifecycle timed out");
    }

    fn progress(&self) -> Progress {
        *self.state.0.lock().unwrap()
    }

    fn instance(self: &Arc<Self>) -> (ConsensusInstance, DynConsensusCtl) {
        (ConsensusInstance::new_initializing(SessionLock::new(), self.clone()), self.clone())
    }

    fn assert_active(self: &Arc<Self>, instance: &ConsensusInstance) {
        instance.unguarded_session().with_consensus_api_v1(|api| assert!(std::ptr::addr_eq(api, self.as_ref())));
    }
}

impl ConsensusApi for Worker {}

impl ConsensusCtl for Worker {
    fn start(&self) -> Vec<JoinHandle<()>> {
        let worker = self.clone();
        vec![thread::spawn(move || {
            worker.update(|p| p.started = true);
            worker.wait(|p| p.stops > 0 && !p.held);
            worker.update(|p| p.finished = true);
        })]
    }

    fn stop(&self) {
        self.update(|p| p.stops += 1);
    }

    fn make_active(&self) {
        self.update(|p| p.activations += 1);
    }

    fn try_make_active(&self, _expected: Option<kaspa_consensus_core::pruning::PruningImportSessionV1>) -> Result<(), crate::ActivationError> {
        if self.progress().indeterminate {
            return Err(crate::ActivationError::Indeterminate(std::io::ErrorKind::StorageFull.into()));
        }
        if self.progress().refuse_publication {
            return Err(crate::ActivationError::Refused(std::io::ErrorKind::StorageFull.into()));
        }
        self.make_active();
        Ok(())
    }
}

type Instance = ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)>;

struct Factory {
    active: Arc<Worker>,
    staged: Arc<Worker>,
    staged_creations: AtomicUsize,
    deleted_staging: AtomicUsize,
    deleted_inactive: AtomicUsize,
    closed: mpsc::Sender<()>,
}

impl ConsensusFactory for Factory {
    fn new_active_consensus(&self) -> Instance {
        Ok(self.active.instance())
    }

    fn new_staging_consensus(&self) -> Instance {
        self.staged_creations.fetch_add(1, SeqCst);
        Ok(self.staged.instance())
    }

    fn close(&self) {
        self.closed.send(()).unwrap();
    }

    fn delete_inactive_consensus_entries(&self) {
        self.deleted_inactive.fetch_add(1, SeqCst);
    }

    fn delete_staging_entry(&self) {
        assert!(self.staged.progress().finished, "staging deleted before its worker finished");
        self.deleted_staging.fetch_add(1, SeqCst);
    }
}

struct Running {
    manager: Arc<ConsensusManager>,
    factory: Arc<Factory>,
    closed: mpsc::Receiver<()>,
    service: JoinHandle<()>,
}

impl Running {
    fn start() -> Self {
        let (tx, closed) = mpsc::channel();
        let factory = Arc::new(Factory {
            active: Arc::default(),
            staged: Arc::default(),
            staged_creations: AtomicUsize::new(0),
            deleted_staging: AtomicUsize::new(0),
            deleted_inactive: AtomicUsize::new(0),
            closed: tx,
        });
        let manager = Arc::new(ConsensusManager::new(factory.clone()).unwrap());
        assert!(manager.new_staging_consensus().is_err());
        let mut workers = manager.clone().start(Arc::new(Core::new()));
        assert_eq!(workers.len(), 1);
        let service = workers.pop().unwrap();
        factory.active.wait(|p| p.started);
        Self { manager, factory, closed, service }
    }

    fn join(self, staging_deletes: usize, inactive_deletes: usize) {
        self.closed.recv_timeout(LIMIT).expect("manager never closed the factory");
        self.service.join().unwrap();
        for worker in [&self.factory.active, &self.factory.staged] {
            let p = worker.progress();
            assert!(p.finished);
            assert_eq!(p.stops, 1);
        }
        assert_eq!(self.factory.staged_creations.load(SeqCst), 1);
        assert_eq!(self.factory.deleted_staging.load(SeqCst), staging_deletes);
        assert_eq!(self.factory.deleted_inactive.load(SeqCst), inactive_deletes);
    }
}

#[test]
fn abandoned_staging_transfers_join_to_manager_without_deleting_the_db() {
    let run = Running::start();
    let staged = &run.factory.staged;
    staged.update(|p| p.held = true);
    let staging = run.manager.new_staging_consensus().unwrap();
    staged.wait(|p| p.started);
    drop(staging);
    assert_eq!(staged.progress().stops, 1);
    assert!(!staged.progress().finished);
    assert!(run.manager.new_staging_consensus().is_err());
    run.factory.active.assert_active(&run.manager.consensus());
    run.manager.clone().stop();
    run.factory.active.wait(|p| p.finished);
    assert_eq!(run.closed.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout));
    staged.update(|p| p.held = false);
    run.join(0, 0);
}

#[test]
fn explicit_cancel_joins_before_deleting_once() {
    let run = Running::start();
    run.manager.new_staging_consensus().unwrap().cancel();
    assert!(run.factory.staged.progress().finished);
    assert_eq!(run.factory.deleted_staging.load(SeqCst), 1);
    assert_eq!(run.factory.active.progress().stops, 0);
    run.manager.clone().stop();
    run.join(1, 0);
}

#[test]
fn stopping_refuses_both_adoption_and_new_staging_without_a_second_stop() {
    let run = Running::start();
    let staging = run.manager.new_staging_consensus().unwrap();
    run.manager.clone().stop();
    let refused = staging.commit_if(|_| true).expect_err("shutdown cannot adopt a new active instance");
    run.factory.active.assert_active(&run.manager.consensus());
    assert_eq!(run.factory.staged.progress().activations, 0);
    refused.cancel();
    assert!(run.manager.new_staging_consensus().is_err());
    // Shutdown preserves the uncommitted generation for startup recovery.
    run.join(0, 0);
}

#[test]
fn indeterminate_activation_stops_both_workers_and_preserves_both_generations() {
    let run = Running::start();
    let staging = run.manager.new_staging_consensus().unwrap();
    run.factory.staged.update(|p| p.indeterminate = true);
    let (staging, cause) = staging.try_commit_if(None, |_| true).expect_err("unknown owner must halt both writers");
    assert_eq!(cause.unwrap().kind(), std::io::ErrorKind::Interrupted);
    staging.cancel();
    assert!(run.manager.new_staging_consensus().is_err());
    assert_eq!(run.factory.staged.progress().activations, 0);
    run.join(0, 0);
}

#[test]
fn failed_durable_activation_preserves_the_incumbent_and_staged_workers_until_retry() {
    let run = Running::start();
    let staging = run.manager.new_staging_consensus().unwrap();
    run.factory.staged.update(|p| p.refuse_publication = true);
    let (staging, cause) = staging.try_commit_if(None, |_| true).expect_err("storage refusal must precede the swap");
    assert_eq!(cause.unwrap().kind(), std::io::ErrorKind::StorageFull);
    run.factory.active.assert_active(&run.manager.consensus());
    assert_eq!(run.factory.active.progress().stops, 0);
    assert_eq!(run.factory.staged.progress().stops, 0);
    assert_eq!(run.factory.staged.progress().activations, 0);
    assert_eq!(run.factory.deleted_inactive.load(SeqCst), 0);
    run.factory.staged.update(|p| p.refuse_publication = false);
    assert!(staging.try_commit_if(None, |_| true).is_ok());
    run.factory.staged.assert_active(&run.manager.consensus());
    assert_eq!(run.factory.staged.progress().activations, 1);
    run.manager.clone().stop();
    run.join(0, 1);
}

#[test]
fn refusal_preserves_the_active_instance_and_success_transfers_workers() {
    let run = Running::start();
    let staging = run.manager.new_staging_consensus().unwrap();
    let refused = staging
        .commit_if(|active| {
            run.factory.active.assert_active(active);
            false
        })
        .expect_err("invalid comparison must not swap");
    run.factory.active.assert_active(&run.manager.consensus());
    assert_eq!(run.factory.active.progress().stops, 0);
    assert_eq!(run.factory.staged.progress().stops, 0);
    assert_eq!(run.factory.staged.progress().activations, 0);
    assert!(refused.commit_if(|_| true).is_ok());
    run.factory.staged.assert_active(&run.manager.consensus());
    assert_eq!(run.factory.active.progress().stops, 1);
    assert_eq!(run.factory.staged.progress().activations, 1);
    assert_eq!(run.factory.staged.progress().stops, 0);
    run.manager.clone().stop();
    run.join(0, 1);
}

#[test]
fn cache_gc_refuses_a_busy_or_replaced_consensus_and_releases_the_pin_after_one_operation() {
    let run = Running::start();
    let old = run.manager.consensus().unguarded_session();
    let retire = || old.with_consensus_api_v1(|api| run.manager.try_current_cache_gc_v1(api, || 7));
    // Brief manager writes also occur on the service thread during startup
    // and when joining the previous instance. Deferral is legitimate then.
    let eventually = |attempt: &dyn Fn() -> Option<u8>| {
        let start = std::time::Instant::now();
        loop {
            if let Some(value) = attempt() {
                return value;
            }
            assert!(start.elapsed() < LIMIT, "active consensus did not accept bounded cache retirement");
            thread::yield_now();
        }
    };
    let busy = run.manager.inner.write();
    assert_eq!(retire(), None);
    drop(busy);
    assert_eq!(eventually(&retire), 7);
    let staging = run.manager.new_staging_consensus().unwrap();
    assert!(staging.commit_if(|_| true).is_ok());
    assert_eq!(retire(), None);
    let current = run.manager.consensus().unguarded_session();
    assert_eq!(eventually(&|| current.with_consensus_api_v1(|api| run.manager.try_current_cache_gc_v1(api, || 8))), 8);
    run.manager.clone().stop();
    assert_eq!(current.with_consensus_api_v1(|api| run.manager.try_current_cache_gc_v1(api, || 9)), None);
    run.join(0, 1);
}

#[test]
fn reset_handler_cannot_allocate_a_generation_during_previous_cleanup() {
    struct Reset(std::sync::Weak<ConsensusManager>, Arc<AtomicUsize>);
    impl crate::ConsensusResetHandler for Reset {
        fn handle_consensus_reset(&self) {
            let manager = self.0.upgrade().unwrap();
            assert!(manager.new_staging_consensus().is_err());
            manager.delete_inactive_consensus_entries();
            manager.delete_staging_entry();
            self.1.fetch_add(1, SeqCst);
        }
    }
    let run = Running::start();
    let calls = Arc::new(AtomicUsize::new(0));
    run.manager.register_consensus_reset_handler(Arc::new(Reset(Arc::downgrade(&run.manager), calls.clone())));
    run.manager.new_staging_consensus().unwrap().commit();
    assert_eq!(calls.load(SeqCst), 1);
    run.manager.clone().stop();
    run.join(0, 1);
}
