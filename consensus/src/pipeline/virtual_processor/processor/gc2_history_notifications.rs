//! During cold verification, many bounded history continuations can run
//! before the virtual worker starts. ReevaluateGc2 has no payload: one
//! queued wake covers all observations visible before the next resolution.
use super::{CrossbeamSender, VirtualStateProcessingMessage, VirtualStateProcessor};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Wake(AtomicBool);

impl Wake {
    fn schedule(&self, sender: &CrossbeamSender<VirtualStateProcessingMessage>) {
        // An AcqRel swap even on an already pending wake chains all
        // producers to the consumer's acquire before reading the DB.
        if !self.0.swap(true, Ordering::AcqRel) && sender.try_send(VirtualStateProcessingMessage::ReevaluateGc2).is_err() {
            // The production channel is unbounded. Never latch a failed send.
            self.0.store(false, Ordering::Release);
        }
    }

    pub(super) fn take_batch(&self, messages: &[VirtualStateProcessingMessage]) {
        // Disarm only for the batch which actually contains the wake.
        // Producers racing AFTER this point enqueue a new resolution,
        // including a continuation requested by resolution itself.
        if messages.iter().any(|m| matches!(m, VirtualStateProcessingMessage::ReevaluateGc2)) {
            self.0.swap(false, Ordering::AcqRel);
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
