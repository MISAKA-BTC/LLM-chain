//! Selected Court data is a local availability condition. A missing row
//! must not invalidate a block or prevent IBD from fetching its own inputs.
//! Rebuild from the durable sources on every reopen. No persistent "done"
//! bit, no external callback to clear a hold and no unbounded per-claim map.
use super::{Consensus, ConsensusApi};
use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
use kaspa_consensus_core::{BlockHash, errors::consensus::{ConsensusError, HistoryReadV1 as H}};
use crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed;
use parking_lot::Mutex;
use std::io;

type Missing = Vec<(BlockHash, BlockHash)>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cut {
    epoch: u64,
    tip: BlockHash,
    version: u64,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Progress {
    complete_epoch: Option<u64>,
    completed_at: u64,
    gap_version: u64,
    // A real inventory gap can block virtual processing after the last
    // block arrived. Preserve it across intermediate pages, never on disk.
    refill_cut: Option<Cut>,
    pending: bool,
    cut: Option<Cut>,
    next: Option<BlockHash>,
    pages: u64,
    missing: usize,
    first: Option<(BlockHash, BlockHash)>,
    reason: Option<(&'static str, H)>,
}
impl Progress {
    fn refuse(&mut self, why: &'static str, kind: H) {
        self.pending = true;
        self.cut = None;
        self.next = None;
        self.pages = 0;
        self.missing = 0;
        self.first = None;
        self.reason = Some((why, kind));
    }
    fn resume(self, cut: Cut) -> Option<BlockHash> {
        if self.cut == Some(cut) && self.pages != 0 {
            self.next
        } else {
            None
        }
    }
    fn page(
        &mut self,
        cut: Cut,
        after: Option<BlockHash>,
        missing: &[(BlockHash, BlockHash)],
        next: Option<BlockHash>,
    ) -> io::Result<()> {
        if next.is_some() && next <= after {
            self.refuse("nonadvancingInventory", H::InvalidData);
            return Err(io::ErrorKind::InvalidData.into());
        }
        if after.is_none() {
            self.cut = Some(cut);
            self.pages = 0;
            self.next = None;
        }
        let contiguous = self.cut == Some(cut) && after == self.next;
        if !missing.is_empty() {
            if !contiguous {
                self.refuse("missingSourceOrPayload", H::Source);
            }
            self.pending = true;
            self.reason = Some(("missingSourceOrPayload", H::Source));
            self.refill_cut = Some(cut);
            self.missing = missing.len();
            self.first = missing.first().copied();
        }
        // A reader may legitimately ask for a later page. A disjoint
        // suffix never completes or advances a failed full scan.
        if !contiguous || !missing.is_empty() {
            return Ok(());
        }
        self.pages = self.pages.saturating_add(1);
        self.next = next;
        self.missing = 0;
        self.first = None;
        if next.is_none() {
            self.complete_epoch = Some(cut.epoch);
            self.completed_at = cut.version;
            self.pending = false;
            self.reason = None;
        } else if self.pending || self.complete_epoch != Some(cut.epoch) {
            self.reason = Some(("checkingRemainingPages", H::Continue));
        }
        Ok(())
    }
    // Only the end of a contiguous, rechecked inventory may wake the
    // worker. A stale observation cannot clear a newer gap or authorize
    // execution. The worker independently loads the current commitments.
    fn take_completed_refill(&mut self, cut: Cut) -> bool {
        if self.held(cut.epoch) || self.cut != Some(cut) || self.next.is_some() || self.completed_at != cut.version {
            return false;
        }
        self.refill_cut.take() == Some(cut)
    }
    fn suspend(&mut self, cut: Cut, after: Option<BlockHash>, wait: Wait) {
        let (why, kind) = match wait {
            Wait::Memory => ("memoryUnavailable", H::Memory),
            Wait::Storage => ("storageUnavailable", H::Storage),
            Wait::Source => ("sourceUnavailable", H::Source),
        };
        if self.cut == Some(cut) && self.next == after {
            self.pending = true;
            self.reason = Some((why, kind));
        } else {
            self.refuse(why, kind);
        }
    }
    fn observe(
        &mut self,
        started: u64,
        cut: Cut,
        after: Option<BlockHash>,
        result: io::Result<(Missing, Option<BlockHash>)>,
        current: io::Result<Cut>,
    ) -> io::Result<(Missing, Option<BlockHash>)> {
        // Even a publication that keeps the sink hash can switch its
        // inventory mid-read. A negative observation invalidates a prior
        // success. Only a contiguous scan of the new view can clear it.
        let now = match current {
            Ok(now) => now,
            Err(error) => {
                // The page has not been accepted. Preserve the earlier
                // verified prefix only if the exact cut is later recaptured.
                if let Some(wait) = Wait::classify(&error)
                    && matches!(&result, Ok((missing, _)) if missing.is_empty())
                {
                    self.suspend(cut, after, wait);
                } else {
                    self.refuse("inventoryUnavailable", super::VirtualStateProcessor::history_read_kind_v1(&error));
                }
                return Err(error);
            }
        };
        if now != cut {
            if !matches!(&result, Ok((missing, _)) if missing.is_empty()) {
                self.refuse("inventoryChanged", H::GenerationChanged);
            }
            return Err(generation_changed("GC2 inventory changed during page read"));
        }
        if started != self.gap_version && matches!(&result, Ok((missing,_)) if missing.is_empty()) {
            // Do not clear a newer negative RPC observation with an older
            // successful read, even on the last page of the same ledger.
            return Err(generation_changed("GC2 inventory changed during page read"));
        }
        match &result {
            Ok((missing, next)) => self.page(cut, after, missing, *next)?,
            Err(e) => match Wait::classify(e) {
                Some(wait) => self.suspend(cut, after, wait),
                None => self.refuse(if e.kind() == io::ErrorKind::InvalidData { "invalidSource" } else { "inventoryUnavailable" },
                    super::VirtualStateProcessor::history_read_kind_v1(e)),
            },
        }
        result
    }
    // An RPC can discover a gap after cold start. It cannot advance any
    // cursor or clear a hold. Repeated polling must not starve a refill.
    pub(super) fn report_gap(&mut self, epoch: u64, version: u64, tip: BlockHash, claim: Option<BlockHash>) {
        // The original may be back before the first IBD page is read.
        // Arm the same one-shot notification as a missing inventory row.
        // A different publication cannot consume this as its own repair.
        self.refill_cut = Some(Cut { epoch, version, tip });
        self.gap_version = self.gap_version.wrapping_add(1);
        if !self.held(epoch) || self.next.is_some_and(|checked| claim.is_none_or(|id| id <= checked)) {
            self.refuse("missingSourceOrPayload", H::Source);
        }
    }
    pub(super) fn at_detach(mut self, detached: u64) -> Self {
        if self.completed_at < detached && !self.pending {
            self.pending = true;
            self.reason = Some(("selectedChainChanged", H::GenerationChanged));
        }
        self
    }
    // Staging has no peer worker. It must initiate the same recheck as
    // live IBD even when a detach leaves both the epoch and tip unchanged.
    pub(super) fn needs_scan(self, epoch: u64, detached: u64) -> bool {
        self.at_detach(detached).held(epoch)
    }
    pub(super) fn held(self, epoch: u64) -> bool {
        self.pending || self.complete_epoch != Some(epoch)
    }
    pub(super) fn cause(self, epoch: u64) -> Option<H> {
        if !self.held(epoch) { return None; }
        if self.cut.is_some_and(|cut| cut.epoch != epoch) { return Some(H::GenerationChanged); }
        Some(self.reason.map_or(H::GenerationChanged, |r| r.1))
    }

    pub(super) fn report_invalid(&mut self) {
        self.gap_version = self.gap_version.wrapping_add(1);
        self.refuse("invalidSource", H::InvalidData);
    }

    pub(super) fn status(self, epoch: u64) -> serde_json::Value {
        serde_json::json!({"held":self.held(epoch),"lastScanTip":self.cut.map(|c|c.tip),
            "scanEpoch":self.cut.map(|c|c.epoch),"completePages":self.pages,"after":self.next,
            "missingOnPage":self.missing,"firstClaim":self.first.map(|v|v.0),"firstSource":self.first.map(|v|v.1),
            "reason":self.reason.map(|r|r.0).or_else(||(self.complete_epoch!=Some(epoch)).then_some("newImport")),
            "scope":"selectedOriginalExecAndPayload"})
    }
}

#[derive(Default)]
pub(super) struct MaterialGate {
    pub(super) transfers: std::sync::Arc<kaspa_consensus_core::api::gc2_fetch::Transfers>,
    scan: Mutex<()>,
    pub(super) reader: Mutex<()>,
    pub(super) progress: Mutex<Progress>,
}
// No operation with side effects belongs inside a two-sided observation.
// The local receipt journal has its own single invocation guard below.
fn read_publication<T>(
    expected: u64,
    mut ready: impl FnMut() -> io::Result<u64>,
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    if ready()? != expected {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let result = read()?;
    if ready()? != expected {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(result)
}

// Reconstructing a live assignment can take longer than the lifetime of
// a writer. Recheck before entering its callback and again before returning
// anything to the caller. Never replay a partially completed callback.
pub(super) fn selected_worker<T>(
    check: impl Fn() -> io::Result<()>,
    prepare: impl FnOnce(&dyn Fn() -> io::Result<()>) -> io::Result<T>,
) -> io::Result<T> {
    check()?;
    let result = prepare(&check);
    check()?;
    result
}

fn issue_receipt(
    progress: Progress,
    epoch: u64,
    detached: u64,
    fresh: impl FnOnce() -> io::Result<()>,
    writer: impl FnOnce() -> io::Result<()>,
    action: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<()> {
    if progress.needs_scan(epoch, detached) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    fresh()?;
    writer()?;
    action()
}

impl Consensus {
    pub(super) fn require_gc2_writer(&self) -> io::Result<()> {
        crate::model::stores::gc2_bootstrap::VerifiedBootstrapV1::check_publication_owner(&self.config.params, &self.virtual_processor)
    }

    pub(super) fn read_external_publication<T>(&self, expected: u64, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        if self.virtual_processor.issuing_market_receipt_v1() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if self.config.params.isolated_gc2_profile().is_none() {
            return read();
        }
        read_publication(expected, || self.gc2_publication_ready_v1(), read)
    }

    pub(super) fn issue_market_receipt(
        &self, generation: u64, tip: BlockHash, confirmed: BlockHash,
        action: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let busy = io::ErrorKind::WouldBlock;
        if self.virtual_processor.issuing_market_receipt_v1() || self.gc2_publication_ready_v1()? != generation {
            return Err(busy.into());
        }
        let cut = self.material_cut()?;
        if cut.version != generation || cut.tip != tip {
            return Err(busy.into());
        }
        self.virtual_processor.checked_lock_publication_v1(Some((generation, tip, confirmed)), &mut || {
            // Virtual state and the certificate archive are pinned by the
            // caller. Never block on another writer or reenter consensus.
            let meta = self.pruning_meta_stores.try_read().ok_or(busy)?;
            let session = meta.import_session().map_err(super::reader_store_io_error)?;
            if session.epoch != cut.epoch || session.active.is_some() || session.utxos_started || session.utxos_imported
                || !meta.try_pruning_utxoset_stable_flag().map_err(super::reader_store_io_error)?
                || !meta.try_is_anticone_fully_synced().map_err(super::reader_store_io_error)?
                || !kaspa_utils::storage_budget::global_writable()
            {
                return Err(busy.into());
            }
            let guard = self.material_gate.progress.try_lock().ok_or(busy)?;
            issue_receipt(*guard, cut.epoch, self.lkg_virtual_state.last_gc2_detach(),
                || crate::model::stores::gc2_bootstrap::freshness::ready(&self.config.params, !self.config.is_archival),
                || self.require_gc2_writer(), action)
        }).map(|_| ())
    }

    fn material_cut(&self) -> io::Result<Cut> {
        // Keep the typed store cause through the two-sided inventory read.
        // PruningImportError carries a text-only diagnostic at this boundary.
        let (session, stable) = {
            let meta = self.pruning_meta_stores.read();
            (meta.import_session().map_err(super::reader_store_io_error)?,
             meta.try_pruning_utxoset_stable_flag().map_err(super::reader_store_io_error)?)
        };
        if !stable || session.active.is_some() || session.utxos_started || session.utxos_imported {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (version, tip, _) = self.checked_sink_io_v1()?;
        Ok(Cut { epoch: session.epoch, version, tip })
    }
    pub(super) fn material_resume(&self, tip: BlockHash) -> io::Result<Option<BlockHash>> {
        let cut = self.material_cut()?;
        let after = self.material_gate.progress.lock().resume(cut);
        if cut.tip != tip || self.material_cut()? != cut {
            return Err(generation_changed("GC2 material scope changed"));
        }
        Ok(after)
    }
    pub(super) fn material_scope(&self, tip: BlockHash) -> io::Result<(u64, u64)> {
        let cut = self.material_cut()?;
        let detached = self.lkg_virtual_state.last_gc2_detach();
        if cut.tip != tip || self.material_cut()? != cut {
            return Err(generation_changed("GC2 material scope changed"));
        }
        Ok((cut.epoch, detached))
    }
    pub(super) fn observe_material_page(
        &self,
        tip: BlockHash,
        after: Option<BlockHash>,
        read: impl FnOnce() -> io::Result<(Missing, Option<BlockHash>)>,
    ) -> io::Result<(Missing, Option<BlockHash>)> {
        if self.config.params.isolated_gc2_profile().is_none() {
            return read();
        }
        let _reader = self.material_gate.scan.try_lock().ok_or(io::ErrorKind::WouldBlock)?;
        let cut = self.material_cut()?;
        if cut.tip != tip {
            return Err(generation_changed("GC2 material scope changed"));
        }
        let started = self.material_gate.progress.lock().gap_version;
        let result = read();
        let current = self.material_cut();
        let mut progress = self.material_gate.progress.lock();
        let page = progress.observe(started, cut, after, result, current)?;
        let resume = progress.take_completed_refill(cut);
        drop(progress);
        drop(_reader);
        if resume {
            self.virtual_processor.request_gc2_resolution();
        }
        Ok(page)
    }

    // Called before the first external observer. Interrupted imports are
    // handled by their normal synchronization path after the stable marker.
    pub(super) fn check_cold_materials(&self) {
        if self.config.params.isolated_gc2_profile().is_none() {
            return;
        }
        self.material_gate.progress.lock().refuse("coldInventory", H::Continue);
        let Ok(cut) = self.material_cut() else { return };
        let mut after = None;
        while !self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            match self.palw_qf1_missing_original_page(cut.tip, after) {
                Ok((missing, Some(next))) if missing.is_empty() => after = Some(next),
                _ => return,
            }
        }
    }

    // Imported native generations are already complete. Unlike a live
    // incumbent, staging has no peer refill worker and cannot publish a gap.
    pub(super) fn require_recovery_materials(&self, version: u64) -> io::Result<()> {
        let cut = self.material_cut()?;
        if cut.version != version {
            return Err(generation_changed("GC2 Court material generation changed during recovery"));
        }
        let progress = *self.material_gate.progress.lock();
        if progress.needs_scan(cut.epoch, self.lkg_virtual_state.last_gc2_detach()) {
            let mut after = progress.resume(cut);
            loop {
                if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if self.material_cut()? != cut {
                    return Err(generation_changed("GC2 Court material generation changed during recovery"));
                }
                let result = self.palw_qf1_missing_original_page(cut.tip, after);
                if self.material_cut()? != cut {
                    return Err(generation_changed("GC2 Court material generation changed while reading"));
                }
                let (missing, next) = result?;
                if !missing.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "completed GC2 inventory lacks required Court sources"));
                }
                if next.is_none() {
                    break;
                }
                after = next;
            }
        }
        let result = self.require_materials(version);
        if self.material_cut()? != cut {
            return Err(generation_changed("GC2 Court material generation changed before publication"));
        }
        result
    }

    pub(super) fn require_materials(&self, version: u64) -> io::Result<()> {
        let cut = self.material_cut()?;
        let synced = self.pruning_meta_stores.read().try_is_anticone_fully_synced().map_err(super::reader_store_io_error)?;
        let progress = self.material_gate.progress.lock().at_detach(self.lkg_virtual_state.last_gc2_detach());
        if cut.version != version || self.material_cut()? != cut {
            return Err(generation_changed("GC2 Court material generation changed"));
        }
        if !synced {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(kind) = progress.cause(cut.epoch) {
            return Err(ConsensusError::History(kind, "GC2 selected Court inventory is not verified".into()).into_history_io_v1());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> BlockHash {
        BlockHash::from_u64_word(n)
    }
    #[test]
    fn confirmed_observation_is_discarded_on_stale_checkpoint_gap_or_generation_change() {
        assert_eq!(read_publication(2, || Ok(2), || Ok(7)).unwrap(), 7);
        for end in [Ok(3), Err(io::ErrorKind::WouldBlock.into())] {
            let mut checks = [Ok(2), end].into_iter();
            assert!(read_publication(2, || checks.next().unwrap(), || Ok(7)).is_err());
        }
        assert!(read_publication::<()>(2, || Ok(3), || panic!("old view")).is_err());
    }

    #[test]
    fn selected_worker_never_enters_a_callback_after_a_stop_or_returns_work_from_a_retired_writer() {
        use std::cell::Cell;
        for at in 0..=3 {
            let check = Cell::new(0);
            let mut prepared = false;
            let mut actions = 0;
            let result = selected_worker(
                || {
                    let observed = check.get();
                    check.set(observed + 1);
                    if observed == at { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) }
                },
                |confirm| {
                    prepared = true;
                    confirm()?;
                    actions += 1;
                    Ok(37)
                },
            );
            assert_eq!(prepared, at > 0);
            assert_eq!(actions, if at >= 2 { 1 } else { 0 });
            assert_eq!(result.ok(), (at == 3).then_some(37));
        }
    }

    #[test]
    fn selected_worker_rechecks_the_writer_even_after_an_ambiguous_callback_error_without_reentry() {
        use std::cell::Cell;
        let checks = Cell::new(0);
        let mut actions = 0;
        let error = selected_worker::<()>(
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
            |confirm| {
                confirm()?;
                actions += 1;
                Err(io::Error::other("journal result unknown"))
            },
        ).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!((checks.get(), actions), (3, 1));
    }

    #[test]
    fn a_local_hold_suppresses_both_dag_heads_even_when_the_published_tip_is_unchanged() {
        use std::cell::Cell;
        let held = Cell::new(false);
        let ready = || if held.get() { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(7) };
        let read = || super::super::gc2_reportable_heads(Some(false), h(1), Some(h(2)));
        assert_eq!(read_publication(7, ready, || Ok(read())).unwrap(), (Some(h(1)), Some(h(2))));
        let result = read_publication(7, ready, || {
            let heads = read();
            held.set(true);
            Ok(heads)
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(read_publication::<()>(7, ready, || panic!("held before reading heads")).is_err());
    }

    #[test]
    fn receipt_rechecks_age_and_materials_before_one_ambiguous_journal_write() {
        let mut p = Progress::default();
        p.page(Cut { epoch: 1, version: 2, tip: h(1) }, None, &[], None).unwrap();
        let mut calls = 0;
        let mut action = || {
            calls += 1;
            Err(io::Error::other("journal result uncertain"))
        };
        assert!(issue_receipt(p, 2, 2, || Ok(()), || panic!(), &mut action).is_err());
        assert!(issue_receipt(p, 1, 3, || Ok(()), || panic!(), &mut action).is_err());
        assert!(issue_receipt(p, 1, 2, || Err(io::ErrorKind::WouldBlock.into()), || panic!(), &mut action).is_err());
        let err = issue_receipt(p, 1, 2, || Ok(()), || Ok(()), &mut action).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        p.report_gap(1, 2, h(1), None);
        assert!(issue_receipt(p, 1, 2, || Ok(()), || Ok(()), &mut action).is_err());
        assert_eq!(calls, 1);
    }

    #[test]
    fn receipt_rejects_a_retired_writer_after_freshness_before_the_journal_callback() {
        let mut p = Progress::default();
        p.page(Cut { epoch: 1, version: 2, tip: h(1) }, None, &[], None).unwrap();
        let active = std::cell::Cell::new(true);
        let result = issue_receipt(
            p, 1, 2,
            || {
                active.set(false);
                Ok(())
            },
            || if active.get() { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) },
            &mut || panic!("retired writer must not enter the journal"),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn interrupted_refill_rechecks_the_missing_page_and_never_crosses_a_publication() {
        let cut = Cut { epoch: 1, version: 4, tip: h(1) };
        let mut p = Progress::default();
        p.page(cut, None, &[], Some(h(3))).unwrap();
        p.page(cut, Some(h(3)), &[(h(4), h(5))], Some(h(6))).unwrap();
        assert_eq!(p.resume(cut), Some(h(3)));
        for changed in [Cut { version: 5, ..cut }, Cut { epoch: 2, ..cut }, Cut { tip: h(7), ..cut }] {
            assert_eq!(p.resume(changed), None);
        }
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(5)));
        assert_eq!(p.resume(cut), Some(h(3)));
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(2)));
        assert_eq!(p.resume(cut), None);
        p.page(cut, Some(h(3)), &[], None).unwrap();
        assert!(p.held(1));
        p.page(cut, None, &[], Some(h(3))).unwrap();
        p.page(cut, Some(h(3)), &[], None).unwrap();
        assert_eq!(p.resume(cut), None);
        assert!(!p.held(1));
    }

    #[test]
    fn epoch_zero_and_changed_inventory_cannot_cache_a_missing_page_as_complete() {
        let cut = Cut { epoch: 0, version: 3, tip: h(1) };
        let next = Cut { version: 4, ..cut };
        let mut p = Progress::default();
        assert!(p.held(0));
        p.observe(0, cut, None, Ok((vec![], None)), Ok(cut)).unwrap();
        assert!(!p.held(0));
        assert!(p.observe(0, cut, None, Ok((vec![(h(2), h(3))], None)), Ok(next)).is_err());
        assert!(p.held(0));
        assert_eq!(p.status(0)["reason"], "inventoryChanged");
        p.observe(0, next, Some(h(5)), Ok((vec![], None)), Ok(next)).unwrap();
        assert!(p.held(0));
        p.observe(0, next, None, Ok((vec![], None)), Ok(next)).unwrap();
        assert!(!p.held(0));
        assert!(p.observe(0, next, None, Err(io::ErrorKind::InvalidData.into()), Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(p.held(0));
    }
    #[test]
    fn same_import_reorg_and_inflight_read_never_discharge_a_new_gap() {
        let cut = Cut { epoch: 1, version: 2, tip: h(1) };
        let mut p = Progress::default();
        p.page(cut, None, &[], None).unwrap();
        assert!(!p.at_detach(2).held(1));
        assert!(p.at_detach(3).held(1));
        assert_eq!(p.at_detach(3).status(1)["reason"], "selectedChainChanged");
        let next = Cut { version: 4, ..cut };
        let start = p.gap_version;
        p.report_gap(next.epoch, next.version, next.tip, Some(h(2)));
        assert!(p.observe(start, next, None, Ok((vec![], None)), Ok(next)).is_err());
        assert!(p.at_detach(3).held(1));
        p.observe(p.gap_version, next, None, Ok((vec![], None)), Ok(next)).unwrap();
        assert!(!p.at_detach(3).held(1));
    }

    #[test]
    fn inventory_read_distinguishes_refill_from_invalid_native_and_new_epoch() {
        let mut p = Progress::default();
        let cut = Cut { tip: h(4), epoch: 4, version: 5 };
        p.page(cut, None, &[], Some(h(1))).unwrap();
        assert_eq!(p.cause(4), Some(H::Continue));
        p.page(cut, Some(h(1)), &[(h(2), h(3))], None).unwrap();
        assert_eq!(p.cause(4), Some(H::Source));
        assert_eq!(p.cause(5), Some(H::GenerationChanged));
        let old = p.gap_version;
        p.report_invalid();
        assert!(p.observe(old, cut, None, Ok((vec![], None)), Ok(cut)).is_err());
        assert_eq!(p.cause(4), Some(H::InvalidData));
        p.observe(p.gap_version, cut, None, Ok((vec![], None)), Ok(cut)).unwrap();
        assert_eq!(p.cause(4), None);
    }

    #[test]
    fn temporary_material_refusal_preserves_only_the_same_selected_prefix() {
        let cut = Cut { tip: h(9), epoch: 1, version: 1 };
        let mut progress = Progress::default();
        progress.page(cut, None, &[], Some(h(1))).unwrap();
        progress.observe(0, cut, Some(h(1)), Err(Wait::Memory.error("lease")), Ok(cut)).unwrap_err();
        assert!(progress.held(cut.epoch));
        assert_eq!(progress.resume(cut), Some(h(1)));
        assert_eq!(progress.resume(Cut { epoch: 2, ..cut }), None);
        assert_eq!(progress.reason, Some(("memoryUnavailable", H::Memory)));
        let error = progress.observe(0, cut, Some(h(1)), Ok((vec![], None)), Err(Wait::Storage.error("metadata"))).unwrap_err();
        assert_eq!(Wait::classify(&error), Some(Wait::Storage));
        assert_eq!(progress.reason, Some(("storageUnavailable", H::Storage)));
        assert_eq!(progress.resume(cut), Some(h(1)));
        progress.observe(0, cut, Some(h(1)), Ok((vec![], None)), Ok(cut)).unwrap();
        assert!(!progress.held(cut.epoch));
        progress.observe(0, cut, None, Err(io::ErrorKind::InvalidData.into()), Ok(cut)).unwrap_err();
        assert!(progress.held(cut.epoch));
        assert_eq!(progress.reason, Some(("invalidSource", H::InvalidData)));
        assert_eq!(progress.pages, 0);
    }

    #[test]
    fn rpc_only_gap_wakes_once_if_sources_return_before_the_first_inventory_page() {
        let cut = Cut { epoch: 2, version: 3, tip: h(1) };
        let mut progress = Progress::default();
        progress.page(cut, None, &[], None).unwrap();
        let stale = progress.gap_version;
        progress.report_gap(cut.epoch, cut.version, cut.tip, Some(h(8)));
        assert!(progress.needs_scan(cut.epoch, 0));
        assert!(!progress.take_completed_refill(cut));
        assert!(progress.observe(stale, cut, None, Ok((vec![], None)), Ok(cut)).is_err());
        let version = progress.gap_version;
        progress.observe(version, cut, Some(h(9)), Ok((vec![], None)), Ok(cut)).unwrap();
        assert!(!progress.take_completed_refill(cut));
        progress.observe(version, cut, None, Ok((vec![], Some(h(5)))), Ok(cut)).unwrap();
        assert!(!progress.take_completed_refill(cut));
        progress.suspend(cut, Some(h(5)), Wait::Memory);
        assert_eq!(progress.resume(cut), Some(h(5)));
        progress.observe(version, cut, Some(h(5)), Ok((vec![], None)), Ok(cut)).unwrap();
        assert!(progress.take_completed_refill(cut));
        assert!(!progress.take_completed_refill(cut));
        for replacement in [Cut { version: 4, ..cut }, Cut { epoch: 3, ..cut }, Cut { tip: h(9), ..cut }] {
            progress.report_gap(cut.epoch, cut.version, cut.tip, Some(h(8)));
            progress.page(replacement, None, &[], None).unwrap();
            assert!(!progress.take_completed_refill(replacement));
            progress.page(cut, None, &[], None).unwrap();
            assert!(!progress.take_completed_refill(cut));
        }
    }

    #[test]
    fn staging_rechecks_after_a_detach_without_waiting_for_a_peer_or_reusing_a_cursor() {
        let old = Cut { epoch: 7, tip: h(8), version: 21 };
        let new = Cut { version: 23, ..old };
        let mut progress = Progress::default();
        progress.page(old, None, &[], None).unwrap();
        assert!(!progress.needs_scan(old.epoch, old.version));
        progress.page(old, None, &[], Some(h(3))).unwrap();
        assert!(progress.needs_scan(new.epoch, 22));
        assert_eq!(progress.resume(new), None);
        progress.page(new, Some(h(3)), &[], None).unwrap();
        assert!(progress.needs_scan(new.epoch, 22));
        progress.page(new, None, &[], Some(h(4))).unwrap();
        assert!(progress.needs_scan(new.epoch, 22));
        assert_eq!(progress.resume(new), Some(h(4)));
        progress.page(new, Some(h(4)), &[], None).unwrap();
        assert!(!progress.needs_scan(new.epoch, 22));
        assert!(!progress.take_completed_refill(new));
        assert!(progress.needs_scan(new.epoch + 1, 22));
    }

    #[test]
    fn court_inventory_wakes_virtual_once_after_the_last_verified_refill_page() {
        let cut = Cut { epoch: 2, version: 3, tip: h(1) };
        let mut p = Progress::default();
        p.page(cut, None, &[], None).unwrap();
        assert!(!p.take_completed_refill(cut));
        p.page(cut, None, &[(h(4), h(6))], Some(h(5))).unwrap();
        p.page(cut, Some(h(5)), &[], None).unwrap();
        assert!(!p.take_completed_refill(cut));
        p.page(cut, None, &[], Some(h(5))).unwrap();
        assert!(!p.take_completed_refill(cut));
        let start = p.gap_version;
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(8)));
        assert!(p.observe(start, cut, Some(h(5)), Ok((vec![], None)), Ok(cut)).is_err());
        assert!(!p.take_completed_refill(cut));
        p.observe(p.gap_version, cut, Some(h(5)), Ok((vec![], None)), Ok(cut)).unwrap();
        assert!(p.take_completed_refill(cut));
        assert!(!p.take_completed_refill(cut));
        for replacement in [
            Cut { epoch: 4, ..cut },
            Cut { version: 5, ..cut },
            Cut { tip: h(9), ..cut },
        ] {
            p.page(cut, None, &[(h(4), h(6))], None).unwrap();
            p.page(replacement, None, &[], None).unwrap();
            assert!(!p.take_completed_refill(replacement));
            p.page(cut, None, &[], None).unwrap();
            assert!(!p.take_completed_refill(cut));
        }
    }

    #[test]
    fn material_hold_requires_an_unbroken_scan_and_exact_cursor() {
        let cut = Cut { epoch: 2, version: 3, tip: h(1) };
        let mut p = Progress::default();
        assert!(p.held(2));
        p.page(cut, None, &[], Some(h(2))).unwrap();
        p.page(cut, Some(h(2)), &[(h(4), h(6))], Some(h(5))).unwrap();
        assert_eq!(p.status(2)["missingOnPage"], 1);
        p.page(cut, Some(h(5)), &[], None).unwrap();
        assert!(p.held(2));
        p.page(Cut { version: 4, ..cut }, Some(h(2)), &[], None).unwrap();
        assert!(p.held(2));
        p.page(cut, None, &[], Some(h(2))).unwrap();
        p.page(cut, Some(h(2)), &[], None).unwrap();
        assert!(!p.held(2));
        assert!(p.held(3));
        assert!(p.page(cut, Some(h(2)), &[], Some(h(2))).is_err());
        assert!(p.held(2));
    }
    #[test]
    fn material_observation_can_reopen_a_hold_without_resetting_active_refill() {
        let cut = Cut { epoch: 1, version: 1, tip: h(1) };
        let mut p = Progress::default();
        p.page(cut, None, &[], None).unwrap();
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(3)));
        assert!(p.held(1));
        p.page(cut, None, &[], Some(h(2))).unwrap();
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(3)));
        assert_eq!(p.next, Some(h(2)));
        p.report_gap(cut.epoch, cut.version, cut.tip, Some(h(2)));
        assert_eq!(p.next, None);
        p.page(cut, Some(h(2)), &[], None).unwrap();
        assert!(p.held(1));
        p.page(cut, None, &[], None).unwrap();
        assert!(!p.held(1));
    }
    #[test]
    fn inventory_fault_survives_an_unrelated_successful_suffix() {
        let cut = Cut { epoch: 1, version: 1, tip: h(1) };
        let mut p = Progress::default();
        p.page(cut, None, &[], Some(h(2))).unwrap();
        p.page(cut, Some(h(7)), &[(h(8), h(9))], None).unwrap();
        p.page(cut, Some(h(2)), &[], None).unwrap();
        assert!(p.held(1));
        p.refuse("invalidSource", H::InvalidData);
        p.page(cut, Some(h(8)), &[], None).unwrap();
        assert!(p.held(1));
        p.page(cut, None, &[], None).unwrap();
        assert!(!p.held(1));
    }
}
