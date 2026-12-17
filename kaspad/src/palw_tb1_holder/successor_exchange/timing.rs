//! Local timings from the normal holder loop. No timing enters admission.
use kaspa_consensus_core::Hash64;
use std::time::{Duration, Instant};

const TARGET: &str = "kaspad::palw_tb1_holder::successor_timing";

#[derive(Debug)]
struct RouteWindows {
    _blue: u64,
    _daa: u64,
    _open: [Option<(u64, u64)>; 3],
}

pub(super) struct PollTiming {
    start: Instant,
    last: Instant,
    cpu_start: Option<u128>,
    gap: Option<Duration>,
    stage: &'static str,
    stages: Vec<(&'static str, u128)>,
    view: Option<(Hash64, u64)>,
    windows: Option<RouteWindows>,
}

impl PollTiming {
    pub(super) fn start(previous: &mut Option<Instant>) -> Option<Self> {
        if !log::log_enabled!(target: TARGET, log::Level::Debug) {
            *previous = None;
            return None;
        }
        let start = Instant::now();
        Some(Self {
            start,
            last: start,
            cpu_start: thread_cpu_ns(),
            gap: previous.replace(start).map(|old| start.duration_since(old)),
            stage: "selected-view",
            stages: Vec::with_capacity(12),
            view: None,
            windows: None,
        })
    }

    pub(super) fn view(sample: &mut Option<Self>, tip: Hash64, import: u64) {
        if let Some(sample) = sample {
            sample.view = Some((tip, import));
        }
    }

    pub(super) fn route_windows(sample: &mut Option<Self>, blue: u64, daa: u64, open: [Option<(u64, u64)>; 3]) {
        if let Some(sample) = sample {
            sample.windows = Some(RouteWindows { _blue: blue, _daa: daa, _open: open });
        }
    }

    pub(super) fn mark(sample: &mut Option<Self>, stage: &'static str) {
        if let Some(sample) = sample {
            sample.advance(stage, Instant::now());
        }
    }

    fn advance(&mut self, stage: &'static str, now: Instant) {
        self.stages.push((self.stage, now.duration_since(self.last).as_micros()));
        self.last = now;
        self.stage = stage;
    }

    pub(super) fn finish(mut self, ok: bool) {
        let end = Instant::now();
        self.advance("end", end);
        if let Some(ns) = self.cpu_start.and_then(|start| thread_cpu_ns()?.checked_sub(start)) {
            sample("poll_thread_cpu_ns", ns);
        }
        log::debug!(target: TARGET,
            "tb1-successor-poll-v1 view={:?} windows={:?} start_gap_us={:?} total_us={} ok={ok} stages_us={:?}",
            self.view, self.windows, self.gap.map(|gap| gap.as_micros()), end.duration_since(self.start).as_micros(), self.stages);
    }
}

// Local diagnostics only. A state read includes decoding and callback work and
// can hit cache. It is not a physical disk latency sample.
pub(super) fn enabled() -> bool {
    log::log_enabled!(target: TARGET, log::Level::Debug)
}

pub(super) fn sample(metric: &'static str, value: u128) {
    log::debug!(target: TARGET, "palw-holder-sample-v1 metric={metric} value={value}");
}

pub(super) fn timed<T>(metric: &'static str, read: impl FnOnce() -> T) -> T {
    if !enabled() {
        return read();
    }
    let start = Instant::now();
    let result = read();
    sample(metric, start.elapsed().as_micros());
    result
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn thread_cpu_ns() -> Option<u128> {
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime gets writable storage and we read only on success.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call initialized both fields.
    let ts = unsafe { ts.assume_init() };
    Some(u128::try_from(ts.tv_sec).ok()? * 1_000_000_000 + u128::try_from(ts.tv_nsec).ok()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn thread_cpu_ns() -> Option<u128> {
    None
}

#[derive(Clone, Copy, Default)]
pub(super) struct Wait(Option<Instant>);

impl Wait {
    pub(super) fn begin(&mut self) {
        if enabled() {
            self.start_at(Instant::now());
        }
    }

    pub(super) fn start_at(&mut self, now: Instant) {
        self.0.get_or_insert(now);
    }

    pub(super) fn is_pending(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn finish(&mut self, metric: &'static str) {
        if let Some(start) = self.0.take() {
            sample(metric, start.elapsed().as_micros());
        }
    }
}

impl super::Exchange {
    pub(in crate::palw_tb1_holder) fn observe_submit(&mut self, payload: &[u8], epoch: u64) {
        if let Some(worker) = &mut self.minimal_review {
            worker.observe_submit(payload, epoch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_preserve_first_observation_and_completion_clears_it() {
        let mut wait = Wait::default();
        let first = Instant::now();
        wait.start_at(first);
        wait.start_at(first + Duration::from_secs(1));
        assert_eq!(wait.0, Some(first));
        wait.finish("minimal_submit_to_selected_us");
        assert!(wait.0.is_none());
    }

    #[test]
    fn stage_times_cover_wait_before_route_selection_and_the_route_itself() {
        let start = Instant::now();
        let mut sample = PollTiming {
            start,
            last: start,
            cpu_start: thread_cpu_ns(),
            gap: Some(Duration::from_millis(500)),
            stage: "gc2-poll",
            stages: Vec::new(),
            view: None,
            windows: None,
        };

        sample.advance("common-route-selection", start + Duration::from_millis(80));
        sample.advance("vss-exec-outbound", start + Duration::from_millis(81));
        sample.advance("end", start + Duration::from_millis(120));

        assert_eq!(sample.stages, [("gc2-poll", 80_000), ("common-route-selection", 1_000), ("vss-exec-outbound", 39_000)]);
    }
}
