//! Local scheduling of the existing successor VSS routes. A turn is one
//! outbound connection attempt. It never grants a transfer or marks it done.
use std::{
    cmp::Reverse,
    io::{self, Read, Write},
    time::{Duration, Instant},
};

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

pub(super) const SOCKET_TIMEOUT: Duration = Duration::from_secs(2);
// At most one run of ordinary turns before the fifth (fairness) turn,
// and at most one connect + handshake budget in local monotonic time.
// No sleeping, persisted state, or change to Blue / DAA eligibility.
const BYPASS_TURNS: u8 = 4;

#[derive(Clone, Copy)]
struct Retry {
    since: Instant,
    bypasses: u8,
}

impl Retry {
    fn yield_to_others(self, now: Instant) -> bool {
        self.bypasses < BYPASS_TURNS && now.saturating_duration_since(self.since) < SOCKET_TIMEOUT * 2
    }
}

// Observe only the socket underneath the authenticated transfer. Errors
// returned by local custody reads or the persistence callback are not
// evidence that the remote endpoint timed out.
struct SocketIo<'a, S> {
    stream: &'a mut S,
    routes: &'a mut Outbound,
    index: Option<usize>,
}

impl<S: Read> Read for SocketIo<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.routes.socket_result(self.index, self.stream.read(buf))
    }
}

impl<S: Write> Write for SocketIo<'_, S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.routes.socket_result(self.index, self.stream.write(buf))
    }
    fn write_vectored(&mut self, buf: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.routes.socket_result(self.index, self.stream.write_vectored(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.routes.socket_result(self.index, self.stream.flush())
    }
}

/// Local counts only. None of these observations authorize a route or a vote.
#[derive(Default, Clone, Copy)]
pub(super) struct WindowCounts {
    pub(super) attempted: u64,
    pub(super) timeouts: u64,
    pub(super) missing_rows: u64,
    reported: bool,
}

#[derive(Default)]
pub(crate) struct Outbound {
    // Connecting is neither proof of possession nor a completed route.
    pub(super) dials: super::dial::Dials<(usize, super::Hash64)>,
    pub(super) conversations: super::conversations::Conversations,
    counts: [WindowCounts; 3],
    // A seat names the same endpoint across all three purposes only
    // within this assignment. begin_assignment resets the entire scheduler.
    retries: [Option<Retry>; 4],
    cursor: [usize; 3],
    // Blocked cross-check sends and the one pull that can unblock them.
    // These are scheduling hints, never completed transfers.
    deferred: [u64; 3],
    waited: [u8; 3],
    turn: u8,
    // One additional opportunity to drain earlier inbound work per
    // outbound attempt. It cannot reserve the next fairness turn.
    yielded: bool,
}

impl Outbound {
    pub(super) fn observe_cut(&mut self, p: usize) -> Option<WindowCounts> {
        let stats = &mut self.counts[p];
        if std::mem::replace(&mut stats.reported, true) { None } else { Some(*stats) }
    }

    pub(super) fn connecting(&mut self, p: usize) {
        let counter = &mut self.counts[p].attempted;
        *counter = counter.saturating_add(1);
    }

    pub(super) fn socket_result<T>(&mut self, index: Option<usize>, result: io::Result<T>) -> io::Result<T> {
        if let Some(i) = index
            && let Err(error) = &result
            && error.kind() == io::ErrorKind::TimedOut
        {
            self.timed_out(i, Instant::now());
        }
        result
    }

    pub(super) fn timed_out(&mut self, i: usize, now: Instant) {
        let count = &mut self.counts[(i % 24) / 8].timeouts;
        *count = count.saturating_add(1);
        self.retries[i % 4] = Some(Retry { since: now, bypasses: 0 });
    }

    pub(super) fn socket<'a, S: Read + Write>(&'a mut self, index: Option<usize>, stream: &'a mut S) -> impl Read + Write + 'a {
        SocketIo { stream, routes: self, index }
    }

    #[cfg(test)]
    fn next(&mut self, seat: usize, done: &[bool; 120], open: Windows) -> Option<usize> {
        self.next_ready(seat, done, open, |_, _| Ok(true)).unwrap()
    }

    #[cfg(test)]
    fn next_ready(
        &mut self,
        seat: usize,
        done: &[bool; 120],
        open: Windows,
        row_available: impl FnMut(usize, usize) -> io::Result<bool>,
    ) -> io::Result<Option<usize>> {
        self.next_at(Instant::now(), seat, done, open, row_available)
    }

    #[cfg(test)]
    fn next_at(
        &mut self,
        now: Instant,
        seat: usize,
        done: &[bool; 120],
        open: Windows,
        row_available: impl FnMut(usize, usize) -> io::Result<bool>,
    ) -> io::Result<Option<usize>> {
        self.select(now, seat, done, open, row_available, || Ok(false))
    }

    fn bypass(&mut self, yielding: [bool; 4]) {
        for (peer, retry) in self.retries.iter_mut().enumerate() {
            if yielding[peer]
                && let Some(retry) = retry
            {
                retry.bypasses += 1;
            }
        }
    }

    pub(super) fn select(
        &mut self,
        now: Instant,
        seat: usize,
        done: &[bool; 120],
        open: Windows,
        mut row_available: impl FnMut(usize, usize) -> io::Result<bool>,
        mut accept_pending: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<Option<usize>> {
        let mut yielding = self.retries.map(|retry| retry.is_some_and(|r| r.yield_to_others(now)));
        // A failed peer can come due every fifth attempt. Never give its
        // probe priority on the turn reserved for a long-waiting purpose.
        let probe = self.retries.map(|retry| self.turn != 4 && retry.is_some_and(|r| r.bypasses > 0));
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
                        i % 4 > seat && !self.dials.busy(i % 4) && !self.conversations.busy(i % 4) && !yielding[i % 4]
                            && !done[i] && blocked[p] & (1 << slot) == 0
                    })
                    // Preserve purpose fairness. Give a bypassed peer one
                    // probe on re-entry, then resume the normal route sweep.
                    .min_by_key(|&slot| (!probe[slot % 4], self.deferred[p] & (1 << slot) == 0))
            });
            // Blue first, DAA on a tie. Every fifth attempt serves the
            // longest waiting purpose even when the earliest peer is down.
            let pending = (0..3).filter(|&p| choices[p].is_some());
            let chosen = if self.turn == 4 {
                pending.min_by_key(|&p| (Reverse(self.waited[p]), open[p]))
            } else {
                pending.min_by_key(|&p| (open[p], Reverse(self.waited[p])))
            };
            let Some(p) = chosen else {
                // Seat 2 can only dial seat 3. Let an already queued lower
                // seat proceed within the same bound. With no alternative
                // reuse this turn, retaining the same cuts and row probes.
                if yielding.contains(&true) {
                    if accept_pending()? {
                        self.bypass(yielding);
                        return Ok(None);
                    }
                    yielding.fill(false);
                    continue;
                }
                return Ok(None);
            };
            // Only lower-numbered seats can initiate a pending transfer to
            // us. Do not dial a later purpose while one might be queued.
            // We do not know the incoming purpose until reading the header.
            // The accept is nonblocking, at most once per poll, and is
            // subject to the same authentication, clock and import checks.
            if seat > 0
                && !self.yielded
                && self.turn != 4
                && (0..3).any(|q| {
                    open[q].is_some() && open[q] < open[p] && (0..40).any(|s| s % 4 < seat && !done[s / 8 * 24 + q * 8 + s % 8])
                })
                && accept_pending()?
            {
                self.yielded = true;
                return Ok(None);
            }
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
                        let counter = &mut self.counts[p].missing_rows;
                        *counter = counter.saturating_add(1);
                        let sends = 0xfu64 << (phase * 8);
                        // If we own the connection to this dealer, retry its
                        // missing row once before sweeping all later phases.
                        // Never dial a lower seat or bypass endpoint backoff.
                        // A failed pull leaves the send bits set so it cannot
                        // capture the next turn. Ordinary sweeps still retry.
                        if dealer > seat && self.deferred[p] & sends == 0 {
                            self.deferred[p] |= 1 << (4 + dealer);
                        }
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
            self.yielded = false;
            self.turn = (self.turn + 1) % 5;
            for (q, wait) in self.waited.iter_mut().enumerate() {
                *wait = if q == p || choices[q].is_none() { 0 } else { wait.saturating_add(1) };
            }
            self.retries[i % 4] = None;
            self.bypass(yielding);
            self.deferred[p] &= !(1 << slot);
            // A priority probe may jump over other ready slots. Leave the
            // normal sweep in place so repeated probes never skip those slots.
            if !probe[i % 4] || route.is_err() {
                self.cursor[p] = (slot + 1) % 40;
            }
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
mod loopback;

#[cfg(test)]
mod tests {
    use super::super::local_route_index;
    use super::*;

    #[test]
    fn cut_counts_separate_purposes_and_reset_on_new_assignments() {
        let mut routes = Outbound::default();
        routes.connecting(1);
        let index = local_route_index(1, 1, 1, 3, 4);
        let _: io::Result<()> = routes.socket_result(Some(index), Err(io::ErrorKind::TimedOut.into()));
        let _: io::Result<()> = routes.socket_result(None, Err(io::ErrorKind::TimedOut.into()));
        let _: io::Result<()> = routes.socket_result(Some(index), Err(io::ErrorKind::BrokenPipe.into()));
        assert_eq!(routes.observe_cut(0).unwrap().timeouts, 0);
        let counts = routes.observe_cut(1).unwrap();
        assert_eq!((counts.attempted, counts.timeouts, counts.missing_rows), (1, 1, 0));
        assert!(routes.observe_cut(1).is_none());
        assert_eq!(Outbound::default().observe_cut(1).unwrap().attempted, 0);
    }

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
    fn missing_panel_row_from_seat_one_is_pulled_once_before_unrelated_phases() {
        let open = [None, Some(CUTS[1]), None];
        let mut routes = Outbound::default();
        let mut done = [false; 120];
        let pull = local_route_index(0, 1, 1, 0, 0);
        // One inbound dealer row was lost in the first sweep of 0 <-> 1.
        for _ in 0..12 {
            let i = routes.next(0, &done, open).unwrap();
            if i != pull {
                done[i] = true;
            }
        }
        assert_eq!(routes.next_ready(0, &done, open, |_, d| Ok(d != 1)).unwrap(), Some(pull));
        assert!(!done[pull]);
        // A second loss cannot monopolize the remaining budget.
        let other = routes.next_ready(0, &done, open, |_, d| Ok(d != 1)).unwrap().unwrap();
        assert_ne!(other, pull);
        assert_eq!(other / 24, 2);
        assert!(other % 8 >= 4);
        done[other] = true;
        assert_eq!(routes.next_ready(0, &done, [None; 3], |_, _| panic!()).unwrap(), None);
        for peer in 1..4 {
            let i = routes.next(0, &done, open).unwrap();
            assert_eq!(i, local_route_index(0, 1, 0, peer, 2));
            done[i] = true;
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
    fn stalled_peer_costs_fewer_timeouts_and_recovers_in_the_same_assignment() {
        // Seat 1 opens to 2 and 3. Only 3 fails. Compare the same scheduler
        // with and without timeout feedback, with no real clocks or sockets.
        // Count rows and checks for reachable dealers 0..=2 on peer 2.
        let run = |feedback| {
            let start = Instant::now();
            let mut elapsed = Duration::ZERO;
            let mut done = [false; 120];
            let mut routes = Outbound::default();
            let open = [None, Some(CUTS[1]), None];
            let mut failures = 0;
            let mut healthy = 0;
            for _ in 0..20 {
                let i = routes.next_at(start + elapsed, 1, &done, open, |_, dealer| Ok(dealer != 3)).unwrap().unwrap();
                assert!(i / 24 <= 3);
                if i % 4 == 3 {
                    elapsed += SOCKET_TIMEOUT;
                    failures += 1;
                    if feedback {
                        routes.timed_out(i, start + elapsed);
                    }
                } else {
                    assert_eq!(i % 4, 2);
                    assert!(!std::mem::replace(&mut done[i], true));
                    healthy += 1;
                }
                elapsed += after_transfer(None);
                if healthy == 8 {
                    break;
                }
            }
            assert_eq!(healthy, 8);
            // Peer 3 returns with the original rows. No route was marked
            // complete by a timeout or bypass. Each remaining slot runs once.
            for _ in healthy..20 {
                let i = routes.next_at(start + elapsed, 1, &done, open, |_, _| Ok(true)).unwrap().unwrap();
                assert!(!std::mem::replace(&mut done[i], true));
            }
            assert_eq!(routes.next(1, &done, open), None);
            (failures, elapsed)
        };
        assert_eq!(run(false), (7, Duration::from_millis(21500)));
        assert_eq!(run(true), (2, Duration::from_millis(9000)));
    }

    #[test]
    fn bypass_is_per_endpoint_across_purposes_and_bounded_by_turns_or_local_time() {
        let start = Instant::now();
        for by_clock in [false, true] {
            let mut routes = Outbound::default();
            let mut done = [false; 120];
            let open = open_deadlines(CUTS, 3270, 1630);
            let failed = routes.next_at(start, 1, &done, open, |_, _| Ok(true)).unwrap().unwrap();
            assert_eq!(failed % 4, 2);
            routes.timed_out(failed, start);
            for _ in 0..if by_clock { 1 } else { BYPASS_TURNS } {
                let i = routes.next_at(start, 1, &done, open, |_, _| Ok(true)).unwrap().unwrap();
                assert_eq!(i % 4, 3);
                done[i] = true;
            }
            let now = if by_clock { start + SOCKET_TIMEOUT * 2 } else { start };
            let probe = routes.next_at(now, 1, &done, open, |_, _| Ok(true)).unwrap().unwrap();
            assert_eq!(probe % 4, 2);
            assert!(routes.retries[2].is_none());
        }
    }

    #[test]
    fn periodic_timeouts_cannot_capture_the_fairness_turn_or_skip_a_ready_route() {
        let now = Instant::now();
        let open = open_deadlines(CUTS, 3270, 1630);
        for failed in 1..4 {
            for turn in 0..5 {
                let mut routes = Outbound { turn, ..Default::default() };
                let mut visited = [false; 120];
                // Keep every route pending, including healthy peers' work.
                // Exercise each possible alignment with the fifth turn.
                for _ in 0..300 {
                    let i = routes.next_at(now, 0, &[false; 120], open, |_, _| Ok(true)).unwrap().unwrap();
                    if i % 4 == failed {
                        routes.timed_out(i, now);
                    } else {
                        visited[i] = true;
                    }
                }
                for (i, seen) in visited.into_iter().enumerate() {
                    assert_eq!(seen, i % 4 != 0 && i % 4 != failed, "peer={failed} turn={turn} route={i}");
                }
            }
        }
    }

    #[test]
    fn sole_stalled_outbound_yields_to_queued_ingress_but_keeps_a_bounded_retry() {
        let now = Instant::now();
        let mut routes = Outbound::default();
        let open = [None, Some(CUTS[1]), None];
        let done = [false; 120];
        let first = routes.next(2, &done, open).unwrap();
        routes.timed_out(first, now);
        for _ in 0..BYPASS_TURNS {
            assert_eq!(routes.select(now, 2, &done, open, |_, _| Ok(true), || Ok(true)).unwrap(), None);
        }
        assert_eq!(routes.turn, 1);
        let probe = routes.select(now, 2, &done, open, |_, _| Ok(true), || panic!("retry due")).unwrap().unwrap();
        assert_eq!(probe % 4, 3);
        routes.timed_out(probe, now);
        let retry = routes.select(now, 2, &done, open, |_, _| Ok(true), || Ok(false)).unwrap().unwrap();
        assert_eq!(retry % 4, 3);
        assert_eq!(routes.turn, 3);
    }

    #[test]
    fn unavailable_alternative_does_not_waste_a_turn_or_reopen_a_cut() {
        let mut routes = Outbound::default();
        let mut done = [true; 120];
        let start = Instant::now();
        let panel = local_route_index(1, 1, 1, 3, 0);
        let exec = local_route_index(1, 0, 1, 2, 1);
        done[panel] = false;
        done[exec] = false;
        done[local_route_index(1, 0, 0, 1, 0)] = false;
        routes.timed_out(panel, start);
        let open = open_deadlines(CUTS, 3270, 1630);
        let mut probes = 0;
        let next = routes
            .next_at(start, 1, &done, open, |_, _| {
                probes += 1;
                Ok(false)
            })
            .unwrap();
        assert_eq!(next, Some(panel));
        assert_eq!((probes, routes.turn), (1, 1));
        routes.timed_out(panel, start);
        for (blue, daa) in [(3330, 1630), (3270, 1850)] {
            assert_eq!(routes.next_at(start, 1, &done, open_deadlines(CUTS, blue, daa), |_, _| Ok(false)).unwrap(), None);
        }
        assert_eq!(routes.turn, 1);
    }

    #[test]
    fn only_outbound_socket_timeouts_change_peer_scheduling() {
        struct Silent;
        impl Read for Silent {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::TimedOut.into())
            }
        }
        impl Write for Silent {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::TimedOut.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut routes = Outbound::default();
        let mut socket = Silent;
        assert!(routes.socket(None, &mut socket).read_exact(&mut [0]).is_err());
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::NotFound, io::ErrorKind::WouldBlock, io::ErrorKind::ConnectionRefused]
        {
            assert_eq!(routes.socket_result::<()>(Some(9), Err(kind.into())).unwrap_err().kind(), kind);
        }
        assert!(routes.retries.iter().all(Option::is_none));
        let timeout = io::ErrorKind::TimedOut;
        assert_eq!(routes.socket(Some(9), &mut socket).read_exact(&mut [0]).unwrap_err().kind(), timeout);
        assert_eq!(routes.socket(Some(14), &mut socket).write_all(&[0]).unwrap_err().kind(), timeout);
        assert_eq!(routes.socket_result::<()>(Some(11), Err(timeout.into())).unwrap_err().kind(), timeout);
        assert_eq!(routes.retries.map(|r| r.is_some()), [false, true, true, true]);
    }

    #[test]
    fn pending_earlier_inbound_gets_one_extra_turn_without_starving_later_work() {
        let mut routes = Outbound::default();
        let mut done = [true; 120];
        let open = [Some((417, 277)), Some((318, 285)), None];
        let inbound = local_route_index(2, 1, 1, 2, 4);
        let outbound = local_route_index(2, 0, 2, 3, 0);
        done[inbound] = false;
        done[outbound] = false;
        for turn in 0..10 {
            if turn % 5 != 4 {
                assert_eq!(routes.select(Instant::now(), 2, &done, open, |_, _| panic!(), || Ok(true)).unwrap(), None);
            }
            assert_eq!(routes.select(Instant::now(), 2, &done, open, |_, _| panic!(), || panic!()).unwrap(), Some(outbound));
        }
        // No connection queued, or already completed, or closed.
        assert_eq!(routes.next(2, &done, open), Some(outbound));
        done[inbound] = true;
        assert_eq!(routes.select(Instant::now(), 2, &done, open, |_, _| panic!(), || panic!()).unwrap(), Some(outbound));
        done[inbound] = false;
        let closed = [open[0], None, None];
        assert_eq!(routes.select(Instant::now(), 2, &done, closed, |_, _| panic!(), || panic!()).unwrap(), Some(outbound));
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
