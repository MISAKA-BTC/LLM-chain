//! Poll independent, explicitly assigned, unsigned jobs in order of their
//! last turn. Retry times throttle local reads only. Every turn reopens the
//! selected state and checks the original consensus clocks and fee grants.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub(super) struct Turns<T> {
    queue: VecDeque<(Instant, T)>,
}

impl<T> Turns<T> {
    pub(super) fn new(items: impl IntoIterator<Item = T>) -> Self {
        let now = Instant::now();
        Self { queue: items.into_iter().map(|item| (now, item)).collect() }
    }

    pub(super) fn has_peer(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn defer(&mut self, item: T, delay: Duration) {
        self.queue.push_back((Instant::now() + delay, item));
    }

    // A later job which becomes eligible first can run immediately. Once
    // the older retry is eligible, a faster job cannot keep overtaking it.
    fn available(&mut self, now: Instant) -> Result<Option<T>, Instant> {
        if let Some(index) = self.queue.iter().position(|(at, _)| *at <= now) {
            return Ok(self.queue.remove(index).map(|(_, item)| item));
        }
        match self.queue.iter().map(|(at, _)| *at).min() {
            Some(next) => Err(next),
            None => Ok(None),
        }
    }

    pub(super) async fn next(&mut self) -> Option<T> {
        loop {
            match self.available(Instant::now()) {
                Ok(item) => return item,
                Err(next) => tokio::time::sleep_until(next.into()).await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_funds_and_missing_model_do_not_stall_a_ready_peer_or_starve_retries() {
        let mut jobs = Turns::new([1, 2, 3]);
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        assert_eq!(jobs.available(start), Ok(Some(1)));
        jobs.queue.push_back((at(500), 1));
        assert_eq!(jobs.available(start), Ok(Some(2)));
        jobs.queue.push_back((at(1000), 2));
        assert_eq!(jobs.available(start), Ok(Some(3)));
        jobs.queue.push_back((at(20), 3));
        assert_eq!(jobs.available(start), Err(at(20)));
        assert_eq!(jobs.available(at(20)), Ok(Some(3)));
        jobs.queue.push_back((at(40), 3));
        assert_eq!(jobs.available(at(500)), Ok(Some(1)));
        assert_eq!(jobs.available(at(500)), Ok(Some(3)));
        assert_eq!(jobs.available(at(999)), Err(at(1000)));
        assert_eq!(jobs.available(at(1000)), Ok(Some(2)));
        assert_eq!(jobs.available(at(1000)), Ok(None));
    }

    #[test]
    fn same_deadline_preserves_manifest_order_then_rotates_only_the_deferred_item() {
        let mut jobs = Turns::new([(0, 10), (1, 11), (2, 12)]);
        let now = Instant::now();
        let first = jobs.available(now).unwrap().unwrap();
        assert!(jobs.has_peer());
        jobs.defer(first, Duration::ZERO);
        let after = Instant::now();
        assert_eq!(jobs.available(after), Ok(Some((1, 11))));
        assert_eq!(jobs.available(after), Ok(Some((2, 12))));
        assert_eq!(jobs.available(after), Ok(Some((0, 10))));
        assert!(!jobs.has_peer());
    }
}
