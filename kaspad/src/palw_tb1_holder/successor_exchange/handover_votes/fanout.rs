//! Schedule connection attempts only. A completed socket still needs the
//! current ballot, route, candidate clock and per-write authority checks.
use std::{
    io,
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(1);
const WINDOW: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Fanout {
    next_peer: usize,
    // Oldest first. Count attempts even when the worker can't start a dial.
    // No route, key or ballot is carried across a change of assignment.
    recent: [Option<(usize, Instant)>; 3],
}

impl Fanout {
    pub(super) fn available(&self, now: Instant) -> bool {
        self.recent[0].is_none_or(|(_, at)| now.saturating_duration_since(at) >= WINDOW)
    }

    /// Allow a bounded first wave, retaining the original maximum of three
    /// starts in any half-open three-second interval. A refused peer cannot
    /// delay first contact with the others or be retried on every wake.
    pub(super) fn start(
        &mut self,
        now: Instant,
        local: usize,
        free: [bool; 4],
        mut connect: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut result = Ok(());
        let first = self.next_peer;
        for offset in 0..4 {
            if !self.available(now) {
                break;
            }
            let peer = (first + offset) % 4;
            if peer == local || !free[peer] || self.recent.iter().flatten().any(|&(p, at)| {
                p == peer && now.saturating_duration_since(at) < RETRY
            }) {
                continue;
            }
            self.next_peer = (peer + 1) % 4;
            self.recent.rotate_left(1);
            self.recent[2] = Some((peer, now));
            result = result.and(connect(peer));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_wave_contacts_all_remote_seats_despite_one_failure() {
        let mut fanout = Fanout::default();
        let mut attempted = Vec::new();
        let t = Instant::now();
        let result = fanout.start(t, 1, [true; 4], |peer| {
            attempted.push(peer);
            if peer == 0 { return Err(io::ErrorKind::ConnectionRefused.into()); }
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
        assert_eq!(attempted, [0, 2, 3]);
        fanout.start(t + WINDOW - Duration::from_nanos(1), 2, [true; 4], |_| panic!("early retry")).unwrap();
        attempted.clear();
        fanout.start(t + WINDOW, 2, [true; 4], |peer| {
            attempted.push(peer);
            Ok(())
        }).unwrap();
        assert_eq!(attempted, [0, 1, 3]);
    }

    #[test]
    fn busy_peers_have_no_debit_and_can_join_before_a_retry() {
        let mut fanout = Fanout::default();
        let mut attempted = Vec::new();
        let t = Instant::now();
        let mut record = |peer| {
            attempted.push(peer);
            Ok(())
        };
        fanout.start(t, 0, [true, false, true, false], &mut record).unwrap();
        fanout.start(t + Duration::from_millis(100), 0, [true; 4], &mut record).unwrap();
        assert_eq!(attempted, [2, 3, 1]);
    }

    #[test]
    fn rolling_budget_expires_one_start_at_a_time_even_after_seat_change() {
        let mut fanout = Fanout::default();
        let t = Instant::now();
        let mut attempted = Vec::new();
        let mut record = |peer| {
            attempted.push(peer);
            Ok(())
        };
        for n in [0, 999, 1000, 2000] {
            fanout.start(t + Duration::from_millis(n), 0, [false, true, false, false], &mut record).unwrap();
        }
        fanout.start(t + WINDOW, 1, [true; 4], &mut record).unwrap();
        fanout.start(t + WINDOW + RETRY, 1, [true; 4], &mut record).unwrap();
        assert_eq!(attempted, [1, 1, 1, 2, 3]);
    }
}
