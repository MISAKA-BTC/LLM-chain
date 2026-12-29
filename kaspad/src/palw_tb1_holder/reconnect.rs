//! A funded transaction admitted locally before the first peer connects
//! has no remote recipient. Keep only its identity, never a second copy
//! of the spend. The persistent send budget still governs announcements.
use kaspa_consensus_core::{Hash64, api::ConsensusApi, hashing::tx::hash, tx::Transaction};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub(super) struct Notice {
    pub(super) id: Hash64,
    full: Hash64,
    pub(super) tip: Hash64,
    pub(super) epoch: u64,
    generation: u64,
}

impl Notice {
    pub(super) fn new(tx: &Transaction, tip: Hash64, epoch: u64, generation: u64) -> Self {
        Self { id: tx.id(), full: hash(tx), tip, epoch, generation }
    }

    pub(super) fn matches(&self, tx: &Transaction) -> bool {
        self.id == tx.id() && self.full == hash(tx)
    }

    /// Only the published snapshots. Suitable for the final insertion pin.
    pub(super) fn same_view(&self, api: &dyn ConsensusApi) -> bool {
        api.palw_producer_read_generation_v1() == Some(self.generation)
            && api.get_sink() == self.tip
            && api.palw_producer_read_generation_v1() == Some(self.generation)
    }

    pub(super) fn current(&self, api: &dyn ConsensusApi) -> bool {
        crate::gc2_bootstrap::require_local_issuer().is_ok()
            && api.palw_producer_read_generation_v1() == Some(self.generation)
            && !api.is_consensus_in_transitional_ibd_state()
            && api.get_sink() == self.tip
            && api.pruning_import_status().is_ok_and(|(s, stable)| {
                stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported && s.epoch == self.epoch
            })
            && api.palw_producer_read_generation_v1() == Some(self.generation)
    }
}

pub(super) type PollSource = std::sync::Weak<dyn ConsensusApi>;

#[derive(Default)]
pub(super) struct Pending {
    source: Option<PollSource>,
    notices: VecDeque<Notice>,
}

impl Pending {
    /// Tip, import epoch and publication counter may all repeat in a replacement
    /// database. Retire only volatile delivery hints, never the signed journal.
    pub(super) fn bind(&mut self, source: &PollSource) -> bool {
        let replaced = self.source.as_ref().is_some_and(|last| !last.ptr_eq(source));
        if replaced {
            self.notices.clear();
        }
        self.source = Some(source.clone());
        replaced
    }

    pub(super) fn remember(&mut self, notice: Notice) {
        // All notices originate from one local successor service. Never
        // carry them into another import, selected parent or virtual view.
        self.notices.retain(|n| (n.tip, n.epoch, n.generation) == (notice.tip, notice.epoch, notice.generation));
        if !self.notices.iter().any(|n| n.id == notice.id) {
            self.notices.push_back(notice);
        }
    }

    pub(super) fn next(&mut self, connected: bool) -> Option<Notice> {
        if connected { self.notices.pop_front() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };
    fn carrier(sig: u8) -> Transaction {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::default(), 2), vec![sig], 0, 1);
        Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, b"TB1REL03".to_vec())
    }

    #[test]
    fn an_identical_tip_import_and_generation_do_not_keep_notices_on_a_replaced_instance() {
        use std::sync::Arc;
        struct Ledger;
        impl ConsensusApi for Ledger {}
        let old: Arc<dyn ConsensusApi> = Arc::new(Ledger);
        let new: Arc<dyn ConsensusApi> = Arc::new(Ledger);
        let first = Arc::downgrade(&old);
        let next = Arc::downgrade(&new);
        let mut queue = Pending::default();
        let notice = Notice::new(&carrier(1), Hash64::default(), 5, 2);
        assert!(!queue.bind(&first));
        queue.remember(notice);
        assert!(!queue.bind(&Arc::downgrade(&old)));
        assert!(queue.next(true).is_some());
        queue.remember(notice);
        drop(old);
        assert!(first.upgrade().is_none());
        assert!(queue.bind(&next));
        assert!(queue.next(true).is_none());
        queue.remember(notice);
        assert!(!queue.bind(&next));
        assert!(queue.next(true).is_some());
    }

    #[test]
    fn late_peer_only_gets_the_original_signed_identity_once() {
        let signed = carrier(1);
        let n = Notice::new(&signed, Hash64::default(), 5, 2);
        let mut queue = Pending::default();
        queue.remember(n);
        queue.remember(n);
        assert!(queue.next(false).is_none());
        let retained = queue.next(true).unwrap();
        assert!(retained.matches(&signed));
        assert!(!retained.matches(&carrier(2)));
        assert!(queue.next(true).is_none());
    }

    #[test]
    fn branch_import_and_candidate_changes_discard_old_announcements() {
        for (tip, epoch, generation) in [(1, 5, 2), (0, 6, 2), (0, 5, 3)] {
            let mut queue = Pending::default();
            queue.remember(Notice::new(&carrier(1), Hash64::default(), 5, 2));
            queue.remember(Notice::new(&carrier(2), Hash64::from_bytes([tip; 64]), epoch, generation));
            assert!(queue.next(true).unwrap().matches(&carrier(2)));
            assert!(queue.next(true).is_none());
        }
    }

    #[test]
    fn reconnect_requires_the_same_stable_non_importing_view() {
        use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
        struct View {
            generation: Option<u64>,
            tip: Hash64,
            ibd: bool,
            stable: bool,
            state: PruningImportSessionStateV1,
        }
        impl ConsensusApi for View {
            fn get_sink(&self) -> Hash64 {
                self.tip
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                self.ibd
            }
            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                Ok((self.state.clone(), self.stable))
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                self.generation
            }
        }
        let n = Notice::new(&carrier(1), Hash64::default(), 5, 2);
        let mut v = View {
            generation: Some(2),
            tip: n.tip,
            ibd: false,
            stable: true,
            state: PruningImportSessionStateV1 { epoch: 5, ..Default::default() },
        };
        assert!(n.current(&v));
        assert!(n.same_view(&v));
        v.generation = None;
        assert!(!n.current(&v));
        assert!(!n.same_view(&v));
        v.generation = Some(3);
        assert!(!n.current(&v));
        assert!(!n.same_view(&v));
        v.generation = Some(2);
        v.ibd = true;
        assert!(!n.current(&v));
        v.ibd = false;
        v.stable = false;
        assert!(!n.current(&v));
        v.stable = true;
        v.state.utxos_started = true;
        assert!(!n.current(&v));
        v.state.utxos_started = false;
        v.state.epoch = 6;
        assert!(!n.current(&v));
        v.state.epoch = 5;
        v.tip = Hash64::from_bytes([2; 64]);
        assert!(!n.current(&v));
        assert!(!n.same_view(&v));
    }
}
