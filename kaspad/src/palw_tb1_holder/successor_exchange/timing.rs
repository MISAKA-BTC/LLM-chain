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
        log::debug!(target: TARGET,
            "tb1-successor-poll-v1 view={:?} windows={:?} start_gap_us={:?} total_us={} ok={ok} stages_us={:?}",
            self.view, self.windows, self.gap.map(|gap| gap.as_micros()), end.duration_since(self.start).as_micros(), self.stages);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_times_cover_wait_before_route_selection_and_the_route_itself() {
        let start = Instant::now();
        let mut sample = PollTiming {
            start,
            last: start,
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
