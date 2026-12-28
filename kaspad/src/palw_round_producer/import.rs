//! The producer uses an unguarded session across polls, template work and
//! nonce search. An import may finish between two identical sink reads.
use super::Interrupted;
use kaspa_consensus_core::api::ConsensusApi;
use std::sync::Weak;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ImportEpoch(Option<u64>);

impl ImportEpoch {
    pub(super) fn capture(api: &dyn ConsensusApi, tracked: bool) -> Result<Self, Interrupted> {
        if api.is_consensus_in_transitional_ibd_state() {
            return Err(Interrupted::Unavailable);
        }
        // Networks without a configured realtime producer or a public cut
        // retain their original startup check. They never use selected_generation.
        if !tracked {
            return Ok(Self(None));
        }
        Self::read(api)
    }

    fn read(api: &dyn ConsensusApi) -> Result<Self, Interrupted> {
        let (state, stable, anticone) = api.checked_pruning_import_v1().map_err(|_| Interrupted::Unavailable)?;
        if !stable || !anticone || state.active.is_some() || state.utxos_started || state.utxos_imported {
            return Err(Interrupted::Unavailable);
        }
        Ok(Self(Some(state.epoch)))
    }

    pub(super) fn confirm(self, api: &dyn ConsensusApi) -> Result<(), Interrupted> {
        if self.0.is_none() {
            return Err(Interrupted::Unavailable);
        }
        if Self::read(api)? != self {
            return Err(Interrupted::Publication);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct ImportWatch(Option<(Weak<dyn ConsensusApi>, ImportEpoch)>);

impl ImportWatch {
    pub(super) fn changed(&mut self, owner: Weak<dyn ConsensusApi>, epoch: ImportEpoch) -> bool {
        if epoch.0.is_none() {
            return false;
        }
        let changed = self.0.as_ref().is_some_and(|(previous, prior)| !previous.ptr_eq(&owner) || *prior != epoch);
        self.0 = Some((owner, epoch));
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        LegacyScan, ReservationError, ScheduleCheck,
        realtime::{self, Dispatch, Production, Recent},
    };
    use super::*;
    use kaspa_consensus_core::{
        BlockHash,
        errors::consensus::{ConsensusError, ConsensusResult},
        pruning::{PruningImportSessionStateV1, PruningImportSessionV1},
    };
    use std::sync::{Arc, Mutex};

    struct Reader {
        state: Mutex<PruningImportSessionStateV1>,
        stable: bool,
        anticone: bool,
        transitional: bool,
        unreadable: bool,
    }

    fn reader() -> Reader {
        Reader {
            state: Mutex::new(PruningImportSessionStateV1 { epoch: 4, ..Default::default() }),
            stable: true,
            anticone: true,
            transitional: false,
            unreadable: false,
        }
    }

    impl ConsensusApi for Reader {
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            self.transitional
        }
        fn checked_pruning_import_v1(&self) -> ConsensusResult<(PruningImportSessionStateV1, bool, bool)> {
            if self.unreadable {
                return Err(ConsensusError::GeneralOwned("missing import marker".into()));
            }
            Ok((self.state.lock().unwrap().clone(), self.stable, self.anticone))
        }
    }

    #[test]
    fn incomplete_or_unknown_import_never_pins_a_permit() {
        for api in [
            Reader { transitional: true, ..reader() },
            Reader { anticone: false, ..reader() },
            Reader { stable: false, ..reader() },
            Reader { unreadable: true, ..reader() },
        ] {
            assert_eq!(ImportEpoch::capture(&api, true), Err(Interrupted::Unavailable));
        }
        let api = reader();
        let epoch = ImportEpoch::capture(&api, true).unwrap();
        let active = PruningImportSessionV1 { point: BlockHash::from_u64_word(2), epoch: 4 };
        for (session, started, imported) in [(Some(active), false, false), (None, true, false), (None, false, true)] {
            *api.state.lock().unwrap() =
                PruningImportSessionStateV1 { epoch: 4, active: session, utxos_started: started, utxos_imported: imported };
            assert_eq!(epoch.confirm(&api), Err(Interrupted::Unavailable));
        }
        let legacy = ImportEpoch::capture(&Reader { unreadable: true, ..reader() }, false).unwrap();
        assert_eq!(legacy.confirm(&reader()), Err(Interrupted::Unavailable));
    }

    #[test]
    fn same_parent_import_discards_unsigned_work_and_never_reopens_a_writing_slot() {
        let api = reader();
        let epoch = ImportEpoch::capture(&api, true).unwrap();
        let generation = || epoch.confirm(&api).map(|()| 9);
        let (_, publication) = realtime::read_current(|| true, generation, |_| ()).unwrap();
        let changed = ScheduleCheck::realtime(
            Some(publication),
            || true,
            generation,
            || true,
            || {
                api.state.lock().unwrap().epoch += 1;
                Some(true)
            },
        );
        assert_eq!(changed, ScheduleCheck::Interrupted(Interrupted::Publication));
        assert!(matches!(changed.before_write(true, None), Err(ReservationError::BeforeWrite(Interrupted::Publication))));
        assert!(changed.after_write(None).is_err());
        // A signed hand-off has no new wall-clock gate, but still needs the
        // original import and cannot use a freshly resolved identical grant.
        assert_eq!(ScheduleCheck::realtime(None, || false, generation, || true, || panic!()), changed);
        let scan = LegacyScan { tip: BlockHash::default(), daa: 4, generation: 9 };
        assert_eq!(scan.grant(scan.tip, generation, || panic!()), changed);
    }

    #[test]
    fn import_watch_invalidates_same_owner_and_replaced_owner_even_with_equal_epoch() {
        let first: Arc<dyn ConsensusApi> = Arc::new(reader());
        let other: Arc<dyn ConsensusApi> = Arc::new(reader());
        let mut watch = ImportWatch::default();
        assert!(!watch.changed(Arc::downgrade(&first), ImportEpoch(Some(4))));
        assert!(!watch.changed(Arc::downgrade(&first), ImportEpoch(Some(4))));
        assert!(watch.changed(Arc::downgrade(&first), ImportEpoch(Some(5))));
        assert!(watch.changed(Arc::downgrade(&other), ImportEpoch(Some(5))));
    }

    #[test]
    fn import_wake_shares_the_deadline_read_budget_and_signed_high_water_mark() {
        let mut dispatch = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 7;
        let tip = BlockHash::from_u64_word(5);
        let arrivals = (0, 0, 0);
        let start = std::time::Instant::now();
        assert!(dispatch.poll(tip, 10, 8, last, arrivals));
        let end = dispatch.limit_deadline(start, 8000);
        for count in 2..=5 {
            dispatch.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last);
            dispatch.import_changed(&mut recent);
            assert!(dispatch.poll(tip, 10, 8, last, arrivals));
            assert_eq!(dispatch.reads(), count);
            assert_eq!(dispatch.limit_deadline(end, 8000), end);
        }
        dispatch.finish(&Ok(Production::DeferredUnsigned), arrivals, &mut recent, &mut last);
        dispatch.import_changed(&mut recent);
        assert!(!dispatch.poll(tip, 10, 8, last, arrivals));
        assert!(dispatch.poll(tip, 10, 9, last, arrivals));
        dispatch.finish(&Err("uncertain write".into()), arrivals, &mut recent, &mut last);
        dispatch.import_changed(&mut recent);
        assert_eq!(last, 9);
        assert!(!dispatch.poll(tip, 10, 9, last, arrivals));
    }
}
