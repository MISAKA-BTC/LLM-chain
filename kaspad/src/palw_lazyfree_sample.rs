//! A reclaimable-byte reading is a dated observation, never a standing credit.
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub(super) struct LazyFreeSample {
    pub(super) bytes: u64,
    pub(super) sampled_at: Option<Instant>,
    pub(super) succeeded: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Reading {
    pub(super) status: &'static str,
    pub(super) age_ms: Option<u64>,
    pub(super) credit: u64,
}

impl LazyFreeSample {
    pub(super) fn reading(&self, now: Instant, expiry: Duration) -> Reading {
        let age = self.sampled_at.and_then(|at| now.checked_duration_since(at));
        let status = match age {
            None if self.sampled_at.is_none() => "unsampled",
            None => "invalid_time",
            Some(_) if !self.succeeded => "unavailable",
            Some(t) if t >= expiry => "expired",
            Some(_) => "fresh",
        };
        Reading {
            status,
            age_ms: age.map(|t| u64::try_from(t.as_millis()).unwrap_or(u64::MAX)),
            credit: self.credit(now, expiry),
        }
    }

    pub(super) fn complete(&mut self, started_at: Instant, result: Option<u64>) {
        self.sampled_at = Some(started_at);
        self.succeeded = result.is_some();
        self.bytes = result.unwrap_or(0);
    }
    pub(super) fn credit(&self, now: Instant, expiry: Duration) -> u64 {
        if !self.succeeded {
            return 0;
        }
        match self.sampled_at.and_then(|at| now.checked_duration_since(at)) {
            Some(age) if age < expiry => self.bytes,
            _ => 0,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refusal_trace_distinguishes_measured_zero_missing_and_expired_credit() {
        let now = Instant::now();
        let ttl = Duration::from_secs(30);
        let mut sample = LazyFreeSample::default();
        assert_eq!(sample.reading(now, ttl).status, "unsampled");
        sample.complete(now, Some(0));
        assert_eq!(sample.reading(now, ttl), Reading { status: "fresh", age_ms: Some(0), credit: 0 });
        sample.complete(now, None);
        assert_eq!(sample.reading(now, ttl).status, "unavailable");
        sample.complete(now, Some(42));
        assert_eq!(sample.reading(now + ttl, ttl), Reading { status: "expired", age_ms: Some(30000), credit: 0 });
        sample.complete(now + ttl, Some(42));
        assert_eq!(sample.reading(now, ttl), Reading { status: "invalid_time", age_ms: None, credit: 0 });
        assert_eq!(sample.reading(now + ttl, ttl).credit, 42);
    }

    #[test]
    fn success_failure_expiry_and_recovery() {
        let start = Instant::now();
        let expiry = Duration::from_secs(30);
        let mut sample = LazyFreeSample::default();
        assert_eq!(sample.credit(start, expiry), 0);
        sample.complete(start, Some(100));
        assert_eq!(sample.credit(start + Duration::from_secs(29), expiry), 100);
        assert_eq!(sample.credit(start + expiry, expiry), 0);
        sample.complete(start + expiry, None);
        assert!(!sample.succeeded);
        assert_eq!(sample.credit(start + expiry, expiry), 0);
        sample.complete(start + expiry, Some(50));
        assert_eq!(sample.credit(start + expiry, expiry), 50);
        assert_eq!(sample.credit(start, expiry), 0, "a backwards clock cannot freshen a reading");
    }
    #[test]
    fn slow_read_is_dated_at_start_not_completion() {
        let start = Instant::now();
        let mut sample = LazyFreeSample::default();
        sample.complete(start, Some(500));
        assert_eq!(sample.credit(start + Duration::from_secs(31), Duration::from_secs(30)), 0);
    }
}
