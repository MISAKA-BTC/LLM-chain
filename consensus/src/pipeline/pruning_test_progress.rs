use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Installed only on a chain whose test requests pruning observations.
pub(super) type Observer<K> = OnceLock<Mutex<Option<Traversal<K>>>>;

#[derive(Clone, Copy)]
pub(super) struct Traversal<K> {
    pub(super) target: K,
    pub(super) reachable_rows: u64,
    pub(super) visited: u64,
    pub(super) started_at: Instant,
    pub(super) continuously_active_since: Instant,
    pub(super) changed_at: Instant,
}

impl<K> Traversal<K> {
    pub(super) fn finish_row(&mut self, visited: u64, now: Instant) {
        if now.saturating_duration_since(self.changed_at) >= Duration::from_secs(60) {
            self.continuously_active_since = now;
        }
        self.visited = visited;
        self.changed_at = now;
    }
}

pub(super) struct PruningWait<K> {
    start: Instant,
    changed_at: Instant,
    limit: Duration,
    target: Option<K>,
    durable: Option<u8>,
    row_bound: Option<u64>,
    pass_started: Option<Instant>,
    high_water: u64,
}

impl<K: Copy + Eq> PruningWait<K> {
    const IDLE: Duration = Duration::from_secs(60);
    const BASE: Duration = Duration::from_secs(180);

    pub(super) fn new(start: Instant) -> Self {
        Self {
            start,
            changed_at: start,
            limit: Self::BASE,
            target: None,
            durable: None,
            row_bound: None,
            pass_started: None,
            high_water: 0,
        }
    }

    pub(super) fn total_left(&self, now: Instant) -> Duration {
        self.limit.saturating_sub(now.saturating_duration_since(self.start))
    }

    fn credit(&mut self, event: Instant) {
        // A worker may finish its next row between two samples. Its timestamp is evidence
        // of progress only if our existing idle deadline had not yet expired at that event.
        if event > self.changed_at && event.duration_since(self.changed_at) < Self::IDLE {
            self.changed_at = event;
        }
    }

    pub(super) fn observe(
        &mut self,
        now: Instant,
        target: Option<K>,
        completed: Option<u8>,
        worker: Option<Traversal<K>>,
    ) -> Result<Duration, &'static str> {
        if self.total_left(now).is_zero() {
            return Err("history unavailable at the fixed-parent pruning work limit");
        }
        if let Some(key) = target {
            if self.target.is_some_and(|old| old != key) {
                return Err("pruning point or retention root changed at the fixed heartbeat parent");
            }
            self.target = Some(key);
        }
        if let Some(row) = worker.filter(|w| self.target == Some(w.target)) {
            let bound = *self.row_bound.get_or_insert_with(|| {
                // One scan of this worker's reachable tree visits each row at most once.
                // Its size is captured at traversal start. Repeated samples or re-entry of
                // this same target can never raise the allowance.
                let blocks = row.reachable_rows.saturating_sub(row.visited).div_ceil(1_000);
                self.limit = Self::BASE.saturating_add(Duration::from_secs(60u64.saturating_mul(blocks)));
                row.reachable_rows
            });
            if row.visited > bound {
                return Err("pruning traversal exceeded the fixed reachable-row bound");
            }
            let same_pass = self.pass_started == Some(row.started_at);
            if self.pass_started.is_none() {
                self.pass_started = Some(row.started_at);
            }
            if row.visited > self.high_water {
                self.high_water = row.visited;
                if same_pass && row.continuously_active_since.saturating_duration_since(self.changed_at) < Self::IDLE {
                    self.changed_at = self.changed_at.max(row.changed_at.min(now));
                } else {
                    self.credit(row.changed_at.min(now));
                }
                self.pass_started = Some(row.started_at);
            }
        }
        if target.is_some() {
            if let Some(bits) = completed {
                if self.durable.is_some_and(|old| bits & !old != 0) {
                    self.credit(now);
                }
                // A lock miss or an oscillating durable marker never re-arms an old phase.
                self.durable = Some(self.durable.unwrap_or_default() | bits);
            }
        }
        let idle_left = Self::IDLE.saturating_sub(now.saturating_duration_since(self.changed_at));
        if idle_left.is_zero() {
            return Err("history unavailable with no pruning progress for 60 seconds");
        }
        Ok(idle_left.min(self.total_left(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;
    const TARGET: (u8, u8) = (2, 5);
    fn row(start: Instant, elapsed: u64, count: u64, visited: u64) -> Traversal<(u8, u8)> {
        Traversal {
            target: TARGET,
            reachable_rows: count,
            visited,
            started_at: start,
            continuously_active_since: start + S(elapsed),
            changed_at: start + S(elapsed),
        }
    }

    #[test]
    fn active_long_traversal_outlives_180_seconds_and_finishes_inside_its_row_budget() {
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        wait.observe(start, Some(TARGET), Some(1), Some(row(start, 0, 74_400, 0))).unwrap();
        for t in (10..=750).step_by(10) {
            let visited = (t * 100).min(74_400);
            assert!(wait.observe(start + S(t), Some(TARGET), Some(1), Some(row(start, t, 74_400, visited))).is_ok());
        }
        assert_eq!(wait.total_left(start + S(750)), S(180 + 75 * 60 - 750));
    }

    #[test]
    fn a_single_completed_row_is_progress_but_events_after_sixty_idle_seconds_cannot_revive_it() {
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        wait.observe(start, Some(TARGET), Some(0), Some(row(start, 0, 11_400, 0))).unwrap();
        // The observation is at 61 seconds. This worker finished a real row at second 59.
        assert_eq!(wait.observe(start + S(61), None, None, Some(row(start, 59, 11_400, 1))), Ok(S(58)));
        assert!(wait.observe(start + S(119), Some(TARGET), Some(0), Some(row(start, 119, 11_400, 2))).is_err());
    }

    #[test]
    fn other_chains_lock_misses_repeat_rows_and_reappearing_markers_cannot_extend_idle() {
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        wait.observe(start, Some(TARGET), Some(1), Some(row(start, 0, 2_000, 0))).unwrap();
        wait.observe(start + S(15), Some(TARGET), Some(3), Some(row(start, 15, 2_000, 743))).unwrap();
        let other = Traversal { target: (4, 6), ..row(start, 34, 200_000, 20_000) };
        wait.observe(start + S(34), None, None, Some(other)).unwrap();
        wait.observe(start + S(45), Some(TARGET), Some(1), Some(row(start, 45, 200_000, 500))).unwrap();
        wait.observe(start + S(59), Some(TARGET), Some(3), Some(row(start, 59, 200_000, 743))).unwrap();
        assert_eq!(wait.total_left(start + S(59)), S(180 + 2 * 60 - 59));
        assert!(wait.observe(start + S(75), None, None, None).is_err());
        assert!(wait.observe(start + S(76), Some((2, 7)), None, None).is_err());
    }

    #[test]
    fn actual_continuous_worker_activity_survives_a_delayed_reader() {
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        let mut measured = row(start, 0, 4_000, 0);
        wait.observe(start, Some(TARGET), None, Some(measured)).unwrap();
        for n in 1..=10 {
            measured.finish_row(n, start + S(n * 10));
        }
        assert!(wait.observe(start + S(105), Some(TARGET), None, Some(measured)).is_ok());
        measured.finish_row(11, start + S(163));
        assert!(wait.observe(start + S(163), Some(TARGET), None, Some(measured)).is_err());
    }

    #[test]
    fn absolute_row_bound_and_time_budget_apply_even_if_progress_continues() {
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        wait.observe(start, Some(TARGET), Some(0), Some(row(start, 0, 1_000, 0))).unwrap();
        for t in (10..=230).step_by(10) {
            wait.observe(start + S(t), Some(TARGET), Some(0), Some(row(start, t, 10_000_000, t))).unwrap();
        }
        assert!(wait.observe(start + S(231), Some(TARGET), None, Some(row(start, 231, 10_000_000, 1_001))).is_err());
        assert!(wait.observe(start + S(240), Some(TARGET), None, Some(row(start, 240, 10_000_000, 241))).is_err());
    }

    #[test]
    fn unarmed_workers_and_other_instances_with_the_same_genesis_have_independent_progress() {
        let first = Observer::<(u8, u8)>::default();
        let second = Observer::<(u8, u8)>::default();
        let start = Instant::now();
        let mut wait = PruningWait::new(start);
        let mine = first.get_or_init(Default::default);
        let theirs = second.get_or_init(Default::default);
        wait.observe(start, Some(TARGET), Some(0), *mine.lock().unwrap()).unwrap();
        *theirs.lock().unwrap() = Some(row(start, 59, 4_000, 3_000));
        assert!(wait.observe(start + S(60), Some(TARGET), Some(0), *mine.lock().unwrap()).is_err());
    }
}
