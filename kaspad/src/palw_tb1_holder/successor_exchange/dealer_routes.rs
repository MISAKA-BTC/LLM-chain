//! Local scheduling of the existing successor VSS routes. A turn is one
//! outbound connection attempt. It never grants a transfer or marks it done.
use std::{cmp::Reverse, io};

type Cut = (u64, u64);
type Windows = [Option<Cut>; 3];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum IngressTurn {
    Early,
    Late,
    LocalFirst,
}

impl IngressTurn {
    // An early request reserves local work on the next poll. After that
    // work, a seat with no outbound route can still serve one waiting peer.
    pub(super) fn accept_after_local(&self, next: Option<usize>) -> bool {
        *self != Self::Early && next.is_none()
    }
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
            IngressTurn::LocalFirst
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

/// The original selected tip and import bound both cuts. Check after
/// channel discovery, and again after any new connection, before transfer.
pub(super) fn current_stream<T>(
    inbound: Option<T>,
    current: impl Fn() -> io::Result<()>,
    dial: impl FnOnce() -> io::Result<T>,
) -> io::Result<Option<T>> {
    let active = || match current() {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(error) => Err(error),
    };
    if !active()? {
        return Ok(None);
    }
    if inbound.is_some() {
        return Ok(inbound);
    }
    let stream = dial()?;
    Ok(active()?.then_some(stream))
}

pub(crate) fn open_deadlines(cuts: [Cut; 3], blue: u64, daa: u64) -> Windows {
    cuts.map(|cut| (blue < cut.0 && daa < cut.1).then_some(cut))
}

#[derive(Default)]
pub(crate) struct Outbound {
    cursor: [usize; 3],
    // Slots skipped for a missing local dealer row, never completed transfers.
    deferred: [u64; 3],
    waited: [u8; 3],
    turn: u8,
}

impl Outbound {
    #[cfg(test)]
    fn next(&mut self, seat: usize, done: &[bool; 120], open: Windows) -> Option<usize> {
        self.next_ready(seat, done, open, |_, _| Ok(true)).unwrap()
    }

    pub(super) fn next_ready(
        &mut self,
        seat: usize,
        done: &[bool; 120],
        open: Windows,
        mut row_available: impl FnMut(usize, usize) -> io::Result<bool>,
    ) -> io::Result<Option<usize>> {
        // Five phases of eight slots per purpose. Only a local cross-check
        // sender needs the dealer's row. Do not read custody for unselected
        // purposes or use a volatile completion bit as proof of custody.
        let mut blocked = [0u64; 3];
        loop {
            let choices: [Option<usize>; 3] = std::array::from_fn(|p| {
                open[p]?;
                (0..40)
                    .map(|step| (self.cursor[p] + step) % 40)
                    .filter(|&slot| {
                        let i = slot / 8 * 24 + p * 8 + slot % 8;
                        i % 4 > seat && !done[i] && blocked[p] & (1 << slot) == 0
                    })
                    // Revisit skipped sends as soon as their row arrives.
                    .min_by_key(|&slot| self.deferred[p] & (1 << slot) == 0)
            });
            // Blue first, DAA on a tie. Every fifth attempt serves the
            // longest waiting purpose even when the earliest peer is down.
            let pending = (0..3).filter(|&p| choices[p].is_some());
            let chosen = if self.turn == 4 {
                pending.min_by_key(|&p| (Reverse(self.waited[p]), open[p]))
            } else {
                pending.min_by_key(|&p| (open[p], Reverse(self.waited[p])))
            };
            let Some(p) = chosen else { return Ok(None) };
            let slot = choices[p].expect("selected pending route");
            let phase = slot / 8;
            let i = phase * 24 + p * 8 + slot % 8;
            let mut route = Ok(Some(i));
            if phase > 0 && slot % 8 < 4 && phase - 1 != seat {
                let dealer = phase - 1;
                match row_available(p, dealer) {
                    Ok(false) if !done[super::local_route_index(seat, p, dealer, seat, 0)] => {
                        // All four send slots share this row. Probe it once
                        // per poll and spend no peer or purpose turn on it.
                        let sends = 0xfu64 << (phase * 8);
                        blocked[p] |= sends;
                        self.deferred[p] |= sends;
                        continue;
                    }
                    Ok(false) => route = Err(io::Error::other("acknowledged common dealer row missing")),
                    Err(error) => route = Err(error),
                    Ok(true) => (),
                }
            }
            // Advance on a real error too. One corrupt record cannot keep
            // unrelated routes from getting a turn on the next poll.
            self.turn = (self.turn + 1) % 5;
            for (q, wait) in self.waited.iter_mut().enumerate() {
                *wait = if q == p || choices[q].is_none() { 0 } else { wait.saturating_add(1) };
            }
            self.deferred[p] &= !(1 << slot);
            self.cursor[p] = (slot + 1) % 40;
            return route;
        }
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
    use super::super::local_route_index;
    use super::*;

    #[test]
    fn always_early_ingress_leaves_every_second_turn_for_ready_vss() {
        let mut ingress = IngressTurns::default();
        let mut outbound = Outbound::default();
        let mut done = [false; 120];
        for _ in 0..3 {
            assert_eq!(ingress.next(true), IngressTurn::Early);
            assert_eq!(ingress.accept_early(Ok(())).unwrap(), Some(()));
            assert_eq!(ingress.next(true), IngressTurn::LocalFirst);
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
            assert_eq!(ingress.next(true), IngressTurn::LocalFirst);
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
        assert_eq!(ingress.next(false), IngressTurn::LocalFirst);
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
    fn stale_channel_lookup_skips_the_dial_and_a_stale_dial_never_reaches_transfer() {
        use std::cell::Cell;
        let fresh = Cell::new(false);
        let current = || if fresh.get() { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) };
        assert_eq!(current_stream::<()>(None, current, || panic!("stale")).unwrap(), None);
        fresh.set(true);
        assert_eq!(current_stream(Some(1), current, || panic!("already connected")).unwrap(), Some(1));
        let error = current_stream::<()>(None, current, || Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        let outcome = current_stream(None, current, || {
            fresh.set(false);
            Ok(2)
        });
        assert_eq!(outcome.unwrap(), None);
        assert_eq!(current_stream(Some(3), current, || panic!("stale inbound")).unwrap(), None);
    }

    #[test]
    fn last_seat_can_serve_all_thirty_arrivals_without_skipping_reserved_polls() {
        let open = [None, Some(CUTS[1]), None];
        for always_early in [true, false] {
            let mut ingress = IngressTurns::default();
            let mut routes = Outbound::default();
            for _ in 0..30 {
                let turn = ingress.next(always_early);
                if turn == IngressTurn::Early {
                    assert_eq!(ingress.accept_early(Ok(())).unwrap(), Some(()));
                    assert!(!turn.accept_after_local(None));
                } else {
                    let next = routes.next(3, &[false; 120], open);
                    assert!(turn.accept_after_local(next));
                    assert!(!turn.accept_after_local(Some(9)));
                }
            }
            assert_eq!(routes.turn, 0);
        }
    }

    #[test]
    fn missing_row_defers_only_its_sends_then_retries_before_the_next_phase() {
        let open = [None, Some(CUTS[1]), None];
        let mut routes = Outbound::default();
        // Seat 1 needs dealer 0's row to send to 2 and 3. Pulling
        // cross-checks from those seats does not consume the missing row.
        let mut done = [false; 120];
        for _ in 0..4 {
            let i = routes.next_ready(1, &done, open, |_, _| panic!("dealer phase")).unwrap().unwrap();
            assert_eq!(i / 24, 0);
            done[i] = true;
        }
        let mut probes = Vec::new();
        let pull = routes
            .next_ready(1, &done, open, |p, dealer| {
                probes.push((p, dealer));
                Ok(false)
            })
            .unwrap()
            .unwrap();
        assert_eq!(probes, [(1, 0)]);
        assert_eq!(pull, local_route_index(1, 1, 2, 1, 1));
        done[pull] = true;
        assert_eq!(routes.turn, 0);
        // A retained row can already be present after a restart, before
        // the incoming dealer route was observed by this process.
        for peer in [2, 3] {
            let i = routes
                .next_ready(1, &done, open, |p, dealer| {
                    assert_eq!((p, dealer), (1, 0));
                    Ok(true)
                })
                .unwrap()
                .unwrap();
            assert_eq!(i, local_route_index(1, 1, 1, peer, 1));
            done[i] = true;
        }
        assert_eq!(routes.next(1, &done, open), Some(local_route_index(1, 1, 3, 1, 1)));
    }

    #[test]
    fn blocked_purpose_yields_to_other_work_or_ingress_and_cannot_overrun_either_cut() {
        let mut routes = Outbound::default();
        let mut done = [true; 120];
        let panel = local_route_index(1, 1, 1, 3, 1);
        let exec = local_route_index(1, 0, 1, 2, 0);
        done[local_route_index(1, 1, 0, 1, 0)] = false;
        done[panel] = false;
        done[exec] = false;
        let open = open_deadlines(CUTS, 3270, 1630);
        assert_eq!(routes.next_ready(1, &done, open, |_, _| Ok(false)).unwrap(), Some(exec));
        done[exec] = true;
        let next = routes.next_ready(1, &done, open, |_, _| Ok(false)).unwrap();
        assert!(IngressTurn::LocalFirst.accept_after_local(next));
        assert_eq!(routes.turn, 1);
        for (blue, daa) in [(3330, 1630), (3270, 1850)] {
            let closed = open_deadlines(CUTS, blue, daa);
            assert_eq!(routes.next_ready(1, &done, closed, |_, _| panic!("closed")).unwrap(), None);
        }
        assert_eq!(routes.next(1, &done, open), Some(panel));
    }

    #[test]
    fn lost_acknowledged_row_and_custody_errors_remain_errors_without_starving_the_next_peer() {
        for missing in [true, false] {
            let mut routes = Outbound::default();
            let mut done = [true; 120];
            let open = [None, Some(CUTS[1]), None];
            let send = local_route_index(1, 1, 1, 2, 1);
            let pull = local_route_index(1, 1, 2, 1, 1);
            done[send] = false;
            done[pull] = false;
            let error = routes
                .next_ready(1, &done, open, |_, _| if missing { Ok(false) } else { Err(io::ErrorKind::InvalidData.into()) })
                .unwrap_err();
            assert_eq!(error.kind(), if missing { io::ErrorKind::Other } else { io::ErrorKind::InvalidData });
            assert_eq!(routes.next(1, &done, open), Some(pull));
        }
    }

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
