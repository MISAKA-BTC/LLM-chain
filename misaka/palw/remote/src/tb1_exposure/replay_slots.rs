//! Existing numerical Owner and Review workers share two process slots. An
//! idle Owner slot may admit another model's full review only while that
//! worker is installed. This never shares a result, signing key or journal.
use kaspa_consensus_core::Hash64;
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
}
impl Slots {
    fn take(&mut self, task: Task) -> bool {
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
pub(super) struct Permit(Task);
impl Permit {
    pub(super) fn acquire(task: Task) -> Option<Self> {
        if !SLOTS.lock().unwrap_or_else(|p| p.into_inner()).take(task) {
            return None;
        }
        Some(Self(task))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        SLOTS.lock().unwrap_or_else(|p| p.into_inner()).release(self.0)
    }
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
        std::thread::Builder::new().name(name.into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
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
        .launch(first, keys[0], "test-review-wait", move || {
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
