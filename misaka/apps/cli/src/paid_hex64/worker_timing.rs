//! Opt-in, in-memory timing for fresh ordinary paid worker operations.
use kaspa_hashes::Hash64;
use serde_json::json;
use std::io::Write;
use std::time::Instant;

pub struct WorkerTiming {
    start: Instant,
    execution_ns: Option<u64>,
    submitted_ns: Option<u64>,
    ambiguous: bool,
}

impl WorkerTiming {
    pub fn start() -> Option<Self> {
        (std::env::var_os("MISAKA_PAID_WORKER_TIMING").as_deref() == Some(std::ffi::OsStr::new("1"))).then(|| Self {
            start: Instant::now(),
            execution_ns: None,
            submitted_ns: None,
            ambiguous: false,
        })
    }

    fn elapsed(&self) -> Option<u64> {
        self.start.elapsed().as_nanos().try_into().ok()
    }

    pub(super) fn execution_finished(&mut self) {
        self.execution_ns = self.elapsed();
    }

    pub fn submitted(&mut self) {
        self.record_submission(self.elapsed());
    }

    fn record_submission(&mut self, elapsed: Option<u64>) {
        if self.submitted_ns.is_some() || elapsed.is_none() {
            self.ambiguous = true;
        }
        self.submitted_ns = elapsed;
    }

    pub fn selected(
        self,
        stage: &'static str,
        genesis: Hash64,
        claim: Hash64,
        original: Hash64,
        carrier_block: Option<Hash64>,
        observed_at: Hash64,
    ) {
        let Some(submitted) = self.submitted_ns else { return };
        let Some(observed) = self.elapsed() else { return };
        if self.ambiguous
            || submitted == 0
            || submitted > observed
            || (stage != "final" && !self.execution_ns.is_some_and(|end| end > 0 && end < submitted))
        {
            return;
        }
        let row = json!({
            "schema": "misaka-paid-worker-timing-v1",
            "stage": stage, "genesis": genesis, "claim": claim, "originalBlock": original,
            "carrierBlock": carrier_block, "observedAt": observed_at,
            "elapsedNs": {"eligibilityObserved": 0, "executionFinished": self.execution_ns,
                          "submitted": submitted, "selectedObserved": observed},
        });
        // Telemetry failure must not alter the worker's receipt or retry result.
        let _ = writeln!(std::io::stderr().lock(), "{row}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_successful_submission_makes_the_capture_ambiguous() {
        let mut timing = WorkerTiming { start: Instant::now(), execution_ns: Some(1), submitted_ns: None, ambiguous: false };
        timing.record_submission(Some(2));
        assert!(!timing.ambiguous);
        timing.record_submission(Some(3));
        assert!(timing.ambiguous);
    }
}
