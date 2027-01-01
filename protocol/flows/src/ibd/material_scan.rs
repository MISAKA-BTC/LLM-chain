//! A retained Original/EXEC inventory cursor belongs to one import and
//! selected branch. Do not attach a prior cursor to a fresh scope between
//! pages, even if the sink hash is unchanged after a detach.
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    errors::consensus::{ConsensusError, HistoryReadV1},
};
use std::io;

#[derive(Clone, Copy)]
pub(super) struct MaterialScan {
    tip: BlockHash,
    scope: (u64, u64),
}

fn local(api: &dyn ConsensusApi, e: io::Error) -> ConsensusError {
    ConsensusError::History(api.history_read_kind_v1(&e), format!("Court source inventory: {e}"))
}

impl MaterialScan {
    pub(super) fn resume(api: &dyn ConsensusApi, tip: BlockHash) -> Result<(Self, Option<BlockHash>), ConsensusError> {
        let scope = api.gc2_material_scope_v1(tip).map_err(|e| local(api, e))?;
        let scan = Self { tip, scope };
        let after = api.gc2_material_resume_v1(tip).map_err(|e| local(api, e))?;
        scan.check_scope(api)?;
        Ok((scan, after))
    }

    pub(super) fn epoch(self) -> u64 {
        self.scope.0
    }

    fn check_scope(self, api: &dyn ConsensusApi) -> Result<(), ConsensusError> {
        if api.gc2_material_scope_v1(self.tip).map_err(|e| local(api, e))? != self.scope {
            return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "Court source branch changed".into()));
        }
        Ok(())
    }

    /// A negative observation for an earlier Claim can revoke the prefix
    /// while a peer is sending this page. Let the next pass resume at the
    /// verified cursor. Never retry a write from this check.
    pub(super) fn check(self, api: &dyn ConsensusApi, after: Option<BlockHash>) -> Result<(), ConsensusError> {
        api.gc2_checkpoint_ready_v1().map_err(|e| local(api, e))?;
        if api.gc2_material_resume_v1(self.tip).map_err(|e| local(api, e))? != after {
            return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "Court source cursor changed".into()));
        }
        self.check_scope(api)
    }

    // A local import can fail on a Claim that just left the selected
    // history. Recheck before attributing a rejected body to the peer,
    // just as we do before confirming a successful write. Do not retry
    // the write or hide an explicit shutdown.
    pub(super) fn after_import(
        self,
        api: &dyn ConsensusApi,
        after: Option<BlockHash>,
        result: &io::Result<()>,
    ) -> Result<(), ConsensusError> {
        if let Err(error) = result
            && api.history_read_kind_v1(error) == HistoryReadV1::Interrupted
        {
            return Err(ConsensusError::History(HistoryReadV1::Interrupted, error.to_string()));
        }
        self.check(api, after)
    }

    pub(super) fn page(
        self,
        api: &dyn ConsensusApi,
        after: Option<BlockHash>,
    ) -> Result<(Vec<(BlockHash, BlockHash)>, Option<BlockHash>), ConsensusError> {
        self.check(api, after)?;
        let (missing, next) = api.palw_qf1_missing_original_page(self.tip, after).map_err(|e| local(api, e))?;
        // The terminal hold is scoped to the import epoch. A new epoch
        // may already look complete, even if the sink hash did not move.
        let held = missing.is_empty() && next.is_none() && api.gc2_material_refill_needed_v1(self.epoch());
        self.check(api, if missing.is_empty() { next } else { after })?;
        if held {
            return Err(ConsensusError::History(HistoryReadV1::Continue, "Court source scan requires recheck".into()));
        }
        Ok((missing, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct View {
        scope: Mutex<(u64, u64)>,
        cursor: Mutex<Option<BlockHash>>,
        terminal_hold: bool,
        reimport_at_end: bool,
        missing: Mutex<bool>,
        fail_read: bool,
    }

    impl ConsensusApi for View {
        fn gc2_checkpoint_ready_v1(&self) -> io::Result<()> {
            Ok(())
        }
        fn gc2_material_scope_v1(&self, _: BlockHash) -> io::Result<(u64, u64)> {
            Ok(*self.scope.lock().unwrap())
        }
        fn gc2_material_resume_v1(&self, _: BlockHash) -> io::Result<Option<BlockHash>> {
            Ok(*self.cursor.lock().unwrap())
        }
        fn gc2_material_refill_needed_v1(&self, _: u64) -> bool {
            if self.reimport_at_end {
                self.scope.lock().unwrap().0 += 1;
            }
            self.terminal_hold
        }
        fn palw_qf1_missing_original_page(
            &self,
            _: BlockHash,
            after: Option<BlockHash>,
        ) -> io::Result<(Vec<(BlockHash, BlockHash)>, Option<BlockHash>)> {
            if self.fail_read {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if after.is_some() && *self.missing.lock().unwrap() {
                return Ok((vec![(BlockHash::from_u64_word(9), BlockHash::from_u64_word(10))], None));
            }
            let next = after.is_none().then(|| BlockHash::from_u64_word(8));
            *self.cursor.lock().unwrap() = next;
            Ok((vec![], next))
        }
    }

    #[test]
    fn court_refill_terminal_observation_cannot_complete_an_earlier_import() {
        let tip = BlockHash::from_u64_word(15);
        for terminal_hold in [false, true] {
            let view = View { reimport_at_end: true, terminal_hold, ..Default::default() };
            let (scan, start) = MaterialScan::resume(&view, tip).unwrap();
            let (_, after) = scan.page(&view, start).unwrap();
            assert!(matches!(scan.page(&view, after), Err(ConsensusError::History(HistoryReadV1::GenerationChanged, _))));
        }
    }

    #[test]
    fn court_refill_rechecks_the_selected_claim_before_classifying_a_failed_import() {
        let tip = BlockHash::from_u64_word(16);
        let view = View::default();
        let (scan, start) = MaterialScan::resume(&view, tip).unwrap();
        let result = Err(io::ErrorKind::InvalidData.into());
        scan.after_import(&view, start, &result).unwrap();
        view.scope.lock().unwrap().1 += 1;
        for result in [result, Ok(())] {
            assert!(matches!(
                scan.after_import(&view, start, &result),
                Err(ConsensusError::History(HistoryReadV1::GenerationChanged, _))
            ));
        }
        let stop = Err(io::ErrorKind::Interrupted.into());
        assert!(matches!(scan.after_import(&view, start, &stop), Err(ConsensusError::History(HistoryReadV1::Interrupted, _))));
    }

    #[test]
    fn court_refill_never_carries_a_cursor_across_reimport_detach_or_prefix_revocation() {
        for change in 0..3 {
            let view = View::default();
            let tip = BlockHash::from_u64_word(11);
            let (scan, start) = MaterialScan::resume(&view, tip).unwrap();
            let (_, after) = scan.page(&view, start).unwrap();
            assert!(after.is_some());
            match change {
                0 => view.scope.lock().unwrap().0 += 1,
                1 => view.scope.lock().unwrap().1 += 1,
                _ => *view.cursor.lock().unwrap() = None,
            }
            assert!(matches!(scan.page(&view, after), Err(ConsensusError::History(HistoryReadV1::GenerationChanged, _))));
            let (fresh, cursor) = MaterialScan::resume(&view, tip).unwrap();
            let (_, next) = fresh.page(&view, cursor).unwrap();
            assert_eq!(next.is_some(), change == 2);
        }
    }

    #[test]
    fn court_refill_keeps_terminal_hold_and_interruption_local() {
        for fail_read in [false, true] {
            let view = View { terminal_hold: true, fail_read, ..Default::default() };
            let (scan, cursor) = MaterialScan::resume(&view, BlockHash::from_u64_word(13)).unwrap();
            let result = scan.page(&view, cursor).and_then(|(_, next)| scan.page(&view, next));
            let expected = if fail_read { HistoryReadV1::Interrupted } else { HistoryReadV1::Continue };
            assert!(matches!(result, Err(ConsensusError::History(kind,_)) if kind == expected));
        }
    }

    #[test]
    fn court_refill_rechecks_the_same_incomplete_page_before_finishing() {
        let view = View { missing: Mutex::new(true), ..Default::default() };
        let tip = BlockHash::from_u64_word(14);
        let (scan, cursor) = MaterialScan::resume(&view, tip).unwrap();
        let (_, after) = scan.page(&view, cursor).unwrap();
        let (missing, next) = scan.page(&view, after).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(next, None);
        let (resume, pending) = MaterialScan::resume(&view, tip).unwrap();
        assert_eq!(pending, after);
        *view.missing.lock().unwrap() = false;
        assert_eq!(resume.page(&view, pending).unwrap(), (vec![], None));
        assert!(matches!(scan.check(&view, after), Err(ConsensusError::History(HistoryReadV1::GenerationChanged, _))));
    }
}
