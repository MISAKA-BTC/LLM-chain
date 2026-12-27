//! Existing numerical Owner and Review workers share two process slots. An
//! idle Owner slot may admit another model's full review only while that
//! worker is installed. This never shares a result, signing key or journal.
use super::minimal_review_vote::preload::{Binding, Prepared, Stamp};
use kaspa_consensus_core::Hash64;
use misaka_palw_tir_exec::node::qf1::RunControl;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Task {
    Owner,
    Review { model: Hash64 },
}
#[derive(Default)]
struct Slots {
    installed: usize,
    owner: bool,
    owner_waiting: bool,
    reviews: [Option<Hash64>; 2],
    warming: Option<RunControl>,
    prepared: Option<Box<Prepared>>,
    failed: VecDeque<(Binding, Stamp, Hash64)>,
    // A cancelled scan must not get ahead of the worker it yielded to.
    yielded: bool,
}
impl Slots {
    fn take(&mut self, task: Task) -> bool {
        // Cancel at the next authenticated inventory chunk. Keep the slot
        // occupied until the old mapping is actually released.
        if let Some(scan) = &self.warming {
            scan.cancel();
            self.yielded = true;
            return false;
        }
        self.yielded = false;
        let count = self.reviews.iter().flatten().count();
        match task {
            Task::Owner => {
                if self.owner {
                    return false;
                }
                self.owner_waiting = count == 2;
                if self.owner_waiting {
                    return false;
                }
                self.owner = true;
                if count != 0 {
                    self.prepared = None;
                }
            }
            Task::Review { model } => {
                if self.reviews.contains(&Some(model)) {
                    return false;
                }
                if count > 0 && (self.installed == 0 || self.owner || self.owner_waiting) {
                    return false;
                }
                let Some(slot) = self.reviews.iter_mut().find(|s| s.is_none()) else { return false };
                *slot = Some(model);
            }
        }
        true
    }
    fn release(&mut self, task: Task) {
        match task {
            Task::Owner => self.owner = false,
            Task::Review { model } => {
                self.reviews.iter_mut().filter(|s| **s == Some(model)).for_each(|s| *s = None);
                if self.reviews.iter().all(Option::is_none) {
                    self.owner_waiting = false;
                }
            }
        }
    }
}
static SLOTS: std::sync::LazyLock<Mutex<Slots>> = std::sync::LazyLock::new(Default::default);
pub struct InstalledOwner(());
impl InstalledOwner {
    pub fn register() -> Self {
        SLOTS.lock().unwrap_or_else(|p| p.into_inner()).installed += 1;
        Self(())
    }
}
impl Drop for InstalledOwner {
    fn drop(&mut self) {
        let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        slots.installed -= 1;
        if slots.installed == 0 {
            slots.owner_waiting = false;
        }
    }
}
/// An idle review slot can authenticate one local container. The token
/// drops on a failed spawn or unwind, before the slot is offered again.
struct Scan(RunControl);
impl Drop for Scan {
    fn drop(&mut self) {
        SLOTS.lock().unwrap_or_else(|p| p.into_inner()).warming = None;
    }
}

impl Slots {
    fn idle_for_scan(&mut self) -> bool {
        if self.owner || self.owner_waiting || self.reviews.iter().any(Option::is_some) || self.warming.is_some() {
            return false;
        }
        // Leave one poll for a cancelling duty to reclaim the slot. Do not
        // disable warmup permanently if that allocation was disconnected.
        !std::mem::take(&mut self.yielded)
    }
}

/// True means stop looking on this turn. Only an unavailable candidate
/// permits falling through to another offer, never a busy numerical slot.
pub(super) fn preload(binding: Binding, path: std::path::PathBuf, file: Stamp, offer: Hash64) -> io::Result<bool> {
    let mut slots = SLOTS.lock().map_err(|_| io::Error::other("preload slots unavailable"))?;
    let attempt = (binding, file, offer);
    if !slots.idle_for_scan() {
        return Ok(true);
    }
    if slots.failed.contains(&attempt) {
        return Ok(false);
    }
    if let Some(prepared) = &slots.prepared {
        if prepared.stamp == file {
            if prepared.binding == binding {
                return Ok(true);
            }
            if !prepared.binding.same_artifact(&binding) {
                // The same authenticated container cannot provide a different model.
                return Ok(false);
            }
        }
    }
    slots.prepared = None;
    let scan = Scan(RunControl::new(None));
    slots.warming = Some(scan.0.clone());
    drop(slots);
    std::thread::Builder::new().name("palw-g14-preload".into()).spawn(move || {
        let ready = Prepared::load(binding, path, file, &scan.0);
        {
            let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
            if scan.0.check().is_ok() {
                if let Some(ready) = ready {
                    slots.prepared = Some(Box::new(ready));
                } else {
                    // Bound even adversarial offer churn. A new file, policy,
                    // import epoch or offer can be tried again immediately.
                    if slots.failed.len() == 32 {
                        slots.failed.pop_front();
                    }
                    slots.failed.push_back(attempt);
                }
            }
        }
        drop(scan);
    })?;
    Ok(true)
}

pub(super) struct Permit(Task);
impl Permit {
    pub(super) fn acquire(task: Task) -> Option<Self> {
        let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        slots.take(task).then(|| Self(task))
    }

    /// Take a matching mapping only after native inputs are available.
    /// Never run filesystem operations or numerical work under this mutex.
    pub(super) fn prepared(&self, requested: Option<(Binding, Stamp)>) -> Option<Box<Prepared>> {
        let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        if slots.prepared.as_ref().is_some_and(|p| requested == Some((p.binding, p.stamp))) {
            return slots.prepared.take();
        }
        if slots.installed == 0 || slots.owner || slots.reviews.iter().flatten().count() == 2 {
            slots.prepared = None;
        }
        None
    }
}

pub(super) fn retain_prepared(value: Box<Prepared>) {
    let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
    // One resident mapping at most, including while a different live review runs.
    if slots.warming.is_none() && slots.prepared.as_ref().is_none_or(|old| !old.binding.keep_ahead_of(&value.binding)) {
        slots.prepared = Some(value);
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        SLOTS.lock().unwrap_or_else(|p| p.into_inner()).release(self.0)
    }
}

#[test]
fn elected_replay_cancels_an_incomplete_inventory_before_reusing_the_slot() {
    let mut slots = Slots::default();
    let scan = RunControl::new(None);
    slots.warming = Some(scan.clone());
    let duty = Task::Review { model: Hash64::from_u64_word(1) };
    assert!(!slots.take(duty));
    assert!(scan.check().is_err());
    assert!(slots.reviews.iter().all(Option::is_none));
    assert!(slots.yielded);
    slots.warming = None;
    assert!(slots.take(duty));
    assert!(!slots.yielded);
    slots.release(duty);
}

#[test]
fn a_disconnected_cancelling_duty_does_not_disable_later_warmups() {
    let mut slots = Slots::default();
    slots.warming = Some(RunControl::new(None));
    assert!(!slots.take(Task::Owner));
    assert!(!slots.idle_for_scan());
    slots.warming = None;
    assert!(!slots.idle_for_scan());
    assert!(slots.idle_for_scan());
    assert!(slots.take(Task::Owner));
    assert!(!slots.idle_for_scan());
    slots.release(Task::Owner);
    assert!(slots.idle_for_scan());
}

#[test]
fn slow_review_can_overlap_another_model_without_oversubscribing_or_displacing_waiting_owner() {
    let [a, b, c] = [1, 2, 3].map(|n| Task::Review { model: Hash64::from_u64_word(n) });
    let mut s = Slots::default();
    assert!(s.take(a));
    assert!(!s.take(b));
    s.installed = 1;
    assert!(!s.take(a));
    assert!(s.take(b));
    assert!(!s.take(c));
    assert!(!s.take(Task::Owner));
    s.release(b);
    assert!(!s.take(c));
    assert!(s.take(Task::Owner));
    assert!(!s.take(b));
    s.release(a);
    assert!(s.take(c));
    s.release(Task::Owner);
    assert!(s.take(b));
}

use std::{collections::VecDeque, io};
type Key = (Hash64, Hash64, u64);
pub(super) enum Next<T> {
    Ready(T),
    Busy,
    Start(Permit),
}
/// Only bounded completed observations live here. An already running duty
/// retains its permit through publication, including the native input read.
pub(super) struct Cache<T>(Mutex<VecDeque<(Key, io::Result<T>)>>);
impl<T: Send + 'static> Cache<T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }
    pub(super) fn poll(&self, key: Key, task: Task, copy: impl FnOnce(&mut T) -> T) -> io::Result<Next<T>> {
        let mut cache = self.0.lock().map_err(|_| io::Error::other("numerical replay cache unavailable"))?;
        if let Some(i) = cache.iter().position(|(k, _)| *k == key) {
            if let Ok(v) = &mut cache[i].1 {
                return Ok(Next::Ready(copy(v)));
            }
            return cache.remove(i).expect("retained replay failure").1.map(Next::Ready);
        }
        Ok(Permit::acquire(task).map_or(Next::Busy, Next::Start))
    }
    pub(super) fn launch(
        &'static self,
        permit: Permit,
        key: Key,
        name: &str,
        run: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<()> {
        self.launch_with_permit(permit, key, name, move |_| run())
    }
    pub(super) fn launch_with_permit(
        &'static self,
        permit: Permit,
        key: Key,
        name: &str,
        run: impl FnOnce(&Permit) -> io::Result<T> + Send + 'static,
    ) -> io::Result<()> {
        std::thread::Builder::new().name(name.into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&permit)))
                .unwrap_or_else(|_| Err(io::Error::other("numerical replay stopped")));
            let mut cache = self.0.lock().unwrap_or_else(|p| p.into_inner());
            if cache.len() == 32 {
                cache.pop_front();
            }
            cache.push_back((key, result));
            drop(permit);
        })?;
        Ok(())
    }
}

#[test]
fn blocked_full_review_does_not_block_other_model_or_cached_results() {
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    static CACHE: Cache<u8> = Cache::new();
    let _owner = InstalledOwner::register();
    let h = Hash64::from_u64_word;
    let keys = [(h(1), h(5), 3), (h(2), h(5), 3)];
    let poll = |n: usize| CACHE.poll(keys[n], Task::Review { model: keys[n].0 }, |v| *v).unwrap();
    let (release, wait) = mpsc::channel();
    let Next::Start(first) = poll(0) else { panic!("first claim unavailable") };
    CACHE
        .launch_with_permit(first, keys[0], "test-review-wait", move |permit| {
            assert!(matches!(permit.0, Task::Review { model } if model == keys[0].0));
            wait.recv_timeout(Duration::from_secs(5)).map_err(io::Error::other)?;
            Ok(11)
        })
        .unwrap();
    assert!(matches!(poll(0), Next::Busy));
    let Next::Start(other) = poll(1) else { panic!("independent claim unavailable") };
    CACHE.launch(other, keys[1], "test-review-ready", || Ok(22)).unwrap();
    let completed = |index: usize| {
        let start = Instant::now();
        loop {
            match poll(index) {
                Next::Busy => {
                    assert!(start.elapsed() < Duration::from_secs(3));
                    std::thread::sleep(Duration::from_millis(1));
                }
                Next::Ready(value) => return value,
                Next::Start(_) => panic!("duplicate replay"),
            }
        }
    };
    assert_eq!(completed(1), 22);
    assert!(matches!(poll(0), Next::Busy));
    release.send(()).unwrap();
    assert_eq!(completed(0), 11);
    let newer = (h(1), h(5), 4);
    assert!(matches!(CACHE.poll(newer, Task::Review { model: h(1) }, |v| *v).unwrap(), Next::Start(_)));
}
