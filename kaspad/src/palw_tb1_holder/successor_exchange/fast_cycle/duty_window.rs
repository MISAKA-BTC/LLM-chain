//! One selected round's immutable cut for a scheduling turn or reply.
//! A stable sink does not imply a stable candidate DAA. Carry no native state
//! or history reader into the socket worker, and never borrow a sibling's cut.
use super::{ConsensusApi, CycleSnapshotV1, FastCycleSnapshotV1, Hash64, RoundSnapshotV1, bad, io, view};
use kaspa_consensus_core::{
    palw_fast_final600::{ConsensusTimeMs, cycle::CyclePlanV1},
    palw_state_v2::fast_vss::{PublicationWindowV1, publication_window},
};

#[derive(Clone, Copy)]
pub(super) struct DutyWindow {
    tip: Hash64,
    epoch: u64,
    parent: u64,
    end: u64,
    fresh_until: u64,
    drain_through: u64,
    clock: ConsensusTimeMs,
    panel: Option<PublicationWindowV1>,
}

impl DutyWindow {
    pub(super) fn read(
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        authority: &super::authority::Authority,
    ) -> io::Result<Self> {
        // The worker mandate is separate from the lease. Moving the
        // candidate forward must neither open it before the selected parent
        // nor extend fresh work past expiry. Its drain bound is inclusive.
        authority.check_dispatch(snapshot.point.daa_score)?;
        let service = snapshot.lease.lease.original_service_until_exclusive_daa;
        let mut cut = Self {
            tip: snapshot.tip,
            epoch: snapshot.import_epoch,
            parent: snapshot.point.daa_score,
            end: cycle.review.as_ref().map_or(service, |s| service.min(s.original_deadline_daa)),
            fresh_until: authority.terms.expires_daa,
            drain_through: authority.terms.drain_until_daa,
            clock: snapshot.clock,
            panel: None,
        };
        // Review rounds expose their own Original in the snapshot. A reserved
        // independent PANEL instead belongs to its EXEC plan. Look up its paid
        // Original only after freeze, never during speculative preparation.
        let Some(freeze) = round.freeze else { return Ok(cut) };
        let plan = cycle.plan.as_ref().ok_or_else(|| bad("frozen duty lost its cycle plan"))?;
        // A listing round uses the original selected market grant; either
        // member can freeze. Apply its projected deadline on every retry.
        if plan.listing_pair().is_none() && (plan.version != CyclePlanV1::INDEPENDENT || freeze.purpose != 1) {
            return Ok(cut);
        }
        view::current(native, cut.tip, cut.epoch)?;
        native.palw_tb1_read_schedule_state(cut.tip, cut.tip, &mut |state| {
            if cut.panel.is_some()
                || snapshot.point.block != snapshot.tip
                || state.last_point() != Some(&snapshot.point)
                || freeze.round != round.round.id()
            {
                return Err(bad("selected publication differs from selected round or parent"));
            }
            let (actual, purpose) = state.fast_vss_round(freeze.round)?.ok_or_else(|| bad("missing selected publication"))?;
            if purpose != freeze.purpose
                || cycle.accepted.as_ref() != Some(&actual)
                || &actual.plan != plan
                || actual.plan.lease != snapshot.lease.id()
                || actual.reclaimed_at.is_some()
            {
                return Err(bad("selected publication differs from selected duty"));
            }
            cut.panel = Some(publication_window(state, &actual, &freeze)?);
            Ok(())
        })?;
        view::current(native, cut.tip, cut.epoch)?;
        if cut.panel.is_none() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(cut)
    }

    pub(super) fn candidate(&self, native: &dyn ConsensusApi) -> io::Result<Option<u64>> {
        let daa = native.get_virtual_daa_score();
        view::current(native, self.tip, self.epoch)?;
        if daa < self.parent || native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let valid = daa <= self.drain_through && daa < self.end && self.panel.is_none_or(|w| !w.expired(daa, self.clock));
        Ok(valid.then_some(daa))
    }

    pub(super) fn open(&self, native: &dyn ConsensusApi) -> io::Result<bool> {
        Ok(self.candidate(native)?.is_some())
    }

    /// A new socket attempt always consumes a new action. A suspended
    /// conversation resumes through check() with its previous debit.
    pub(super) fn fresh(&self, native: &dyn ConsensusApi) -> io::Result<bool> {
        Ok(self.candidate(native)?.is_some_and(|daa| daa < self.fresh_until))
    }

    /// Pass the very same checked value into the journal. Only its exact
    /// binding comparison can distinguish a retained packet from a new one.
    pub(super) fn debit_daa(&self, native: &dyn ConsensusApi) -> io::Result<u64> {
        self.candidate(native)?.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    pub(super) fn check(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        self.debit_daa(native).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{errors::pruning::PruningImportError, pruning::PruningImportSessionStateV1};

    struct Reader {
        tip: Hash64,
        epoch: u64,
        daa: u64,
    }
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 {
            self.tip
        }
        fn get_virtual_daa_score(&self) -> u64 {
            self.daa
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((PruningImportSessionStateV1 { epoch: self.epoch, ..Default::default() }, true))
        }
    }

    #[test]
    fn fresh_attempts_end_before_retained_dialogues_even_with_a_fixed_parent() {
        let mut api = Reader { tip: Hash64::from_u64_word(1), epoch: 5, daa: 9 };
        let window = DutyWindow {
            tip: api.tip, epoch: api.epoch, parent: 9, end: 30,
            fresh_until: 10, drain_through: 20, clock: ConsensusTimeMs(55), panel: None,
        };
        assert!(window.fresh(&api).unwrap());
        for daa in [10, 19, 20] {
            api.daa = daa;
            assert!(!window.fresh(&api).unwrap());
            assert_eq!(window.debit_daa(&api).unwrap(), daa);
            window.check(&api).unwrap();
            let closed = DutyWindow { end: daa, ..window };
            assert!(!closed.open(&api).unwrap());
        }
        api.daa = 21;
        assert!(!window.open(&api).unwrap());
        assert_eq!(window.debit_daa(&api).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        api.daa = 9;
        assert!(window.fresh(&api).unwrap());
    }

    #[test]
    fn candidate_change_during_selection_check_cannot_authorize_a_debit() {
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Moving(Reader, AtomicU64);
        impl ConsensusApi for Moving {
            fn get_sink(&self) -> Hash64 {
                self.1.store(10, Ordering::Relaxed);
                self.0.get_sink()
            }
            fn get_virtual_daa_score(&self) -> u64 { self.1.load(Ordering::Relaxed) }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
            fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
                self.0.pruning_import_status()
            }
        }
        let api = Moving(Reader { tip: Hash64::from_u64_word(1), epoch: 5, daa: 9 }, AtomicU64::new(9));
        let window = DutyWindow {
            tip: api.0.tip, epoch: api.0.epoch, parent: 9, end: 30,
            fresh_until: 10, drain_through: 20, clock: ConsensusTimeMs(55), panel: None,
        };
        assert_eq!(window.debit_daa(&api).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!window.fresh(&api).unwrap());
        assert_eq!(window.debit_daa(&api).unwrap(), 10);
    }

    #[test]
    fn candidate_reaches_original_between_writes_without_expiring_sibling() {
        let mut api = Reader { tip: Hash64::from_u64_word(1), epoch: 5, daa: 99 };
        let first = DutyWindow { tip: api.tip, epoch: api.epoch, parent: 98, end: 100, fresh_until: 150, drain_through: 200, clock: ConsensusTimeMs(55), panel: None };
        let next = DutyWindow { end: 102, ..first };
        first.check(&api).unwrap();
        for daa in [100, 101] {
            api.daa = daa;
            assert_eq!(first.check(&api).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            next.check(&api).unwrap();
        }
        api.daa = 102;
        assert!(!next.open(&api).unwrap());
        api.daa = 98;
        first.check(&api).unwrap();
        api.daa = 97;
        assert!(first.open(&api).is_err());
        api.daa = 99;
        api.epoch += 1;
        assert!(first.open(&api).is_err());
        api.epoch -= 1;
        api.tip = Hash64::from_u64_word(2);
        assert!(first.open(&api).is_err());
    }

    #[test]
    fn history_wait_or_elapsed_cut_can_yield_but_stale_selection_cannot() {
        use super::super::turns::LeaseReads;
        let api = Reader { tip: Hash64::from_u64_word(10), epoch: 7, daa: 100 };
        let expired = DutyWindow { tip: api.tip, epoch: api.epoch, parent: 99, end: 100, fresh_until: 150, drain_through: 200, clock: ConsensusTimeMs(55), panel: None };
        let live = DutyWindow { end: 101, ..expired };
        let mut windows = LeaseReads::default();
        let stable = || view::current(&api, api.tip, api.epoch);
        let wait = || Err::<DutyWindow, _>(io::Error::from(io::ErrorKind::WouldBlock));
        assert!(!windows.probe(wait(), stable, |_| panic!("no authority without a view")).unwrap());
        assert!(!windows.probe(Ok(expired), stable, |w| w.open(&api)).unwrap());
        assert!(windows.probe(Ok(live), stable, |w| w.open(&api)).unwrap());
        windows.finish().unwrap();

        let mut stale = LeaseReads::default();
        let changed = || view::current(&api, api.tip, api.epoch + 1);
        assert!(stale.probe(wait(), changed, |_| panic!("no stale reservation")).is_err());
        // A wait after the read can include a durable debit. Never retry it here.
        assert!(stale.probe(Ok(live), stable, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
