//! Local scheduling of the existing successor VSS routes. A turn is one
//! outbound connection attempt. It never grants a transfer or marks it done.
use std::{cmp::Reverse, io};

type Cut = (u64, u64);
type Windows = [Option<Cut>; 3];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum IngressTurn {
    Early,
    Late,
    LocalOnly,
}

pub(super) struct IngressTurns {
    accept_first: bool,
    local_next: bool,
}

impl Default for IngressTurns {
    fn default() -> Self {
        Self { accept_first: true, local_next: false }
    }
}

impl IngressTurns {
    pub(super) fn next(&mut self, always_accept_first: bool) -> IngressTurn {
        self.accept_first = !self.accept_first;
        if std::mem::take(&mut self.local_next) {
            IngressTurn::LocalOnly
        } else if always_accept_first || self.accept_first {
            IngressTurn::Early
        } else {
            IngressTurn::Late
        }
    }

    // Reserve before reading the header. A disconnected peer or a stale
    // request can end this poll, and a regular inbound VSS transfer can
    // occupy the outbound slot even when no early handler recognizes it.
    pub(super) fn accept_early<T>(&mut self, accepted: io::Result<T>) -> io::Result<Option<T>> {
        match accepted {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            result => {
                self.local_next = true;
                result.map(Some)
            }
        }
    }
}

pub(crate) fn open_deadlines(cuts: [Cut; 3], blue: u64, daa: u64) -> Windows {
    cuts.map(|cut| (blue < cut.0 && daa < cut.1).then_some(cut))
}

#[derive(Default)]
pub(crate) struct Outbound {
    cursor: [usize; 3],
    waited: [u8; 3],
    turn: u8,
}

impl Outbound {
    pub(crate) fn next(&mut self, seat: usize, done: &[bool; 120], open: Windows) -> Option<usize> {
        // Each purpose has five phases of eight directed slots. Visit dealer
        // distribution before cross-checks. A failed attempt advances just this
        // cursor, so no route retries until its other pending peers had a turn.
        let choices: [Option<usize>; 3] = std::array::from_fn(|p| {
            open[p]?;
            (0..40)
                .map(|step| (self.cursor[p] + step) % 40)
                .map(|slot| slot / 8 * 24 + p * 8 + slot % 8)
                .find(|&i| i % 4 > seat && !done[i])
        });
        // The first Blue cut orders eligible purposes. Use DAA to break ties,
        // never compare units across clocks. Reserve every fifth attempt for
        // the longest waiting purpose, even when the earliest peer is down.
        let pending = (0..3).filter(|&p| choices[p].is_some());
        let p = if self.turn == 4 {
            pending.min_by_key(|&p| (Reverse(self.waited[p]), open[p]))?
        } else {
            pending.min_by_key(|&p| (open[p], Reverse(self.waited[p])))?
        };
        let i = choices[p]?;
        self.turn = (self.turn + 1) % 5;
        for (q, wait) in self.waited.iter_mut().enumerate() {
            *wait = if q == p || choices[q].is_none() { 0 } else { wait.saturating_add(1) };
        }
        self.cursor[p] = (i / 24 * 8 + i % 8 + 1) % 40;
        Some(i)
    }
}

/// A completed, previously unseen transfer can account for work already
/// spent in the 500 ms poll period. No overlap or accumulated catch-up.
/// Idle, failed and duplicate polls keep the full backoff.
pub(crate) fn after_transfer(work: Option<std::time::Duration>) -> std::time::Duration {
    use std::time::Duration;
    Duration::from_millis(500).saturating_sub(work.unwrap_or_default()).max(Duration::from_millis(25))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_early_ingress_leaves_every_second_turn_for_ready_vss() {
        let mut ingress = IngressTurns::default();
        let mut outbound = Outbound::default();
        let mut done = [false; 120];
        for _ in 0..3 {
            assert_eq!(ingress.next(true), IngressTurn::Early);
            assert_eq!(ingress.accept_early(Ok(())).unwrap(), Some(()));
            assert_eq!(ingress.next(true), IngressTurn::LocalOnly);
            let route = outbound.next(0, &done, [Some((10, 5)), None, None]).unwrap();
            assert!(!std::mem::replace(&mut done[route], true));
        }
        assert_eq!(ingress.next(true), IngressTurn::Early);
    }

    #[test]
    fn repeated_failed_or_pending_ingress_leaves_a_local_turn_before_retry() {
        let mut ingress = IngressTurns::default();
        let mut outbound = Outbound::default();
        let mut done = [false; 120];
        let open = [None, None, Some((10, 5))];
        for failure in [Some(io::ErrorKind::ConnectionAborted), Some(io::ErrorKind::Interrupted), None, None] {
            assert_eq!(ingress.next(true), IngressTurn::Early);
            let accepted = failure.map_or(Ok(()), |kind| Err(io::Error::from(kind)));
            let result = ingress.accept_early(accepted);
            if let Some(kind) = failure {
                assert_eq!(result.unwrap_err().kind(), kind);
            } else {
                // Reading a truncated header or servicing a pending peer can
                // end the poll without a successful dispatch callback.
                assert_eq!(result.unwrap(), Some(()));
            }
            assert_eq!(ingress.next(true), IngressTurn::LocalOnly);
            let route = outbound.next(0, &done, open).unwrap();
            assert_eq!(route % 24 / 8, 2);
            assert!(!std::mem::replace(&mut done[route], true));
        }
    }

    #[test]
    fn empty_listener_does_not_skip_the_next_early_accept() {
        let mut ingress = IngressTurns::default();
        for _ in 0..3 {
            assert_eq!(ingress.next(true), IngressTurn::Early);
            assert_eq!(ingress.accept_early::<()>(Err(io::ErrorKind::WouldBlock.into())).unwrap(), None);
        }
    }

    #[test]
    fn reserved_turn_expires_even_when_no_local_route_can_run() {
        let mut ingress = IngressTurns::default();
        assert_eq!(ingress.next(false), IngressTurn::Late);
        assert_eq!(ingress.next(false), IngressTurn::Early);
        assert_eq!(ingress.accept_early(Ok(())).unwrap(), Some(()));
        assert_eq!(ingress.next(false), IngressTurn::LocalOnly);
        assert_eq!(ingress.next(false), IngressTurn::Early);
        assert_eq!(ingress.next(false), IngressTurn::Late);
    }

    #[test]
    fn fresh_transfer_keeps_a_minimum_period_and_never_borrows_time() {
        use std::time::Duration;
        let ms = Duration::from_millis;
        assert_eq!(after_transfer(None), ms(500));
        assert_eq!(after_transfer(Some(ms(300))), ms(200));
        for cost in [0, 1, 475, 500, 999, 2000] {
            let rest = after_transfer(Some(ms(cost)));
            assert!(rest >= ms(25) && ms(cost) + rest >= ms(500));
        }
        assert_eq!(after_transfer(None), ms(500));
    }

    const CUTS: [Cut; 3] = [(3482, 1800), (3330, 1850), (3694, 1900)];

    #[test]
    fn earliest_blue_first_and_both_bounds_are_exclusive() {
        let mut routes = Outbound::default();
        let done = [false; 120];
        let mut pick = |blue, daa| routes.next(0, &done, open_deadlines(CUTS, blue, daa)).map(|i| i % 24 / 8);
        assert_eq!(pick(3329, 1799), Some(1));
        assert_eq!(pick(3330, 1799), Some(0));
        assert_eq!(pick(3330, 1800), Some(2));
        assert_eq!(pick(3330, 1900), None);
        assert_eq!(pick(3694, 1799), None);
    }

    #[test]
    fn tied_blue_uses_daa_then_rotates_equal_deadlines() {
        let open = open_deadlines([(100, 90), (100, 80), (100, 80)], 0, 0);
        let mut routes = Outbound::default();
        let mut pick = || routes.next(0, &[false; 120], open).unwrap() % 24 / 8;
        assert_eq!([pick(), pick(), pick(), pick(), pick()], [1, 2, 1, 2, 0]);
    }

    #[test]
    fn repeated_failures_cannot_starve_later_purposes_or_peers() {
        let open = open_deadlines(CUTS, 3270, 1630);
        let mut routes = Outbound::default();
        let mut visits = [0; 120];
        for _ in 0..30 {
            let mut turns = [0; 3];
            for _ in 0..10 {
                let i = routes.next(0, &[false; 120], open).unwrap();
                turns[i % 24 / 8] += 1;
                visits[i] += 1;
            }
            assert_eq!(turns, [1, 8, 1]);
        }
        for (i, n) in visits.into_iter().enumerate() {
            assert_eq!(
                n,
                if i % 4 == 0 {
                    0
                } else if i % 24 / 8 == 1 {
                    8
                } else {
                    1
                }
            );
        }
    }

    #[test]
    fn retries_follow_the_full_sweep_and_stop_at_completion_or_cut() {
        let open = [None, Some(CUTS[1]), None];
        let mut routes = Outbound::default();
        let mut done = [false; 120];
        let first = routes.next(0, &done, open).unwrap();
        assert_eq!(first, 9);
        for n in 1..30 {
            let i = routes.next(0, &done, open).unwrap();
            assert_eq!(i / 24, n / 6);
            assert!(!done[i] && i != first);
            done[i] = true;
        }
        assert_eq!(routes.next(0, &done, [None; 3]), None);
        assert_eq!(routes.next(0, &done, open), Some(first));
        done[first] = true;
        assert_eq!(routes.next(0, &done, open), None);
    }

    #[test]
    fn every_seat_initiates_only_its_own_outbound_pairs() {
        let open = open_deadlines(CUTS, 3270, 1630);
        for seat in 0..4 {
            let mut routes = Outbound::default();
            let mut done = [false; 120];
            for _ in 0..30 * (3 - seat) {
                let i = routes.next(seat, &done, open).unwrap();
                assert!(i % 4 > seat && !done[i]);
                done[i] = true;
            }
            assert_eq!(routes.next(seat, &done, open), None);
        }
    }
}
