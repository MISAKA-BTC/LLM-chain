//! During cold verification, many bounded history continuations can run
//! before the virtual worker starts. ReevaluateGc2 has no payload: one
//! queued wake covers all observations visible before the next resolution.
use super::{PalwLocalTransitionFaultV1, CrossbeamSender, VirtualStateProcessingMessage, VirtualStateProcessor};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Wake {
    queued: AtomicBool,
    retry_read: AtomicBool,
}

impl Wake {
    // Only a typed admission or I/O failure before staging is eligible.
    // NativeCoverage::Unsupported is also used for permanent rule faults,
    // so never classify the resolver's aggregate result as retryable.
    pub(super) fn read_fault(&self, error: kaspa_database::prelude::StoreError) -> PalwLocalTransitionFaultV1 {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
        use kaspa_database::prelude::StoreError;
        if matches!(&error, StoreError::KeyNotFound(_)) {
            return PalwLocalTransitionFaultV1::Context(Fault::HistoryUnavailable);
        }
        let cause = crate::consensus::reader_store_io_error(error);
        if Wait::classify(&cause).is_some() {
            self.retry_read.store(true, Ordering::Release);
            return PalwLocalTransitionFaultV1::Resource(super::native_store_capacity_v1(
                StoreError::LocalResourceUnavailable(cause.to_string()),
            ));
        }
        kaspa_core::warn!("Failed to read virtual recovery inputs: {cause}");
        PalwLocalTransitionFaultV1::Context(Fault::StoreUnreadable)
    }

    pub(super) fn history_fault(&self, error: std::io::Error) -> PalwLocalTransitionFaultV1 {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
        if Wait::classify(&error).is_some() {
            self.retry_read.store(true, Ordering::Release);
        }
        if error.kind() == std::io::ErrorKind::InvalidData {
            kaspa_core::warn!("Invalid GC2 history before virtual publication: {error}");
            return PalwLocalTransitionFaultV1::Context(Fault::StoreUnreadable);
        }
        super::gc2_virtual_v1::local(error)
    }

    pub(super) fn require_storage(&self) -> Result<(), kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1> {
        if kaspa_utils::storage_budget::global_writable() { return Ok(()); }
        self.retry_read.store(true, Ordering::Release);
        Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<VirtualStateProcessor>(
            "GC2 publication", "storage budget paused before staging",
        ))
    }

    pub(super) fn reservation_fault(
        &self, reason: kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1,
    ) -> PalwLocalTransitionFaultV1 {
        if matches!(&reason, kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::Unsupported { .. }) {
            self.retry_read.store(true, Ordering::Release);
        }
        PalwLocalTransitionFaultV1::Resource(reason)
    }

    pub(super) fn retry_delay(&self, delay: &mut std::time::Duration) -> Option<std::time::Duration> {
        use std::time::Duration;
        if !self.retry_read.swap(false, Ordering::AcqRel) {
            *delay = Duration::ZERO;
            return None;
        }
        *delay = delay.saturating_mul(2).clamp(Duration::from_millis(250), Duration::from_secs(30));
        Some(*delay)
    }

    fn schedule(&self, sender: &CrossbeamSender<VirtualStateProcessingMessage>) {
        // An AcqRel swap even on an already pending wake chains all
        // producers to the consumer's acquire before reading the DB.
        if !self.queued.swap(true, Ordering::AcqRel) && sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2).is_err() {
            // The production channel is unbounded. Never latch a failed send.
            self.queued.store(false, Ordering::Release);
        }
    }

    pub(super) fn take_batch(&self, messages: &[VirtualStateProcessingMessage]) {
        // Disarm only for the batch which actually contains the wake.
        // Producers racing AFTER this point enqueue a new resolution,
        // including a continuation requested by resolution itself.
        if messages.iter().any(|m| matches!(m, VirtualStateProcessingMessage::ReevaluateGc2)) {
            self.queued.swap(false, Ordering::AcqRel);
        }
    }
}

impl VirtualStateProcessor {
    pub(super) fn request_gc2_resolution(&self) {
        self.gc2_wake.schedule(&self.gc2_resolve_sender);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_resume_retries_only_typed_preparation_reads_and_resets_after_recovery() {
        use kaspa_database::prelude::StoreError;
        use std::time::Duration;
        let wake = Wake::default();
        let mut delay = Duration::ZERO;
        for _ in 0..12 {
            let reason = wake.read_fault(StoreError::LocalResourceUnavailable("reservation".into()));
            assert!(matches!(reason, PalwLocalTransitionFaultV1::Resource(_)));
            assert!(wake.retry_delay(&mut delay).is_some());
        }
        assert_eq!(delay, Duration::from_secs(30));
        let cause = wake.read_fault(StoreError::DataInconsistency("bad root".into()));
        assert!(matches!(cause, PalwLocalTransitionFaultV1::Context(_)));
        assert_eq!(wake.retry_delay(&mut delay), None);
        let _ = wake.read_fault(StoreError::LocalResourceUnavailable("reservation".into()));
        assert_eq!(wake.retry_delay(&mut delay), Some(Duration::from_millis(250)));
        assert_eq!(wake.retry_delay(&mut delay), None);
        use std::io::{Error, ErrorKind};
        let _ = wake.history_fault(Error::from(ErrorKind::StorageFull));
        assert_eq!(wake.retry_delay(&mut delay), Some(Duration::from_millis(250)));
        for kind in [ErrorKind::WouldBlock, ErrorKind::InvalidData, ErrorKind::Interrupted] {
            let _ = wake.history_fault(Error::from(kind));
            assert_eq!(wake.retry_delay(&mut delay), None);
        }
    }

    #[test]
    fn bounded_history_wakes_rearm_before_resolution_and_survive_send_failure() {
        let wake = Wake::default();
        let (dead, rx) = crossbeam_channel::unbounded();
        drop(rx);
        wake.schedule(&dead);
        let (tx, rx) = crossbeam_channel::unbounded();
        std::thread::scope(|group| {
            for _ in 0..4 {
                group.spawn(|| {
                    for _ in 0..4096 {
                        wake.schedule(&tx);
                    }
                });
            }
        });
        let first = rx.try_recv().unwrap();
        assert!(rx.is_empty());
        wake.take_batch(&[]);
        wake.schedule(&tx);
        assert!(rx.is_empty());
        wake.take_batch(&[first]);
        wake.schedule(&tx);
        wake.schedule(&tx);
        let next = rx.try_recv().unwrap();
        assert!(rx.is_empty());
        wake.take_batch(&[next]);
        wake.schedule(&tx);
        assert_eq!(rx.len(), 1);
    }
}
