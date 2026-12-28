//! A pending epoch-start transaction is not a second source of authority.
//! Reopen the selected original at dispatch, including offline reannouncement.
pub(super) mod replicas;
use super::handover_votes;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::common_role::{
        RoleSource,
        handover::{TAG, authorization::OPENING_BYTES},
    },
};
use kaspa_consensusmanager::ConsensusProxy;
use kaspa_mining::manager::LocalTransactionSubmissionGuard;
use std::{
    io,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StartClock {
    tip: Hash64,
    import: u64,
    blue: u64,
    daa: u64,
    publication: u64,
}

impl StartClock {
    pub(super) fn read(native: &dyn ConsensusApi, tip: Hash64, import: u64, daa: u64) -> io::Result<Self> {
        let publication = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        handover_votes::current(native, tip, import)?;
        let (blue, candidate) = native.palw_tb1_candidate_clock(tip)?;
        if candidate != daa || native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        handover_votes::current(native, tip, import)?;
        if native.palw_producer_read_generation_v1() != Some(publication) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(Self { tip, import, blue, daa, publication })
    }

    pub(super) fn check(self, native: &dyn ConsensusApi) -> io::Result<()> {
        if Self::read(native, self.tip, self.import, self.daa)? != self {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

// Created on the same owned consensus session that performs the journal
// checks. Never persist this local observation or use it for another payload.
pub(in crate::palw_tb1_holder) struct StartDispatch {
    opening: Option<(StartClock, Vec<u8>)>,
}

impl StartDispatch {
    pub(in crate::palw_tb1_holder) async fn read(
        session: &ConsensusProxy,
        tip: Hash64,
        import: u64,
        daa: u64,
        payload: &[u8],
    ) -> io::Result<Option<Self>> {
        if !payload.starts_with(TAG) {
            return Ok(Some(Self { opening: None }));
        }
        if payload.len() != TAG.len() + 64 + OPENING_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid retained TB1 epoch start length"));
        }
        let payload = payload.to_vec();
        // Receipt replay can touch storage and verify the predecessor votes.
        // It must run outside the holder lock and outside the async executor.
        session
            .clone()
            .spawn_blocking(move |native| {
                let clock = StartClock::read(native, tip, import, daa)?;
                Self::reopen(native, clock, payload, || {
                    let Some(RoleSource::Common(source)) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
                    // Same native checks as initial preparation: certified opening,
                    // unused shared restart slot (when adopted), all four funded
                    // duties, time windows and the available stage allocation.
                    native.palw_tb1_epoch_start_payload(tip, source.assignment)
                })
            })
            .await
    }

    fn reopen(
        native: &dyn ConsensusApi,
        clock: StartClock,
        payload: Vec<u8>,
        selected: impl FnOnce() -> io::Result<Option<Vec<u8>>>,
    ) -> io::Result<Option<Self>> {
        let original = selected()?;
        clock.check(native)?;
        // A different opening can be legitimate on another branch. Retain
        // the old signature and retry only on a matching selected view.
        if original.as_deref() != Some(payload.as_slice()) {
            return Ok(None);
        }
        Ok(Some(Self { opening: Some((clock, payload)) }))
    }

    // A queued validation can outlive both the journal check and the caller's
    // timeout. Only compare the immutable view under the mempool write lock.
    pub(in crate::palw_tb1_holder) fn submission_guard(
        &self,
        current: impl Fn(&dyn ConsensusApi) -> bool + Clone + Send + 'static,
    ) -> Option<LocalTransactionSubmissionGuard> {
        let clock = self.opening.as_ref()?.0;
        let deadline = Instant::now() + Duration::from_secs(2);
        Some(Box::new(move |api| {
            if Instant::now() >= deadline || !current(api) {
                return Err("expired TB1 start submission".into());
            }
            clock.check(api).map_err(|e| e.to_string())?;
            let current = current.clone();
            Ok(Box::new(move |api| {
                if Instant::now() >= deadline
                    || !current(api)
                    || api.palw_producer_read_generation_v1() != Some(clock.publication)
                    || api.get_sink() != clock.tip
                    || api.palw_producer_read_generation_v1() != Some(clock.publication)
                {
                    return Err("stale TB1 start before mempool insertion".into());
                }
                Ok(())
            }))
        }))
    }

    pub(in crate::palw_tb1_holder) fn check(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        daa: u64,
        payload: &[u8],
    ) -> io::Result<()> {
        match &self.opening {
            None if !payload.starts_with(TAG) => Ok(()),
            Some((clock, selected))
                if (clock.tip, clock.import, clock.daa) == (tip, import, daa) && selected.as_slice() == payload =>
            {
                clock.check(native)
            }
            _ => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{errors::pruning::PruningImportError, pruning::PruningImportSessionStateV1};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

    #[derive(Default)]
    struct View {
        generation: AtomicU64,
        blue: AtomicU64,
        daa: AtomicU64,
        importing: AtomicBool,
    }
    impl ConsensusApi for View {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(21)
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            self.importing.load(SeqCst)
        }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((Default::default(), true))
        }
        fn get_virtual_daa_score(&self) -> u64 {
            self.daa.load(SeqCst)
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(SeqCst))
        }
        fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> {
            Ok((self.blue.load(SeqCst), self.get_virtual_daa_score()))
        }
    }
    fn capture(view: &View) -> StartClock {
        StartClock::read(view, view.get_sink(), view.pruning_import_status().unwrap().0.epoch, view.get_virtual_daa_score()).unwrap()
    }
    fn packet() -> Vec<u8> {
        let mut bytes = TAG.to_vec();
        bytes.resize(TAG.len() + 64 + OPENING_BYTES, 1);
        bytes
    }

    #[test]
    fn reannouncement_needs_the_same_selected_opening_after_recovery_or_rollback() {
        let view = View::default();
        let original = packet();
        let mut other = original.clone();
        other[TAG.len() + 64] ^= 1;
        // The selected reader returns no opening in a gap or after one-shot consumption.
        for (daa, selected, eligible) in [
            (8, Some(original.clone()), true),
            (9, None, false),
            (10, Some(original.clone()), true),
            (11, None, false),
            (10, Some(other.clone()), false),
            (10, Some(original.clone()), true),
        ] {
            view.daa.store(daa, SeqCst);
            view.generation.fetch_add(1, SeqCst);
            let clock = capture(&view);
            let result = StartDispatch::reopen(&view, clock, original.clone(), || Ok(selected)).unwrap();
            assert_eq!(result.is_some(), eligible);
            if let Some(start) = result {
                assert!(start.check(&view, clock.tip, clock.import, daa, &original).is_ok());
                assert!(start.check(&view, clock.tip, clock.import, daa, &other).is_err());
                assert!(start.check(&view, clock.tip, clock.import + 1, daa, &original).is_err());
                assert!(start.check(&view, Hash64::default(), clock.import, daa, &original).is_err());
            }
        }
    }

    #[test]
    fn a_changed_publication_during_start_replay_never_authorizes_a_send() {
        let view = View::default();
        let clock = capture(&view);
        let read = StartDispatch::reopen(&view, clock, packet(), || {
            view.generation.fetch_add(2, SeqCst);
            Ok(Some(packet()))
        });
        assert!(matches!(read,Err(e) if e.kind()==io::ErrorKind::WouldBlock));
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::WouldBlock] {
            let read = StartDispatch::reopen(&view, capture(&view), packet(), || Err(kind.into()));
            assert!(matches!(read,Err(e) if e.kind()==kind));
        }
    }

    #[test]
    fn queued_start_cannot_cross_a_consensus_replacement_or_candidate_change() {
        let view = View::default();
        let start = StartDispatch::reopen(&view, capture(&view), packet(), || Ok(Some(packet()))).unwrap().unwrap();
        let current = std::sync::Arc::new(AtomicBool::new(true));
        let live = current.clone();
        let guard = start.submission_guard(move |_| live.load(SeqCst)).unwrap();
        let pin = guard(&view).unwrap();
        assert!(pin(&view).is_ok());
        current.store(false, SeqCst);
        assert!(pin(&view).is_err());
        assert!(guard(&view).is_err());
        current.store(true, SeqCst);
        view.generation.fetch_add(2, SeqCst);
        assert!(pin(&view).is_err());
        assert!(guard(&view).is_err());
        assert!(StartDispatch { opening: None }.submission_guard(|_| true).is_none());
    }

    #[test]
    fn an_epoch_start_is_rechecked_after_the_send_journal_sync() {
        let view = View::default();
        let clock = capture(&view);
        let start = StartDispatch::reopen(&view, clock, packet(), || Ok(Some(packet()))).unwrap().unwrap();
        let valid = || start.check(&view, clock.tip, clock.import, clock.daa, &packet()).is_ok();
        assert!(valid());
        view.blue.store(1, SeqCst);
        assert!(!valid());
        view.blue.store(0, SeqCst);
        view.daa.store(1, SeqCst);
        assert!(!valid());
        view.daa.store(0, SeqCst);
        view.importing.store(true, SeqCst);
        assert!(!valid());
        view.importing.store(false, SeqCst);
        view.generation.fetch_add(2, SeqCst);
        assert!(!valid());
        let other = StartDispatch { opening: None };
        assert!(other.check(&view, clock.tip, clock.import, clock.daa, &packet()).is_err());
        assert!(other.check(&view, clock.tip, clock.import, clock.daa, b"TB1REL03").is_ok());
    }
}
