use itertools::Itertools;
use kaspa_consensus_core::{api::{ConsensusApi, DynConsensus}, pruning::PruningImportSessionV1};
use kaspa_core::{core::Core, debug, service::Service};
use parking_lot::{Mutex, RwLock};
use std::{collections::VecDeque, ops::Deref, sync::Arc, thread::JoinHandle};

mod batch;
mod session;
#[cfg(test)]
mod staging_lifecycle_tests;
mod startup;

pub use batch::BlockProcessingBatch;
pub use session::{
    ConsensusInstance, ConsensusProxy, ConsensusSessionBlocking, ConsensusSessionOwned, SessionLock, SessionReadGuard,
    SessionWriteGuard, spawn_blocking,
};

/// A refused switch leaves the incumbent authoritative. If a failed
/// synchronous write cannot be reconciled, neither generation may run or
/// be reclaimed until the management WAL is recovered at cold open.
#[derive(Debug)]
pub enum ActivationError {
    Refused(std::io::Error),
    Indeterminate(std::io::Error),
}

impl From<std::io::Error> for ActivationError {
    fn from(error: std::io::Error) -> Self {
        Self::Refused(error)
    }
}

/// Consensus controller trait. Includes methods required to start/stop/control consensus, but which should not
/// be exposed to ordinary users
pub trait ConsensusCtl: Sync + Send {
    /// Initialize and start workers etc    
    fn start(&self) -> Vec<JoinHandle<()>>;

    /// Shutdown all workers and clear runtime resources
    fn stop(&self);

    /// Set as current active consensus
    fn make_active(&self);

    /// A persistent controller must bind the validated generation to its
    /// durable pointer before any worker ownership or active visibility changes.
    fn try_make_active(&self, _expected: Option<PruningImportSessionV1>) -> Result<(), ActivationError> {
        self.make_active();
        Ok(())
    }
}

pub type DynConsensusCtl = Arc<dyn ConsensusCtl>;
pub type ConsensusCreationResult<T> = Result<T, kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1>;

pub trait ConsensusFactory: Sync + Send {
    /// Load an instance of current active consensus or create one if no such exists
    fn new_active_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)>;

    /// Create a new empty staging consensus
    fn new_staging_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)>;

    /// Close the factory and cleanup any shared resources used by it
    fn close(&self);

    /// If the node is not configured as archival -- delete inactive consensus entries and their databases  
    fn delete_inactive_consensus_entries(&self);

    /// Delete the staging consensus entry and its database (this is done even if the node is archival
    /// since staging reflects non-final data)
    fn delete_staging_entry(&self);
}

/// Test-only mock factory
struct MockFactory;

impl ConsensusFactory for MockFactory {
    fn new_active_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)> {
        unimplemented!()
    }

    fn new_staging_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)> {
        unimplemented!()
    }

    fn close(&self) {
        unimplemented!()
    }

    fn delete_inactive_consensus_entries(&self) {
        unimplemented!()
    }

    fn delete_staging_entry(&self) {
        unimplemented!()
    }
}

/// Defines a trait which handles consensus resets for external parts of the system. We avoid using
/// the generic notification system since the reset needs to be handled synchronously in order to
/// retain state consistency
pub trait ConsensusResetHandler: Send + Sync {
    fn handle_consensus_reset(&self);
}

/// Wraps all needed structures required for interacting and controlling a consensus instance
struct ConsensusInner {
    consensus: ConsensusInstance,
    ctl: DynConsensusCtl,
}

impl ConsensusInner {
    fn new(consensus: ConsensusInstance, ctl: DynConsensusCtl) -> Self {
        Self { consensus, ctl }
    }
}

struct ManagerInner {
    started: bool,
    stopping: bool,
    /// Current consensus
    current: ConsensusInner,

    /// Service join handles
    handles: VecDeque<JoinHandle<()>>,

    /// Handlers called when the consensus is reset to a staging consensus
    consensus_reset_handlers: Vec<Arc<dyn ConsensusResetHandler>>,
}

impl ManagerInner {
    fn new(consensus: ConsensusInstance, ctl: DynConsensusCtl) -> Self {
        Self {
            started: false,
            stopping: false,
            current: ConsensusInner::new(consensus, ctl),
            handles: Default::default(),
            consensus_reset_handlers: Default::default(),
        }
    }
}

// A staging IBD future can disappear at any await. Keep join handles in
// the service, independent of that future and of any outstanding sessions.
#[derive(Default)]
struct StagingWorkers {
    resetting: bool,
    running: Option<(DynConsensusCtl, Vec<JoinHandle<()>>)>,
    draining: Vec<JoinHandle<()>>,
}

impl StagingWorkers {
    fn retire(&mut self) {
        if let Some((ctl, handles)) = self.running.take() {
            kaspa_utils::shutdown_trace::record(format_args!("event=staging_stop workers={}", handles.len()));
            ctl.stop();
            self.draining = handles;
        }
    }

    fn join(&mut self, owner: &'static str) {
        for handle in self.draining.drain(..) {
            kaspa_utils::shutdown_trace::join(handle, owner).unwrap();
        }
    }
}

pub struct ConsensusManager {
    // If both locks are needed, acquire staging before inner. Never wait
    // for staging workers while holding the active consensus lock.
    staging: Mutex<StagingWorkers>,
    factory: Arc<dyn ConsensusFactory>,
    inner: RwLock<ManagerInner>,
}

impl ConsensusManager {
    pub const IDENT: &'static str = "consensus manager";

    pub fn new(factory: Arc<dyn ConsensusFactory>) -> ConsensusCreationResult<Self> {
        let (consensus, ctl) = factory.new_active_consensus()?;
        Ok(Self { factory, inner: RwLock::new(ManagerInner::new(consensus, ctl)), staging: Mutex::default() })
    }

    /// Creates a consensus manager with a fixed consensus. Will panic if staging API is used. To be
    /// used for test purposes only.
    pub fn from_consensus<T: ConsensusApi + ConsensusCtl + 'static>(consensus: Arc<T>) -> Self {
        let (consensus, ctl) = (consensus.clone() as DynConsensus, consensus as DynConsensusCtl);
        Self {
            factory: Arc::new(MockFactory),
            staging: Mutex::default(),
            inner: RwLock::new(ManagerInner::new(ConsensusInstance::new(SessionLock::new(), consensus), ctl)),
        }
    }

    pub fn consensus(&self) -> ConsensusInstance {
        self.inner.read().current.consensus.clone()
    }

    /// Fail closed if the manager is swapping the pinned instance.
    pub fn is_current_consensus_v1(&self, pinned: &dyn ConsensusApi) -> bool {
        self.inner.try_read().is_some_and(|inner| !inner.stopping && inner.current.consensus.matches_api_v1(pinned))
    }

    /// A private P2 receiver may hold this only for the single local receipt
    /// install under the publication fence. Never span a lookup, history read,
    /// network call or await. Fail immediately on shutdown or owner replacement.
    #[cfg(feature = "private-integration-config")]
    pub fn try_isolated_market_receipt_v1<'a>(&'a self, pinned: &'a dyn ConsensusApi) -> Option<impl Drop + 'a> {
        let inner = self.inner.try_read()?;
        if !inner.started || inner.stopping || !inner.current.consensus.matches_api_v1(pinned) {
            return None;
        }
        Some(inner)
    }

    /// A cache key that cannot keep a retired database alive. Never wait
    /// for a swap while holding a local template build turn.
    pub fn current_identity_v1(&self, pinned: &dyn ConsensusApi) -> Option<std::sync::Weak<dyn ConsensusApi>> {
        let inner = self.inner.try_read()?;
        let current = &inner.current.consensus;
        (!inner.stopping && current.matches_api_v1(pinned)).then(|| current.unguarded_session().weak_consensus_api_v1())
    }

    /// Pin the active database and exclude pruning for one bounded local
    /// cache retirement. Never wait for startup, a swap or a pruning writer.
    /// The synchronous callback must not re-enter the manager or await.
    pub fn try_current_cache_gc_v1<T>(&self, pinned: &dyn ConsensusApi, retire: impl FnOnce() -> T) -> Option<T> {
        self.try_with_current_consensus_v1(pinned, retire)
    }

    /// Exclude instance replacement, startup and pruning during a short local
    /// update. No waiting for locks, I/O, re-entry into the manager or async work
    /// in the callback. Recheck the publication inside it before changing state.
    pub fn try_with_current_consensus_v1<T>(&self, pinned: &dyn ConsensusApi, callback: impl FnOnce() -> T) -> Option<T> {
        use futures_util::FutureExt;

        let inner = self.inner.try_read()?;
        let current = &inner.current.consensus;
        if inner.stopping || !current.matches_api_v1(pinned) {
            return None;
        }
        let _session = current.session_blocking().now_or_never()?;
        Some(callback())
    }

    pub fn new_staging_consensus(self: &Arc<Self>) -> ConsensusCreationResult<StagingConsensus> {
        let busy = || {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<StagingConsensus>(
                "staging consensus workers",
                "staging still in use or consensus manager not running",
            )
        };
        let mut workers = self.staging.try_lock().ok_or_else(busy)?;
        {
            let inner = self.inner.read();
            if !inner.started
                || inner.stopping
                || workers.resetting
                || workers.running.is_some()
                || workers.draining.iter().any(|h| !h.is_finished())
            {
                return Err(busy());
            }
        }
        workers.join("staging_before_reuse");
        let (consensus, ctl) = self.factory.new_staging_consensus()?;
        let handles = ctl.start();
        workers.running = Some((ctl.clone(), handles));
        if self.inner.read().stopping {
            workers.retire();
            return Err(busy());
        }
        consensus.finish_startup();
        Ok(StagingConsensus { manager: self.clone(), staging: Some(ConsensusInner::new(consensus, ctl)) })
    }

    pub fn register_consensus_reset_handler(&self, handler: Arc<dyn ConsensusResetHandler>) {
        self.inner.write().consensus_reset_handlers.push(handler);
    }

    fn worker(&self, entered: std::sync::mpsc::SyncSender<()>) {
        let handles = {
            let mut initial = self.inner.write();
            if initial.started {
                entered.send(()).expect("service startup receiver disappeared");
                return;
            }
            initial.started = true;
            let current = parking_lot::RwLockWriteGuard::downgrade(initial);
            entered.send(()).expect("service startup receiver disappeared");
            if current.stopping {
                Vec::new()
            } else {
                let handles = current.current.ctl.start();
                // start() completes interrupted pruning and spawns every block
                // processor. Keep the manager exclusion until this instance
                // admits sessions, so adoption cannot replace it meanwhile.
                current.current.consensus.finish_startup();
                handles
            }
        };
        self.inner.write().handles.extend(handles);
        // If current consensus is switched, this loop will join the replaced handles, and will switch to waiting for the new ones
        let mut g = self.inner.write();
        while let Some(handle) = g.handles.pop_front() {
            drop(g);
            kaspa_utils::shutdown_trace::join(handle, "manager").unwrap();
            g = self.inner.write();
        }

        // Exclude any further swaps BEFORE releasing the manager lock.
        // Also cover a factory/start operation racing with stop().
        g.stopping = true;
        drop(g);
        {
            let mut workers = std::mem::take(&mut *self.staging.lock());
            workers.retire();
            workers.join("staging_shutdown");
        }

        // All consensus instances have been shutdown and we are exiting, so close the factory. Internally this closes
        // the notification root sender channel, leading to a graceful shutdown of the notification sub-system.
        debug!("[Consensus manager] all consensus threads exited");
        self.factory.close();
    }

    pub fn delete_inactive_consensus_entries(&self) {
        if let Some(workers) = self.staging.try_lock()
            && !workers.resetting
            && workers.running.is_none()
            && workers.draining.is_empty()
            && !self.inner.read().stopping
        {
            self.factory.delete_inactive_consensus_entries();
        }
    }

    pub fn delete_staging_entry(&self) {
        if let Some(workers) = self.staging.try_lock()
            && !workers.resetting
            && workers.running.is_none()
            && workers.draining.is_empty()
            && !self.inner.read().stopping
        {
            self.factory.delete_staging_entry();
        }
    }

    /// Synchronously invokes all registered consensus-reset handlers.
    ///
    /// This is used to notify external system components that the consensus state
    /// has been explicitly reset. Handlers are invoked synchronously (rather than
    /// via the generic notification system) to ensure state consistency across
    /// components before normal operation resumes.
    pub fn invoke_consensus_reset_handlers(&self) {
        let handlers = self.inner.read().consensus_reset_handlers.iter().cloned().collect_vec();
        for handler in handlers {
            handler.handle_consensus_reset();
        }
    }
}

impl Service for ConsensusManager {
    fn ident(self: Arc<Self>) -> &'static str {
        Self::IDENT
    }

    fn start(self: Arc<Self>, _core: Arc<Core>) -> Vec<JoinHandle<()>> {
        // Do not return until the worker pins the original active instance.
        // A caller can create and commit staging immediately after start().
        let (entered, ready) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || self.worker(entered));
        ready.recv().expect("manager failed to enter startup");
        vec![worker]
    }

    fn stop(self: Arc<Self>) {
        let current = {
            let mut inner = self.inner.write();
            if inner.stopping {
                return;
            }
            inner.stopping = true;
            if !inner.started {
                return;
            }
            inner.current.ctl.clone()
        };
        current.stop();
        // Core is still signalling other services. Leave joins (and any
        // in-flight staging creation) to the manager worker.
        if let Some(mut workers) = self.staging.try_lock() {
            workers.retire();
        }
    }
}

pub struct StagingConsensus {
    manager: Arc<ConsensusManager>,
    staging: Option<ConsensusInner>,
}

impl StagingConsensus {
    /// Commit only if the active consensus still satisfies `still_valid`, decided under the same
    /// exclusive lock that performs the swap. Returns the staging consensus back on refusal so the
    /// caller can cancel it.
    ///
    /// This exists because a decision to replace the active consensus is made from a reading of it,
    /// and the active consensus keeps taking blocks from its own peers the whole time. Checking
    /// before calling `commit` leaves a window between the check and the swap; whatever happens in
    /// that window, the swap goes through. The window is small and the consequence is not: adopting
    /// a chain that is no longer the better one is the exact failure IBD candidate selection exists
    /// to prevent.
    ///
    /// `still_valid` runs while `inner` is held for writing, so it must not touch the manager —
    /// reading the consensus it is handed is fine, since that is a DB read and takes no manager
    /// lock.
    pub fn commit_if(self, still_valid: impl FnOnce(&ConsensusInstance) -> bool) -> Result<(), Self> {
        self.try_commit_if(None, still_valid).map_err(|(staging, _)| staging)
    }

    /// None as the error cause denotes a declined adoption predicate or shutdown.
    /// On I/O refusal the caller still owns the staged workers and may cancel.
    pub fn try_commit_if(
        mut self,
        expected: Option<PruningImportSessionV1>,
        still_valid: impl FnOnce(&ConsensusInstance) -> bool,
    ) -> Result<(), (Self, Option<std::io::Error>)> {
        let mut workers = self.manager.staging.lock();
        let mut g = self.manager.inner.write();
        if g.stopping || !still_valid(&g.current.consensus) {
            drop(g);
            drop(workers);
            return Err((self, None));
        }
        if let Err(error) = self.staging.as_ref().expect("staging ownership").ctl.try_make_active(expected) {
            let cause = match error {
                ActivationError::Refused(cause) => cause,
                ActivationError::Indeterminate(cause) => {
                    kaspa_core::error!("Cannot establish the durable consensus owner. Preserving both generations: {cause}");
                    g.stopping = true;
                    g.current.ctl.stop();
                    workers.retire();
                    std::io::Error::new(std::io::ErrorKind::Interrupted, cause)
                }
            };
            drop(g);
            drop(workers);
            return Err((self, Some(cause)));
        }
        let (_, handles) = workers.running.take().expect("staging workers owned until activation");
        let prev = std::mem::replace(&mut g.current, self.staging.take().unwrap());
        g.handles.extend(handles);
        prev.ctl.stop();
        workers.resetting = true;
        drop(g);
        drop(workers);
        self.manager.invoke_consensus_reset_handlers();
        // Drop `prev` so that deletion below succeeds
        drop(prev);
        // Staging was committed and is now the active consensus so we can delete
        // any previous, now inactive, consensus entries
        self.manager.factory.delete_inactive_consensus_entries();
        self.manager.staging.lock().resetting = false;
        Ok(())
    }

    /// Commit unconditionally. The ordinary path, where nothing about the active consensus was part
    /// of the decision to replace it.
    pub fn commit(self) {
        self.commit_if(|_| true).unwrap_or_else(|_| panic!("cannot commit while the consensus manager is stopping"));
    }

    pub fn cancel(mut self) {
        let mut workers = self.manager.staging.lock();
        workers.retire();
        workers.join("staging_cancel");
        drop(self.staging.take());
        // On shutdown keep the uncommitted generation for startup recovery.
        if !self.manager.inner.read().stopping {
            self.manager.factory.delete_staging_entry();
        }
    }
}

impl Drop for StagingConsensus {
    fn drop(&mut self) {
        if self.staging.is_some() {
            // A cancelled async caller cannot join or delete a live DB.
            // The manager joins before reuse or before closing the factory.
            kaspa_utils::shutdown_trace::record(format_args!("event=staging_owner_abandoned"));
            let mut workers = self.manager.staging.lock();
            workers.retire();
            drop(self.staging.take());
        }
    }
}

impl Deref for StagingConsensus {
    type Target = ConsensusInstance;

    fn deref(&self) -> &Self::Target {
        &self.staging.as_ref().unwrap().consensus
    }
}
