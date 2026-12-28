//! Negative preflight only. A current parent clock can rule out a slot,
//! never grant one. Keep no read guard, permit or signing decision.
use super::{Hash64, Interrupted, Owner, Publication, checked_generation};
use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::{UAI1_CARRIER_SLOT_MS_V1, schedule::SchedulePolicy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_round_producer) enum Status {
    OutsideOrigin,
    Protected,
    Ahead,
    Expired,
    NoControl,
    Unavailable,
    InWindow,
}

impl Status {
    pub(in crate::palw_round_producer) fn label(self) -> &'static str {
        match self {
            Self::OutsideOrigin => "outside-origin",
            Self::Protected => "protected",
            Self::Ahead => "ahead-of-clock",
            Self::Expired => "expired",
            Self::NoControl => "no-control",
            Self::Unavailable => "unavailable",
            Self::InWindow => "within-clock",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_round_producer) struct Sample {
    pub slot: Option<u64>,
    pub elapsed: Option<u64>,
    pub status: Status,
}

impl Sample {
    // Never reconstruct selected history for a diagnostic. A clock hold
    // is itself the bracketed decision. Other outcomes may only report the
    // sampled clock if the original publication is still current.
    pub(in crate::palw_round_producer) fn for_report(
        observed: Option<(Self, Publication)>,
        generation: impl FnOnce() -> Result<u64, Interrupted>,
    ) -> Option<Self> {
        let (sample, publication) = observed?;
        match sample.status {
            Status::Unavailable => None,
            Status::InWindow => publication.recheck(|| true, generation).ok().map(|_| sample),
            _ => Some(sample),
        }
    }

    pub(in crate::palw_round_producer) fn at(
        policy: &SchedulePolicy,
        genesis: u64,
        round: u64,
        load: impl FnOnce() -> Option<u64>,
    ) -> Self {
        let slot = policy.exec_round_slot(genesis, round);
        Self::classify(slot, |s| policy.exec_slot(s), policy.permit_lifetime_slots, load, |ms| policy.control_slot(ms).is_some())
    }

    fn classify(
        slot: Option<u64>,
        executable: impl FnOnce(u64) -> bool,
        lifetime: u64,
        load: impl FnOnce() -> Option<u64>,
        control: impl FnOnce(u64) -> bool,
    ) -> Self {
        let mut elapsed = None;
        let status = match slot {
            None => Status::OutsideOrigin,
            Some(s) if !executable(s) => Status::Protected,
            Some(s) => {
                elapsed = load();
                match elapsed {
                    None => Status::Unavailable,
                    Some(ms) => match (ms / UAI1_CARRIER_SLOT_MS_V1).checked_sub(s) {
                        None => Status::Ahead,
                        Some(age) if age > lifetime => Status::Expired,
                        Some(_) if !control(ms) => Status::NoControl,
                        Some(_) => Status::InWindow,
                    },
                }
            }
        };
        Self { slot, elapsed, status }
    }
}

pub(in crate::palw_round_producer) enum Lookup<T> {
    Held(Sample),
    Checked(T, Sample),
}

struct Reading {
    owner: Owner,
    parent: Hash64,
    daa: u64,
    publication: Publication,
    elapsed: u64,
}

#[derive(Default)]
pub(in crate::palw_round_producer) struct Clock(Option<Reading>, Option<(Hash64, u64, Publication)>);

impl Clock {
    // Diagnostic only. Evict once per stalled publication, so the next
    // eligible poll re-reads history under the usual generation checks.
    // Never add I/O to protected slots or relax a permit check.
    pub(in crate::palw_round_producer) fn monitor(
        &mut self, origin: u64, observed: u64, limit: u64,
    ) -> Option<u64> {
        let r = self.0.as_ref()?;
        let key = (r.parent, r.daa, r.publication);
        if self.1 == Some(key) {
            return None;
        }
        self.1 = None;
        let idle = observed.checked_sub(origin.checked_add(r.elapsed)?)?;
        if idle <= limit {
            return None;
        }
        self.1 = Some(key);
        self.0 = None;
        Some(idle)
    }

    // One worker owns the cache. Only keep a sample after the complete
    // parent/DAA/owner/generation check. A failed read evicts the old key.
    pub(in crate::palw_round_producer) fn lookup<T>(
        &mut self,
        owner: Owner,
        parent: Hash64,
        daa: u64,
        mut live: impl FnMut() -> bool,
        mut generation: impl FnMut() -> Result<u64, Interrupted>,
        sample: impl FnOnce(Option<u64>) -> Sample,
        read: impl FnOnce() -> T,
    ) -> Result<(Lookup<T>, Publication), Interrupted> {
        let prior = self.0.take().filter(|r| r.parent == parent && r.daa == daa && r.owner.ptr_eq(&owner));
        let publication = Publication(checked_generation(&mut live, &mut generation)?);
        let cached = prior.as_ref().filter(|r| r.publication == publication).map(|r| r.elapsed);
        // With a matching cached value Sample::at only does local calendar
        // arithmetic. Share its opening check with the permit read instead
        // of reading the IBD stores and sink twice before the same I/O.
        // On a miss, the clock may itself have loaded selected history, so
        // recheck the publication between the two reads. Holds always need
        // a closing check since no permit read will follow them.
        let clock = sample(cached);
        if clock.status != Status::InWindow || cached.is_none() || cached != clock.elapsed {
            publication.recheck(&mut live, &mut generation)?;
        } else if !live() {
            return Err(Interrupted::Expired);
        }
        let outcome = match clock.status {
            Status::Unavailable => return Err(Interrupted::MissingPermitView),
            Status::InWindow => {
                // A cached clock never substitutes for fresh permissions.
                // Discard the entire result if the read straddles a change.
                let result = read();
                publication.recheck(live, generation)?;
                Lookup::Checked(result, clock)
            }
            _ => Lookup::Held(clock),
        };
        self.0 = clock
            .elapsed
            .map(|elapsed| Reading { owner, parent, daa, publication, elapsed })
            .or_else(|| prior.filter(|r| r.publication == publication));
        Ok((outcome, publication))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ConsensusApi, Dispatch, read_current};
    use super::*;
    use std::{cell::Cell, sync::Arc};

    fn owner() -> Arc<dyn ConsensusApi> {
        struct Ledger;
        impl ConsensusApi for Ledger {}
        Arc::new(Ledger)
    }

    fn at(slot: u64, elapsed: Option<u64>) -> Sample {
        Sample::classify(Some(slot), |_| true, 2, || elapsed, |_| true)
    }

    #[test]
    fn stalled_clock_forces_one_fresh_lookup_without_granting_a_permit() {
        let ledger = owner();
        let mut memo = Clock::default();
        for (generation, now, expected_cache, warning) in [
            (1, 7999, None, None),
            (1, 248000, Some(7000), None),
            (1, 248001, Some(7000), Some(240001)),
            (1, 248002, None, None),
            (1, 248003, Some(7000), None),
            (2, 248004, None, Some(240004)),
        ] {
            let (result, _) = memo.lookup(
                Arc::downgrade(&ledger), Hash64::from_u64_word(1), 4, || true, || Ok(generation),
                |cached| {
                    assert_eq!(cached, expected_cache);
                    at(8, Some(7000))
                },
                || panic!("a local timeout cannot grant an ahead-of-clock slot"),
            ).unwrap();
            assert!(matches!(result, Lookup::Held(_)));
            assert_eq!(memo.monitor(1000, now, 240000), warning);
        }
    }

    #[test]
    fn schedule_exclusions_skip_clock_io_and_lifetime_is_inclusive() {
        for (slot, expected) in [(None, Status::OutsideOrigin), (Some(7), Status::Protected)] {
            let held = Sample::classify(slot, |_| false, 2, || panic!(), |_| panic!());
            assert_eq!(held, Sample { slot, elapsed: None, status: expected });
        }
        assert_eq!(at(7, None).status, Status::Unavailable);
        assert_eq!(at(7, Some(6999)).status, Status::Ahead);
        assert_eq!(at(7, Some(7000)).status, Status::InWindow);
        assert_eq!(at(7, Some(9999)).status, Status::InWindow);
        assert_eq!(at(7, Some(10000)).status, Status::Expired);
        assert_eq!(Sample::classify(Some(7), |_| true, 2, || Some(7000), |_| false).status, Status::NoControl);
    }

    #[test]
    fn checked_poll_reports_only_the_original_clock_without_reopening_history() {
        let ledger = owner();
        let mut memo = Clock::default();
        let mut reads = 0;
        for (generation, elapsed) in [(1, 7150), (2, 7400)] {
            let (result, publication) = memo
                .lookup(
                    Arc::downgrade(&ledger),
                    Hash64::from_u64_word(1),
                    4,
                    || true,
                    || Ok(generation),
                    |cached| {
                        assert_eq!(cached, None);
                        reads += 1;
                        at(7, Some(elapsed))
                    },
                    || None::<u64>,
                )
                .unwrap();
            let Lookup::Checked(None, sample) = result else { panic!("expected a completed lookup") };
            let observed = Some((sample, publication));
            assert_eq!(Sample::for_report(observed, || Ok(generation)), Some(at(7, Some(elapsed))));
            for changed in [Ok(generation + 1), Err(Interrupted::Parent), Err(Interrupted::Daa), Err(Interrupted::Unavailable)] {
                assert_eq!(Sample::for_report(observed, || changed), None);
            }
        }
        assert_eq!(reads, 2);
    }

    #[test]
    fn held_and_failed_polls_never_sample_a_later_publication_for_diagnostics() {
        let (_, publication) = read_current(|| true, || Ok(1), |_| ()).unwrap();
        let later = || -> Result<u64, Interrupted> { panic!("unexpected second publication sample") };
        let held = at(7, Some(6000));
        assert_eq!(Sample::for_report(Some((held, publication)), later), Some(held));
        assert_eq!(Sample::for_report(Some((at(7, None), publication)), later), None);
        assert_eq!(Sample::for_report(None, later), None);
    }

    #[test]
    fn reuse_only_the_clock_for_the_exact_owner_parent_daa_and_publication() {
        let h = Hash64::from_u64_word;
        let (a, b) = (owner(), owner());
        let mut memo = Clock::default();
        let reads = Cell::new(0);
        let permits = Cell::new(0);
        for (source, tip, daa, version, slot, expected) in [
            (&a, 1, 4, 6, 8, 1),
            (&a, 1, 4, 6, 9, 1),
            (&a, 2, 4, 6, 9, 2),
            (&a, 2, 5, 6, 9, 3),
            (&a, 2, 5, 7, 9, 4),
            (&b, 2, 5, 7, 9, 5),
            (&b, 2, 5, 7, 10, 5),
        ] {
            let (result, _) = memo
                .lookup(
                    Arc::downgrade(source),
                    h(tip),
                    daa,
                    || true,
                    || Ok(version),
                    |cached| {
                        at(
                            slot,
                            cached.or_else(|| {
                                reads.set(reads.get() + 1);
                                Some(if Arc::ptr_eq(source, &b) { 10_000 } else { 7000 })
                            }),
                        )
                    },
                    || permits.set(permits.get() + 1),
                )
                .unwrap();
            assert_eq!(reads.get(), expected);
            assert_eq!(matches!(result, Lookup::Checked((), _)), Arc::ptr_eq(source, &b));
        }
        assert_eq!(permits.get(), 2);
    }

    #[test]
    fn cached_clock_brackets_each_permit_once_and_never_reuses_the_result() {
        let ledger = owner();
        let mut memo = Clock::default();
        let parent = Hash64::from_u64_word(3);
        let version = Cell::new(5);
        let permits = Cell::new(0);
        // Cold, cached on the next slot, cached but outside the clock,
        // changed during the permit, then cold again on the new publication.
        for (slot, hit, checks, changed, count) in
            [(7, false, 3, false, 1), (8, true, 2, false, 2), (10, true, 2, false, 2), (9, true, 2, true, 3), (9, false, 3, false, 4)]
        {
            let mut reads = 0;
            let result = memo.lookup(
                Arc::downgrade(&ledger),
                parent,
                2,
                || true,
                || {
                    reads += 1;
                    Ok(version.get())
                },
                |cached| {
                    assert_eq!(cached, hit.then_some(9000));
                    at(slot, Some(cached.unwrap_or(9000)))
                },
                || {
                    permits.set(permits.get() + 1);
                    if changed {
                        version.set(version.get() + 1);
                    }
                    permits.get()
                },
            );
            assert_eq!(reads, checks);
            assert_eq!(permits.get(), count);
            if changed {
                assert_eq!(result.err(), Some(Interrupted::Publication));
                assert!(memo.0.is_none());
            } else if slot == 10 {
                assert!(matches!(result, Ok((Lookup::Held(Sample { status: Status::Ahead, .. }), _))));
            } else {
                assert!(matches!(result, Ok((Lookup::Checked(n, _), _)) if n == count));
            }
        }
    }

    #[test]
    fn cached_classification_cannot_outlive_the_local_deadline() {
        let ledger = owner();
        let mut memo = Clock::default();
        let parent = Hash64::from_u64_word(1);
        let live = Cell::new(true);
        memo.lookup(Arc::downgrade(&ledger), parent, 8, || true, || Ok(1), |_| at(7, Some(8000)), || ()).unwrap();
        let result = memo.lookup(
            Arc::downgrade(&ledger),
            parent,
            8,
            || live.get(),
            || Ok(1),
            |cached| {
                assert_eq!(cached, Some(8000));
                live.set(false);
                at(8, cached)
            },
            || panic!("permit read after the deadline"),
        );
        assert_eq!(result.err(), Some(Interrupted::Expired));
        assert!(memo.0.is_none());
    }

    #[test]
    fn stale_clock_and_missing_clock_cannot_become_a_refusal_or_start_a_permit_lookup() {
        let ledger = owner();
        let mut memo = Clock::default();
        for (elapsed, version, reason) in [
            (None, 1, Interrupted::MissingPermitView),
            (Some(6000), 2, Interrupted::Publication),
            (Some(7000), 2, Interrupted::Publication),
        ] {
            let mut versions = [1, version].into_iter();
            let result = memo.lookup(
                Arc::downgrade(&ledger),
                Hash64::default(),
                8,
                || true,
                || Ok(versions.next().unwrap()),
                |_| at(7, elapsed),
                || panic!("stale clock"),
            );
            assert_eq!(result.err(), Some(reason));
            assert!(memo.0.is_none());
        }
        let live = Cell::new(true);
        let result = memo.lookup(
            Arc::downgrade(&ledger),
            Hash64::default(),
            8,
            || live.get(),
            || Ok(1),
            |_| {
                live.set(false);
                at(7, Some(7000))
            },
            || panic!("expired before lookup"),
        );
        assert_eq!(result.err(), Some(Interrupted::Expired));
        assert!(memo.0.is_none());
        live.set(true);
        let result = memo.lookup(
            Arc::downgrade(&ledger),
            Hash64::default(),
            8,
            || live.get(),
            || Ok(1),
            |_| at(7, Some(7000)),
            || live.set(false),
        );
        assert_eq!(result.err(), Some(Interrupted::Expired));
        assert!(memo.0.is_none());
    }

    #[test]
    fn a_held_round_can_use_the_next_parent_without_restarting_the_budget() {
        let ledger = owner();
        let mut memo = Clock::default();
        let mut dispatch = Dispatch::default();
        let h = Hash64::from_u64_word;
        let start = std::time::Instant::now();
        assert!(dispatch.poll(h(1), 9, 7, 6, (0, 0, 0)));
        let end = dispatch.limit_deadline(start, 7100);
        let (first, _) = memo
            .lookup(Arc::downgrade(&ledger), h(1), 9, || true, || Ok(1), |_| at(7, Some(6000)), || panic!("ahead of clock"))
            .unwrap();
        assert!(matches!(first, Lookup::Held(Sample { status: Status::Ahead, .. })));
        assert!(!dispatch.poll(h(1), 9, 7, 6, (1, 1, 1)));
        assert!(dispatch.poll(h(2), 9, 7, 6, (1, 1, 1)));
        assert_eq!(dispatch.wake(), "new-view");
        assert_eq!(dispatch.reads(), 2);
        assert_eq!(dispatch.limit_deadline(end, 7200), end);
        let (next, _) = memo
            .lookup(
                Arc::downgrade(&ledger),
                h(2),
                9,
                || true,
                || Ok(1),
                |cached| {
                    assert_eq!(cached, None);
                    at(7, Some(7000))
                },
                || None::<u64>,
            )
            .unwrap();
        assert!(matches!(next, Lookup::Checked(None, _)));
    }
}
