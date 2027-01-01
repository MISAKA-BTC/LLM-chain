//! Only the factory-verified processor can withdraw the process issuer
//! on a selected publication. A staging reader can neither publish a lease
//! nor veto an incumbent. Local checks never decide the consensus winner.
use super::{Guard, Hash64, Ordering, Params, invalid, io, review, unavailable};
use crate::{
    model::stores::{
        gc2_bootstrap::VerifiedBootstrapV1,
        gc2_ledger::{Gc2VirtualPublication, Gc2VirtualSidecarV2},
    },
    pipeline::virtual_processor::VirtualStateProcessor,
};
use kaspa_consensus_core::palw_state_v2::{Gc2FaultReceipt, PalwChainStateV2};
use std::sync::{Arc, OnceLock, Weak};

// Keep the allocation identity and verified payment history,
// never the DB or the worker itself. Both must come from the same cut.
struct Installed<T> {
    processor: Weak<T>,
    // A stopped reader observes subsequent canonical faults without
    // publishing even an empty payment history to any writer.
    payments: Option<Arc<review::VerifiedPayments>>,
}

pub(super) struct Owner<T>(OnceLock<Installed<T>>);

impl<T> Default for Owner<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T> std::fmt::Debug for Owner<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Owner").field("bound", &self.0.get().is_some()).finish()
    }
}

impl<T> Owner<T> {
    pub(super) fn bind(&self, active: &Arc<T>, payments: &Arc<review::VerifiedPayments>) -> io::Result<()> {
        self.install(active, Some(payments))
    }

    pub(super) fn bind_stopped(&self, active: &Arc<T>) -> io::Result<()> {
        self.install(active, None)
    }

    fn install(&self, active: &Arc<T>, payments: Option<&Arc<review::VerifiedPayments>>) -> io::Result<()> {
        let installed = self.0.get_or_init(|| Installed { processor: Arc::downgrade(active), payments: payments.cloned() });
        if !std::ptr::eq(installed.processor.as_ptr(), Arc::as_ptr(active)) {
            return Err(invalid("a different processor cannot inherit a published issuer"));
        }
        if installed.payments.as_ref() != payments {
            return Err(invalid("published issuer cannot replace verified payout origins"));
        }
        Ok(())
    }

    pub(super) fn prior_root(&self, block: Hash64) -> io::Result<Hash64> {
        self.payments()?.prior_root(block)
    }

    pub(super) fn payments(&self) -> io::Result<&review::VerifiedPayments> {
        self.0
            .get()
            .filter(|owner| owner.processor.strong_count() != 0)
            .and_then(|owner| owner.payments.as_deref())
            .ok_or_else(|| unavailable("missing selected writer payment history"))
    }

    // A process-wide signing hook has no processor argument. Even a
    // valid lease requires a live writer binding, never a stopped observer
    // or a processor that disappeared without completing its exit hook.
    pub(super) fn signing_permit<'a>(&self, guard: &'a Guard) -> io::Result<std::sync::RwLockReadGuard<'a, ()>> {
        let permit = guard.permit()?;
        self.payments().inspect_err(|_| guard.withdraw_writer())?;
        Ok(permit)
    }

    // Synchronization may inspect the same checkpoint from a staging
    // instance. Only the exact processor published by the factory may
    // report a safe external view or write a receipt against that view.
    fn check_writer(&self, reader: &T, guard: &Guard) -> io::Result<()> {
        if !self.owns(reader) || !guard.published.load(Ordering::Acquire) || guard.is_held() {
            return Err(unavailable("GC2 publication requires the active factory writer"));
        }
        self.payments().map(|_| ())
    }

    // Serialize the shutdown flag with the first binding as well as
    // republication. A staged processor can exit while the incumbent
    // still has a live lease. Never withdraw on a matching tip alone.
    fn exiting(&self, reader: &T, guard: &Guard, signal: impl FnOnce()) {
        let mut gate = guard.companion.lock().unwrap_or_else(|e| e.into_inner());
        if self.owns(reader) && self.0.get().is_some_and(|owner| owner.payments.is_some()) {
            // Process retirement is not a new incident. Drop both issuer
            // locks without touching the durable marker or waiting on the
            // local signer lock. A restart must repeat cold verification.
            guard.writer_withdrawn.store(true, Ordering::Release);
            drop(gate.take());
        }
        signal();
    }

    fn owns(&self, reader: &T) -> bool {
        self.0.get().is_some_and(|installed| std::ptr::eq(installed.processor.as_ptr(), reader))
    }
}

impl Owner<VirtualStateProcessor> {
    // A stopped online reader retains its original processor binding,
    // even though it has no independent writer or payment authority.
    pub(super) fn fault_publication(
        &self,
        tip: Hash64,
        generation: u64,
        expected: Option<Gc2VirtualSidecarV2>,
    ) -> io::Result<Gc2VirtualSidecarV2> {
        self.0
            .get()
            .and_then(|owner| owner.processor.upgrade())
            .ok_or_else(|| unavailable("missing stopped reader installation"))?
            .gc2_recovery_publication_v3(tip, generation, expected)
    }
}

#[must_use]
pub(crate) struct Veto<'a> {
    owner: &'a Guard,
    fault: Option<Gc2FaultReceipt>,
    reason: io::Error,
}

impl Veto<'_> {
    // Called at the irreversible commit boundary, never when a candidate
    // can still be dropped. Do not wait for signers under virtual locks.
    pub(crate) fn withdraw(self) -> io::Error {
        self.owner.withdraw_writer();
        if let Some(receipt) = self.fault {
            // A later selection can remove the native row. Retain this
            // observation independently of any earlier distribution stop.
            if let Err(error) = self.owner.mark_stopped().and_then(|()| self.owner.record_selected_fault(receipt)) {
                self.owner.custody_loss.store(true, Ordering::Release);
                return error;
            }
        }
        // Missing history does not mint a notice or a custody-loss cause.
        // The same process cannot issue again, even if a later view matches.
        self.reason
    }
}

impl Guard {
    pub(super) fn veto(&self, fault: Option<Gc2FaultReceipt>, check: impl FnOnce() -> io::Result<()>) -> Option<Veto<'_>> {
        if !self.published.load(Ordering::Acquire) || (self.is_held() && fault.is_none()) {
            return None;
        }
        let reason =
            if fault.is_some() { unavailable("selected consensus fault suspends issuer publication") } else { check().err()? };
        Some(Veto { owner: self, fault, reason })
    }
}

impl VerifiedBootstrapV1 {
    pub(crate) fn check_publication_owner(params: &Params, processor: &VirtualStateProcessor) -> io::Result<()> {
        if let Some(owner) = super::guard(params)? {
            owner.selection.check_writer(processor, owner)?;
        }
        Ok(())
    }

    pub(crate) fn on_processor_exit(processor: &VirtualStateProcessor, signal: impl FnOnce()) {
        if let Some(owner) = super::super::VERIFIED.get().and_then(|proof| proof.anchor.as_deref()) {
            owner.selection.exiting(processor, owner, signal);
        } else {
            signal();
        }
    }

    pub(crate) fn writer_veto(
        &self,
        processor: &VirtualStateProcessor,
        params: &Params,
        row: Gc2VirtualSidecarV2,
        state: &PalwChainStateV2,
        fault: Option<Gc2FaultReceipt>,
        previous: impl FnOnce() -> Option<Gc2VirtualPublication>,
        accepted: impl Fn(Hash64, Hash64) -> io::Result<bool>,
    ) -> Option<Veto<'_>> {
        let owner = self.anchor.as_deref()?;
        if self.public_activation.is_some() || !owner.selection.owns(processor) {
            return None;
        }
        owner.veto(fault, || {
            let imported = self.recovery.as_ref().ok_or_else(|| invalid("missing selected recovery generation"))?;
            if !accepted(imported.block(), row.base.ledger_tip)? {
                return Err(unavailable("selected branch displaced the pinned import"));
            }
            review::writer_prefix(owner.manifest, row.into(), &accepted)?;
            let fees = review::check_selected_writer(owner, params, row, state, &accepted)?;
            if owner.archived.is_some() || !owner.history.is_empty() {
                owner.selection.payments()?.check_transition(processor, imported.block(), previous, row, state, &fees, accepted)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
#[test]
fn an_unpublished_or_staging_processor_cannot_withdraw_the_checked_owner() {
    let binding = Owner::<u64>::default();
    let active = Arc::new(7u64);
    let staged = Arc::new(7u64);
    assert!(!binding.owns(&active));
    binding.bind(&active, &Arc::default()).unwrap();
    binding.bind(&active.clone(), &Arc::default()).unwrap();
    assert!(binding.owns(&active));
    assert!(!binding.owns(&staged));
    assert!(binding.bind(&staged, &Arc::default()).is_err());
    drop(active);
    assert!(!binding.owns(&staged));
    assert!(binding.bind(&staged, &Arc::default()).is_err());
}

#[cfg(test)]
#[test]
fn a_stopped_processor_can_only_observe_its_own_selection_without_payment_authority() {
    let binding = Owner::<u64>::default();
    let active = Arc::new(7u64);
    let staged = Arc::new(7u64);
    binding.bind_stopped(&active).unwrap();
    binding.bind_stopped(&active.clone()).unwrap();
    assert!(binding.owns(&active));
    assert!(!binding.owns(&staged));
    assert!(binding.bind_stopped(&staged).is_err());
    assert!(binding.payments().is_err());
    assert!(binding.bind(&active, &Arc::default()).is_err());
    assert!(binding.payments().is_err());

    let incumbent = Owner::<u64>::default();
    incumbent.bind(&active, &Arc::default()).unwrap();
    assert!(incumbent.bind_stopped(&active).is_err());
    assert!(incumbent.payments().is_ok());
}

#[cfg(test)]
#[test]
fn published_payout_origins_cannot_be_replaced_or_inherited_by_another_processor() {
    let h = Hash64::from_u64_word;
    let binding = Owner::<u64>::default();
    let active = Arc::new(7u64);
    let staged = Arc::new(7u64);
    let verified = |roots| Arc::new(review::VerifiedPayments::fixture(roots));
    let original = verified([(h(1), h(2)), (h(3), h(4))].into());
    assert_eq!(binding.prior_root(h(1)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    binding.bind(&active, &original).unwrap();
    binding.bind(&active, &original).unwrap();
    assert!(binding.bind(&staged, &original).is_err());
    assert!(binding.bind(&active, &verified([(h(1), h(2))].into())).is_err());
    assert!(binding.bind(&active, &verified([(h(1), h(2)), (h(3), h(5))].into())).is_err());
    assert_eq!(binding.prior_root(h(3)).unwrap(), h(4));
    assert!(binding.prior_root(h(6)).is_err());
    drop(active);
    assert!(binding.prior_root(h(3)).is_err());
}

#[cfg(all(test, unix))]
#[test]
fn only_the_published_factory_processor_can_announce_an_external_writer_cut() {
    use super::tests::local;
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.prepare_initial_issuer().unwrap();
    let binding = Owner::<u64>::default();
    let active = Arc::new(7);
    let staging = Arc::new(7);
    guard
        .publish_writer(|| {
            binding.bind(&active, &Arc::default())?;
            assert!(binding.check_writer(&active, &guard).is_err());
            Ok(())
        })
        .unwrap();
    binding.check_writer(&active, &guard).unwrap();
    assert!(binding.check_writer(&staging, &guard).is_err());
    assert!(!guard.is_held());
    drop(binding.signing_permit(&guard).unwrap());
    let observer = Owner::<u64>::default();
    observer.bind_stopped(&active).unwrap();
    assert!(observer.check_writer(&active, &guard).is_err());
    binding.check_writer(&active, &guard).unwrap();
    binding.exiting(&active, &guard, || ());
    assert!(binding.check_writer(&active, &guard).is_err());
    assert!(binding.signing_permit(&guard).is_err());
}

#[cfg(all(test, unix))]
#[test]
fn missing_writer_during_signing_withdraws_both_leases_without_creating_a_stop_cause() {
    use super::{File, HEALTHY, companion, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.prepare_initial_issuer().unwrap();
    let binding = Owner::<u64>::default();
    let active = Arc::new(7);
    guard.publish_writer(|| binding.bind(&active, &Arc::default())).unwrap();
    let owner = File::open(guard.evidence.join(companion::OWNER)).unwrap();
    drop(binding.signing_permit(&guard).unwrap());
    assert!(owner.try_lock_shared().is_err());
    // Simulate a dropped processor without an exit signal. The healthy
    // marker and its file lease alone must not authorize another signature.
    drop(active);
    assert!(binding.signing_permit(&guard).is_err());
    owner.try_lock_shared().unwrap();
    assert!(guard.is_held() && guard.permit().is_err());
    assert!(guard.evidence.join(HEALTHY).is_file());
    assert!(!guard.evidence.join("stopped-v1").exists());
    assert!(!guard.evidence.join("lost-custody-v1").exists());
}

#[cfg(all(test, unix))]
#[test]
fn only_the_bound_processor_exit_withdraws_the_native_and_companion_writer_leases() {
    use super::{File, HEALTHY, companion, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.prepare_initial_issuer().unwrap();
    let binding = Owner::<u64>::default();
    let active = Arc::new(7);
    let other = Arc::new(7);
    let mut staged_exit = false;
    binding.exiting(&other, &guard, || staged_exit = true);
    assert!(staged_exit);
    guard.publish_writer(|| binding.bind(&active, &Arc::default())).unwrap();
    let file = File::open(guard.evidence.join(companion::OWNER)).unwrap();
    binding.exiting(&other, &guard, || assert!(!guard.is_held()));
    assert!(file.try_lock_shared().is_err());
    let in_flight = guard.permit().unwrap();
    let mut signalled = false;
    binding.exiting(&active, &guard, || {
        assert!(guard.is_held());
        file.try_lock_shared().unwrap();
        signalled = true;
    });
    assert!(signalled);
    drop(in_flight);
    assert!(guard.permit().is_err());
    assert!(guard.publish_writer(|| panic!("exiting writer cannot republish")).is_err());
    assert!(guard.evidence.join(HEALTHY).is_file());
    assert!(!guard.evidence.join("stopped-v1").exists());
    assert!(!guard.evidence.join("lost-custody-v1").exists());
}

#[cfg(all(test, unix))]
#[test]
fn a_selection_hold_survives_idle_without_inventing_a_custody_loss_or_reissuing_the_lease() {
    use super::{File, HEALTHY, companion, idle::Observation, tests::local};
    for publication in [false, true] {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        let reader = File::open(q.evidence.join(companion::OWNER)).unwrap();
        if publication {
            assert!(q.publish_writer(|| Err(io::ErrorKind::StorageFull.into())).is_err());
        } else {
            drop(q.veto(None, || Err(io::ErrorKind::WouldBlock.into())).unwrap().withdraw());
        }
        reader.try_lock_shared().unwrap();
        for _ in 0..2 {
            assert_eq!(q.observe_idle().unwrap().0, Observation::Held);
            assert!(q.permit().is_err());
            assert!(q.publish_writer(|| panic!("withdrawn issuer cannot restart")).is_err());
            assert!(q.evidence.join(HEALTHY).is_file());
            assert!(!q.evidence.join("stopped-v1").exists());
            assert!(!q.evidence.join("lost-custody-v1").exists());
        }
        drop(reader);
        drop(q);
        let reopened = local(d.path());
        assert!(reopened.healthy(true).unwrap());
        assert!(reopened.permit().is_err());
        reopened.seal_publication().unwrap();
        let mut checked = false;
        reopened
            .publish_writer(|| {
                checked = true;
                Ok(())
            })
            .unwrap();
        assert!(checked);
        drop(reopened.permit().unwrap());
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_withdrawn_writer_still_retains_real_conflicts_and_detects_replaced_originals() {
    use super::{HEALTHY, ManifestV1, companion, fs, idle::Observation, tests::local};
    for cause in [HEALTHY, companion::OWNER, "conflict"] {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let active = d.path().join("active");
        fs::create_dir(&active).unwrap();
        let q = local(&active);
        q.seal(true).unwrap();
        q.publish_companion().unwrap();
        drop(q.veto(None, || Err(io::ErrorKind::WouldBlock.into())).unwrap().withdraw());
        if cause == "conflict" {
            let rejected = ManifestV1 { expires_ms: q.manifest.expires_ms + 1, ..q.manifest };
            q.stop_conflict(q.manifest, rejected).unwrap();
            let original = active.join(format!("conflicting-manifest-{}", rejected.digest().unwrap()));
            assert_eq!(fs::read(original).unwrap(), borsh::to_vec(&(q.manifest, rejected)).unwrap());
        } else {
            let path = active.join(cause);
            let displaced = d.path().join("saved");
            fs::rename(&path, &displaced).unwrap();
            fs::copy(displaced, path).unwrap();
        }
        assert_eq!(q.observe_idle().unwrap().0, Observation::Held);
        assert!(q.permit().is_err() && active.join("stopped-v1").exists());
        let loss = active.join("lost-custody-v1");
        if cause == "conflict" {
            assert!(!loss.exists());
        } else {
            assert_eq!(fs::read(loss).unwrap(), borsh::to_vec(&q.manifest).unwrap());
        }
        drop(q);
        assert!(!local(&active).healthy(true).unwrap());
    }
}

#[cfg(all(test, unix))]
#[test]
fn selection_withdrawal_during_the_final_custody_read_cannot_grant_a_native_permit() {
    use super::{HEALTHY, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.publish_companion().unwrap();
    let veto = guard.veto(None, || Err(io::ErrorKind::WouldBlock.into())).unwrap();
    std::thread::scope(|scope| {
        // Pause publication inspection after the signature lock is taken.
        // The commit sets the hold before it waits for this same gate.
        let gate = guard.companion.lock().unwrap();
        let acquiring = scope.spawn(|| guard.final_permit().map(drop));
        while !acquiring.is_finished() && guard.writers.try_write().is_ok() {
            std::thread::yield_now();
        }
        let committing = scope.spawn(move || veto.withdraw());
        while !guard.is_held() && !committing.is_finished() {
            std::thread::yield_now();
        }
        drop(gate);
        assert_eq!(committing.join().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(acquiring.join().unwrap().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    });
    assert!(guard.recheck_live_custody().is_err());
    assert!(guard.evidence.join(HEALTHY).exists());
    assert!(!guard.evidence.join("lost-custody-v1").exists());
}

#[cfg(all(test, unix))]
#[test]
fn first_notice_after_a_selection_hold_stops_the_marker_before_reserving_evidence() {
    use super::{HEALTHY, Inventory, fs, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.publish_companion().unwrap();
    drop(guard.veto(None, || Err(io::ErrorKind::WouldBlock.into())).unwrap().withdraw());
    assert!(guard.evidence.join(HEALTHY).is_file());
    let admission = guard.incident_inventory(Inventory::Notice).unwrap();
    assert!(!guard.evidence.join(HEALTHY).exists());
    assert!(guard.same_marker(&guard.evidence.join("stopped-v1")).unwrap());
    drop(admission);
    let id = Hash64::from_u64_word(61);
    assert!(guard.stop_notice_original(id, b"body", |_| Ok(b"header".to_vec())).unwrap());
    guard.check_custody().unwrap();
    assert_eq!(fs::read(guard.evidence.join(format!("notice-{id}"))).unwrap(), b"headerbody");
    assert!(!guard.evidence.join("lost-custody-v1").exists());
    assert!(guard.permit().is_err());
    drop(guard);
    assert!(!local(d.path()).healthy(true).unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn a_selected_consensus_fault_withdraws_the_ordinary_issuer_and_keeps_the_marker_stopped() {
    use super::{File, HEALTHY, companion, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let q = local(&root);
    let fault = super::persistence::fault_fixture(q.manifest, 64);
    assert!(q.veto(Some(fault), || panic!()).is_none());
    q.seal(true).unwrap();
    q.publish_companion().unwrap();
    let reader = File::open(root.join(companion::OWNER)).unwrap();
    assert!(reader.try_lock_shared().is_err());
    assert!(q.veto(None, || Ok(())).is_none());
    let rejected = q.veto(Some(fault), || panic!()).unwrap();
    assert!(reader.try_lock_shared().is_err());
    drop(rejected.withdraw());
    reader.try_lock_shared().unwrap();
    assert!(q.permit().is_err());
    assert!(!root.join(HEALTHY).exists());
    assert!(q.same_marker(&root.join("stopped-v1")).unwrap());
    assert!(!local(&root).healthy(true).unwrap());
}
