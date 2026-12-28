//! Local scheduling only. A turn never changes the selected lease, round,
//! deadline, custody reservation or admission decision.
use super::{BTreeMap, Hash64};
use std::{collections::BTreeSet, io, thread};

// Lease consent has its own key-use journal. Allow one outstanding exchange
// alongside intake, never carry a thread or a selected view across polls.
pub(super) fn sources(
    both: bool,
    succession: impl FnOnce() -> io::Result<()> + Send,
    intake: impl FnOnce() -> io::Result<()>,
) -> (io::Result<()>, io::Result<()>) {
    if !both {
        return (succession(), intake());
    }
    let mut unstarted = Some(succession);
    let (exchange, job) = thread::scope(|scope| {
        let exchange = thread::Builder::new().name("tb1-lease".into()).spawn_scoped(scope, lease_task(&mut unstarted));
        let job = intake();
        let exchange = exchange.map(|worker| worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        (exchange, job)
    });
    (complete_succession(exchange, unstarted), job)
}

// A scoped thread does not inherit the holder's Tokio runtime. Capture
// its handle here and enter it only in the worker. spawn_scoped drops
// the task on failure, so borrow the poll until the thread starts.
fn lease_task<F>(slot: &mut Option<F>) -> impl FnOnce() -> io::Result<()> + Send + '_
where
    F: FnOnce() -> io::Result<()> + Send,
{
    let runtime = tokio::runtime::Handle::try_current().ok();
    move || {
        let _entered = runtime.as_ref().map(|handle| handle.enter());
        slot.take().expect("lease poll started twice")()
    }
}

// Only failure to create the thread leaves the whole poll untouched.
// A worker error (even WouldBlock) may follow a debit and must never retry.
fn complete_succession(
    exchange: io::Result<io::Result<()>>,
    unstarted: Option<impl FnOnce() -> io::Result<()>>,
) -> io::Result<()> {
    match exchange {
        Ok(result) => result,
        Err(error) => {
            let poll = unstarted.ok_or(error)?;
            super::super::timing::sample("lease_thread_fallback_count", 1);
            poll()
        }
    }
}

// All lanes have already run. An earlier wait must not mask a later
// corruption, and an error must never trigger another attempt here.
pub(super) fn combine<const N: usize>(lanes: [io::Result<()>; N]) -> io::Result<()> {
    let mut wait = Ok(());
    for result in lanes {
        if let Err(error) = result {
            if error.kind() != io::ErrorKind::WouldBlock {
                return Err(error);
            }
            if wait.is_ok() {
                wait = Err(error);
            }
        }
    }
    wait
}

/// Defer only a read-only snapshot wait, before consuming replies, signing,
/// reserving or sending. If no lease did work, preserve the original wait.
#[derive(Default)]
pub(super) struct LeaseReads(Option<io::Error>);

impl LeaseReads {
    pub(super) fn probe<T>(
        &mut self,
        snapshot: io::Result<T>,
        current: impl FnOnce() -> io::Result<()>,
        poll: impl FnOnce(&T) -> io::Result<bool>,
    ) -> io::Result<bool> {
        self.probe_with_reads(snapshot, current, |view, _| poll(view))
    }

    // Only call at a read boundary. A wait returned by the subsequent
    // action (including a request to a peer) always propagates directly.
    pub(super) fn defer(&mut self, error: io::Error, current: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        if error.kind() != io::ErrorKind::WouldBlock {
            return Err(error);
        }
        current()?;
        self.0.get_or_insert(error);
        Ok(())
    }

    pub(super) fn probe_with_reads<T>(
        &mut self,
        snapshot: io::Result<T>,
        current: impl FnOnce() -> io::Result<()>,
        poll: impl FnOnce(&T, &mut Self) -> io::Result<bool>,
    ) -> io::Result<bool> {
        match snapshot {
            Err(error) => {
                self.defer(error, current)?;
                Ok(false)
            }
            Ok(view) => {
                let acted = poll(&view, self)?;
                if acted {
                    self.0 = None;
                }
                Ok(acted)
            }
        }
    }

    pub(super) fn finish(self) -> io::Result<()> {
        self.0.map_or(Ok(()), Err)
    }
}

/// At a handover a retained lease can have no live rounds (e.g. Ready
/// waiting for a freeze). Allow one extra read in that case, never a
/// second transfer, reservation or signing attempt. Rotate by identity so
/// insertion or removal of a lease cannot repeatedly select the same row.
pub(super) fn visit(
    selected: &BTreeSet<Hash64>,
    last: &mut Option<Hash64>,
    mut poll: impl FnMut(Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    use std::ops::Bound::{Excluded, Unbounded};

    if selected.is_empty() {
        *last = None;
        return Ok(());
    }
    for _ in 0..selected.len().min(2) {
        let next = (*last).and_then(|prior| selected.range((Excluded(prior), Unbounded)).next());
        let Some(&lease) = next.or_else(|| selected.first()) else { break };
        *last = Some(lease);
        if poll(lease)? {
            break;
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Turns {
    leases: BTreeMap<Hash64, LeaseTurns>,
}

#[derive(Default)]
struct LeaseTurns {
    obligations: Option<Hash64>,
    preparations: Option<Hash64>,
    consecutive_obligations: u8,
    openings: [OpeningTurn; 2],
    routes: BTreeMap<Hash64, usize>,
}

// A pruned registration may need another holder's public opening.
// Rotate only the read order. Every key keeps its exact native seat and
// no partial roster can escape while any one of the four is missing.
#[derive(Clone, Copy, Default)]
pub(super) struct OpeningTurn(usize);

impl OpeningTurn {
    pub(super) fn load(
        self,
        mut read: impl FnMut(usize) -> io::Result<Option<[u8; 2592]>>,
    ) -> io::Result<Option<[[u8; 2592]; 4]>> {
        let mut keys = [[0; 2592]; 4];
        for offset in 0..keys.len() {
            let seat = (self.0 + offset) % keys.len();
            let Some(key) = read(seat)? else { return Ok(None) };
            keys[seat] = key;
        }
        Ok(Some(keys))
    }
}

impl Turns {
    // Advance before probing, even if the first missing seat ends the
    // turn. An inbound request or a socket continuation cannot rotate it.
    pub(super) fn next_opening(&mut self, lease: Hash64, purpose: usize) -> io::Result<OpeningTurn> {
        let next = self.leases.get_mut(&lease)
            .and_then(|state| state.openings.get_mut(purpose))
            .ok_or(io::ErrorKind::InvalidData)?;
        let first = *next;
        next.0 = (first.0 + 1) % 4;
        Ok(first)
    }

    pub(super) fn retain(&mut self, selected: &BTreeSet<Hash64>) {
        self.leases.retain(|lease, _| selected.contains(lease));
    }

    // Rotate by stable round identity, not by position in a changing snapshot.
    // The oldest cursor is just a hint; removal of its row must not stall work.
    pub(super) fn select(&mut self, lease: Hash64, rounds: impl Iterator<Item = (Hash64, bool)>) -> Option<(usize, Hash64, usize)> {
        self.select_available(lease, rounds, |_| true)
    }

    // A missing channel opening excludes its whole purpose for this probe.
    // Preserve the skipped rounds' peer cursors for when the source returns.
    pub(super) fn select_available(
        &mut self,
        lease: Hash64,
        rounds: impl Iterator<Item = (Hash64, bool)>,
        available: impl Fn(usize) -> bool,
    ) -> Option<(usize, Hash64, usize)> {
        let state = self.leases.entry(lease).or_default();
        let mut eligible = BTreeMap::new();
        for (index, (round, obligation)) in rounds.enumerate() {
            eligible.insert(round, (index, obligation));
        }
        state.routes.retain(|round, _| eligible.contains_key(round));
        eligible.retain(|_, (index, _)| available(*index));
        let next = |priority, last: Option<Hash64>| {
            eligible
                .iter()
                .filter(|(_, (_, duty))| *duty == priority)
                .map(|(&round, &(index, _))| (index, round))
                .min_by_key(|&(_, round)| (Some(round) <= last, round))
        };
        let due = next(true, state.obligations);
        let prep = next(false, state.preparations);
        // Spend at most one round per poll. A continuous series of frozen
        // releases gets the first two turns but cannot starve future Ready.
        let (index, round) = match (due, prep) {
            (Some(duty), Some(_)) if state.consecutive_obligations < 2 => {
                state.consecutive_obligations += 1;
                state.obligations = Some(duty.1);
                duty
            }
            (_, Some(preparation)) => {
                state.consecutive_obligations = 0;
                state.preparations = Some(preparation.1);
                preparation
            }
            (Some(duty), None) => {
                state.consecutive_obligations = 0;
                state.obligations = Some(duty.1);
                duty
            }
            (None, None) => return None,
        };
        Some((index, round, state.routes.get(&round).copied().unwrap_or_default()))
    }

    pub(super) fn advance(&mut self, lease: Hash64, round: Hash64, route: usize) {
        if let Some(state) = self.leases.get_mut(&lease) {
            state.routes.insert(round, route);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Hash64 as H;
    use super::*;

    #[test]
    fn missing_public_openings_rotate_per_lease_and_purpose_even_during_handover() {
        let [old, new] = [1, 2].map(H::from_u64_word);
        let mut turns = Turns::default();
        for lease in [old, new] {
            turns.select(lease, [(H::from_u64_word(3), false)].into_iter()).unwrap();
        }
        for first in [0, 1, 2, 3, 0] {
            for (lease, purpose) in [(old, 0), (new, 0), (old, 1), (new, 1)] {
                let mut requested = vec![];
                let keys = turns.next_opening(lease, purpose).unwrap().load(|seat| {
                    requested.push(seat);
                    Ok(None)
                }).unwrap();
                assert!(keys.is_none());
                assert_eq!(requested, [first]);
            }
        }
        turns.retain(&[new].into_iter().collect());
        assert!(turns.next_opening(old, 0).is_err());
        assert!(turns.next_opening(new, 2).is_err());
        assert_eq!(turns.next_opening(new, 1).unwrap().0, 1);
    }

    #[test]
    fn rotated_openings_keep_the_native_roster_and_cannot_hide_missing_or_bad_keys() {
        let mut visited = vec![];
        let keys = OpeningTurn(2).load(|seat| {
            visited.push(seat);
            Ok(Some([seat as u8; 2592]))
        }).unwrap().unwrap();
        assert_eq!(visited, [2, 3, 0, 1]);
        assert_eq!(keys.map(|key| key[0]), [0, 1, 2, 3]);
        for first in 0..4 {
            let mut requested = Vec::new();
            let missing = OpeningTurn(first).load(|seat| {
                if seat == 0 || seat == 3 {
                    requested.push(seat);
                    return Ok(None);
                }
                Ok(Some([seat as u8; 2592]))
            }).unwrap();
            assert!(missing.is_none());
            assert_eq!(requested, [if first == 0 { 0 } else { 3 }]);
            let bad = OpeningTurn(first).load(|seat| {
                if seat == 0 { return Err(io::ErrorKind::InvalidData.into()); }
                Ok(Some([seat as u8; 2592]))
            });
            assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn waiting_snapshot_yields_in_the_same_turn_and_gets_revisited() {
        let mut ids = [H::from_u64_word(1), H::from_u64_word(2)];
        ids.sort();
        let [old, new] = ids;
        let selected = BTreeSet::from(ids);
        let mut last = None;
        for waiting in [true, true, false] {
            let mut reads = LeaseReads::default();
            let mut actions = vec![];
            let mut inspected = vec![];
            visit(&selected, &mut last, |lease| {
                inspected.push(lease);
                let read = if lease == old && waiting { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(lease) };
                reads.probe(read, || Ok(()), |id| {
                    actions.push(*id);
                    Ok(true)
                })
            })
            .unwrap();
            reads.finish().unwrap();
            if waiting {
                assert_eq!(inspected, [old, new]);
                assert_eq!(actions, [new]);
            } else {
                assert_eq!(inspected, [old]);
                assert_eq!(actions, [old]);
            }
        }
    }

    #[test]
    fn snapshot_wait_never_crosses_a_stale_view_corruption_or_attempt() {
        let selected = BTreeSet::from([H::from_u64_word(1), H::from_u64_word(2)]);
        let wait = || io::Error::from(io::ErrorKind::WouldBlock);
        for (read, current, expected) in [
            (Err(wait()), Err(wait()), io::ErrorKind::WouldBlock),
            (Err(wait()), Err(io::ErrorKind::InvalidData.into()), io::ErrorKind::InvalidData),
            (Err(io::ErrorKind::InvalidData.into()), Ok(()), io::ErrorKind::InvalidData),
            (Ok(()), Ok(()), io::ErrorKind::WouldBlock),
        ] {
            let mut first = Some((read, current));
            let mut reads = LeaseReads::default();
            let error = visit(&selected, &mut None, |_| {
                let (read, current) = first.take().expect("must stop after one visit");
                reads.probe(read, || current, |_| Err(wait()))
            })
            .unwrap_err();
            assert_eq!(error.kind(), expected);
        }
    }

    #[test]
    fn idle_sibling_preserves_wait_and_later_hard_error_wins() {
        let mut reads = LeaseReads::default();
        let wait = |why: &'static str| io::Error::new(io::ErrorKind::WouldBlock, why);
        assert!(!reads.probe(Err(wait("snapshot")), || Ok(()), |_: &()| unreachable!()).unwrap());
        assert!(!reads.probe(Ok(()), || unreachable!(), |_| Ok(false)).unwrap());
        assert_eq!(combine([reads.finish(), Err(wait("another"))]).unwrap_err().to_string(), "snapshot");
        let hard = io::Error::new(io::ErrorKind::InvalidData, "invalid consent");
        assert_eq!(combine([Err(wait("pending")), Ok(()), Err(hard)]).unwrap_err().to_string(), "invalid consent");
        combine([Ok(()), Ok(())]).unwrap();
    }

    #[test]
    fn idle_predecessor_yields_to_preparation_without_a_second_action() {
        let mut last = None;
        let mut ids = [H::from_u64_word(1), H::from_u64_word(2)];
        ids.sort();
        let [old, new] = ids;
        let selected = BTreeSet::from([old, new]);
        let mut visited = vec![];
        visit(&selected, &mut last, |lease| {
            visited.push(lease);
            Ok(lease == new)
        })
        .unwrap();
        assert_eq!(visited, [old, new]);
        // Once a freeze arrives the previous lease still gets its turn.
        let error = visit(&selected, &mut last, |lease| {
            assert_eq!(lease, old);
            Err(io::ErrorKind::WouldBlock.into())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        visit(&selected, &mut last, |lease| {
            assert_eq!(lease, new);
            Ok(true)
        })
        .unwrap();
    }

    #[test]
    fn changing_lease_set_rotates_by_identity_and_bounds_empty_reads() {
        let mut ids = [H::from_u64_word(1), H::from_u64_word(2), H::from_u64_word(3)];
        ids.sort();
        let [a, b, c] = ids;
        let mut last = Some(a);
        let mut seen = vec![];
        for selected in [BTreeSet::from([b, c]), BTreeSet::from([a, b, c]), BTreeSet::from([a])] {
            visit(&selected, &mut last, |lease| {
                seen.push(lease);
                Ok(false)
            })
            .unwrap();
        }
        assert_eq!(seen, [b, c, a, b, a]);
        visit(&BTreeSet::new(), &mut last, |_| unreachable!()).unwrap();
        assert!(last.is_none());
    }

    #[tokio::test]
    async fn parallel_lease_connect_uses_the_holders_runtime_and_keeps_intake_independent() {
        use crate::palw_tb1_holder::successor_exchange::dial::{Dials, Wake};
        use std::time::Duration;

        let runtime = tokio::runtime::Handle::current().id();
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = server.local_addr().unwrap();
        let budget = Duration::from_secs(2);
        for parallel in [false, true] {
            let wake = Wake::default();
            let signal = wake.clone();
            let mut dials = tokio::task::spawn_blocking(move || {
                let caller = thread::current().id();
                let mut dials = Dials::<u64>::default();
                let (lease, job) = sources(
                    parallel,
                    || {
                        assert_eq!(thread::current().id() != caller, parallel);
                        assert_eq!(dials.preflight(1)?.id(), runtime);
                        dials.start_reserved(7, 1, address, budget, signal, None)?;
                        assert_eq!(dials.preflight(1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
                        Ok(())
                    },
                    || {
                        assert_eq!(thread::current().id(), caller);
                        Err(io::ErrorKind::WouldBlock.into())
                    },
                );
                lease.unwrap();
                assert_eq!(job.unwrap_err().kind(), io::ErrorKind::WouldBlock);
                dials
            }).await.unwrap();
            tokio::time::timeout(budget, wake.notified()).await.unwrap();
            assert!(dials.take(|id| id != 7).is_none());
            let connected = dials.take(|id| id == 7).unwrap();
            assert_eq!(connected.address, address);
            connected.stream(budget).unwrap();
            assert!(!dials.pending());
        }
    }

    #[test]
    fn failed_thread_creation_preserves_the_unstarted_lease_poll() {
        let mut calls = 0;
        let mut unstarted = Some(|| {
            calls += 1;
            Err(io::Error::other("lease read failed"))
        });
        // Reproduce the ownership effect of a rejected spawn without
        // exhausting OS threads. The rejected closure must not run.
        fn reject(_: impl FnOnce() -> io::Result<()>) -> io::Result<io::Result<()>> {
            Err(io::ErrorKind::WouldBlock.into())
        }
        let exchange = reject(lease_task(&mut unstarted));
        let error = complete_succession(exchange, unstarted).unwrap_err();
        assert_eq!(error.to_string(), "lease read failed");
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_started_lease_wait_is_never_retried_as_a_spawn_failure() {
        let wait = io::Error::new(io::ErrorKind::WouldBlock, "already reserved");
        let result = complete_succession(Ok(Err(wait)), Some(|| -> io::Result<()> { panic!("second lease attempt") }));
        assert_eq!(result.unwrap_err().to_string(), "already reserved");
    }

    #[test]
    fn absent_runtime_stops_before_a_finite_attempt_and_job_intake_still_runs() {
        use crate::palw_tb1_holder::successor_exchange::dial::Dials;

        for parallel in [true, false] {
            let mut spent = false;
            let mut intake = false;
            let (lease, job) = sources(
                parallel,
                || {
                    Dials::<u64>::default().preflight(2)?;
                    spent = true;
                    Ok(())
                },
                || {
                    intake = true;
                    Ok(())
                },
            );
            assert!(lease.is_err());
            job.unwrap();
            assert!(intake && !spent);
        }
    }

    #[test]
    fn waiting_for_successor_peers_cannot_prevent_job_intake() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (lease, job) = sources(
            true,
            move || {
                rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
                Err(io::ErrorKind::WouldBlock.into())
            },
            || {
                tx.send(()).unwrap();
                Ok(())
            },
        );
        assert_eq!(lease.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        job.unwrap();
        let (lease, job) = sources(true, || Ok(()), || Err(io::ErrorKind::WouldBlock.into()));
        lease.unwrap();
        assert_eq!(job.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn alternating_leases_visit_both_purposes_and_every_peer_after_failure() {
        let mut turns = Turns::default();
        let leases = [H::from_u64_word(1), H::from_u64_word(2)];
        let rounds = [(H::from_u64_word(3), true), (H::from_u64_word(4), true)];
        let mut attempts = BTreeSet::new();
        for _ in 0..6 {
            for lease in leases {
                let (_, round, route) = turns.select(lease, rounds.into_iter()).unwrap();
                // Even when the first peer is down it consumed a turn.
                turns.advance(lease, round, route + 1);
                assert!(attempts.insert((lease, round, route % 3)));
            }
        }
        assert_eq!(attempts.len(), 12);
        turns.retain(&BTreeSet::from([leases[1]]));
        assert_eq!(turns.leases.len(), 1);
        assert_eq!(turns.select(leases[0], rounds.into_iter()).unwrap().2, 0);
    }

    #[test]
    fn stalled_release_does_not_starve_another_job_or_lookahead() {
        let mut turns = Turns::default();
        let h = H::from_u64_word;
        let lease = h(1);
        let mut rounds = [(h(10), true), (h(11), true), (h(12), false), (h(13), false)];
        let mut attempts = BTreeMap::new();
        for i in 0..6 {
            rounds.reverse();
            let (index, round, _) = turns.select(lease, rounds.into_iter()).unwrap();
            assert_eq!(rounds[index], (round, i % 3 != 2));
            *attempts.entry(round).or_insert(0) += 1;
            turns.advance(lease, round, 1);
        }
        assert_eq!(attempts, BTreeMap::from([(h(10), 2), (h(11), 2), (h(12), 1), (h(13), 1)]));
        assert!(turns.select(lease, std::iter::empty()).is_none());
        assert!(turns.leases[&lease].routes.is_empty());
        assert_eq!(turns.select(lease, [(h(13), false)].into_iter()), Some((0, h(13), 0)));
    }
}
