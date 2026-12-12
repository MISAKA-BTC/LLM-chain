//! One local wait for the group bound to an exact EXEC parent. There is
//! no on-chain reservation, and peer arrivals can still win this position.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

// The paid miner retained three directions and funded the group in 786 ms
// in the first round. The group was included 3.559 s after the parent.
// Return early on a better template or a change of virtual parents.
pub(super) const MAX_WAIT: Duration = Duration::from_secs(4);

#[derive(Default)]
pub(super) struct ExecWait(AtomicU64);

impl ExecWait {
    /// Never keep a position open across retries or a reorg. The high-water
    /// mark affects only whether this worker sleeps, never block eligibility.
    pub(super) fn take(&self, blue: u64, daa: u64, prepared: Option<(u64, u64, u64)>) -> bool {
        let Some((close, release, end)) = prepared else { return false };
        blue == close && daa < release && release < end && self.0.fetch_max(blue, Ordering::Relaxed) < blue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_at_the_prepared_exec_position_before_release() {
        let wait = ExecWait::default();
        let cut = Some((3642, 1823, 1844));
        assert!(!wait.take(3642, 1818, None));
        assert!(!wait.take(3641, 1818, cut));
        assert!(!wait.take(3643, 1818, cut));
        assert!(!wait.take(3642, 1823, cut));
        assert!(!wait.take(3642, 1818, Some((3642, 1823, 1823))));
        assert!(wait.take(3642, 1818, cut));
        assert!(!wait.take(3642, 1819, cut));
    }

    #[test]
    fn bounded_once_across_rebuilds_and_forks() {
        let wait = ExecWait::default();
        let first = Some((2962, 1483, 1504));
        assert!(wait.take(2962, 1478, first));
        assert!(!wait.take(2962, 1478, first));
        assert!(wait.take(3642, 1818, Some((3642, 1823, 1844))));
        assert!(!wait.take(2962, 1478, first));
        assert!(!wait.take(3642, 1817, Some((3642, 1822, 1843))));
        assert!(MAX_WAIT > Duration::from_millis(786));
    }
}
