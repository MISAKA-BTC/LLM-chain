//! Only the factory-verified processor can withdraw the process issuer
//! on a selected publication. A staging reader can neither publish a lease
//! nor veto an incumbent. Local checks never decide the consensus winner.
use super::{Guard, Hash64, Ordering, Params, invalid, io, review, unavailable};
use crate::{
    model::stores::{gc2_bootstrap::VerifiedBootstrapV1, gc2_ledger::Gc2VirtualSidecarV2},
    pipeline::virtual_processor::VirtualStateProcessor,
};
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use std::sync::{Arc, OnceLock, Weak};

// Keep the allocation identity, never the DB or the worker itself.
pub(super) struct Owner<T>(OnceLock<Weak<T>>);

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
    pub(super) fn bind(&self, active: &Arc<T>) -> io::Result<()> {
        let installed = self.0.get_or_init(|| Arc::downgrade(active));
        if !std::ptr::eq(installed.as_ptr(), Arc::as_ptr(active)) {
            return Err(invalid("a different processor cannot inherit a published issuer"));
        }
        Ok(())
    }

    fn owns(&self, reader: &T) -> bool {
        self.0.get().is_some_and(|installed| std::ptr::eq(installed.as_ptr(), reader))
    }
}

#[must_use]
pub(crate) struct Veto<'a> {
    owner: &'a Guard,
    fault: bool,
    reason: io::Error,
}

impl Veto<'_> {
    // Called at the irreversible commit boundary, never when a candidate
    // can still be dropped. Do not wait for signers under virtual locks.
    pub(crate) fn withdraw(self) -> io::Error {
        self.owner.held.store(true, Ordering::Release);
        self.owner.withdraw_companion();
        if self.fault {
            // The native fault receipt is retained by the selected ledger.
            // Keep the existing custody marker stopped across a later reorg.
            if let Err(error) = self.owner.mark_stopped() {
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
    pub(super) fn veto(&self, fault: bool, check: impl FnOnce() -> io::Result<()>) -> Option<Veto<'_>> {
        if !self.published.load(Ordering::Acquire) || (self.is_held() && !fault) {
            return None;
        }
        let reason = if fault { unavailable("selected consensus fault suspends issuer publication") } else { check().err()? };
        Some(Veto { owner: self, fault, reason })
    }
}

impl VerifiedBootstrapV1 {
    pub(crate) fn writer_veto(
        &self,
        processor: &VirtualStateProcessor,
        params: &Params,
        row: Gc2VirtualSidecarV2,
        state: &PalwChainStateV2,
        fault: bool,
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
            review::check_selected_writer(owner, params, row, state, accepted)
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
    binding.bind(&active).unwrap();
    binding.bind(&active.clone()).unwrap();
    assert!(binding.owns(&active));
    assert!(!binding.owns(&staged));
    assert!(binding.bind(&staged).is_err());
    drop(active);
    assert!(!binding.owns(&staged));
    assert!(binding.bind(&staged).is_err());
}

#[cfg(all(test, unix))]
#[test]
fn a_selected_consensus_fault_withdraws_the_ordinary_issuer_and_keeps_the_marker_stopped() {
    use super::{File, HEALTHY, companion, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let q = local(&root);
    assert!(q.veto(true, || panic!()).is_none());
    q.seal(true).unwrap();
    q.publish_companion().unwrap();
    let reader = File::open(root.join(companion::OWNER)).unwrap();
    assert!(reader.try_lock_shared().is_err());
    assert!(q.veto(false, || Ok(())).is_none());
    let rejected = q.veto(true, || panic!()).unwrap();
    assert!(reader.try_lock_shared().is_err());
    drop(rejected.withdraw());
    reader.try_lock_shared().unwrap();
    assert!(q.permit().is_err());
    assert!(!root.join(HEALTHY).exists());
    assert!(q.same_marker(&root.join("stopped-v1")).unwrap());
    assert!(!local(&root).healthy(true).unwrap());
}
