//! Local authority for a legacy capacity receipt. An unchanged DAA alone
//! does not identify either the selected ledger or the importing instance.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_audit_door_v1::{PalwAuditCandidateV1, PalwAuditEntryV1, palw_audit_on_turn_v1},
    palw_state_v2::PalwBondKeyV2,
};
use std::sync::Weak;

#[derive(Clone)]
pub(super) struct AuditView {
    instance: Weak<dyn ConsensusApi>,
    generation: u64,
    tip: Hash64,
    daa: u64,
    epoch: u64,
}

impl AuditView {
    pub(super) fn read(
        c: &dyn ConsensusApi,
        instance: Weak<dyn ConsensusApi>,
        daa: u64,
        bond: PalwBondKeyV2,
    ) -> Option<(Self, Vec<PalwAuditCandidateV1>)> {
        let generation = c.palw_producer_read_generation_v1()?;
        let (import, stable) = c.pruning_import_status().ok()?;
        if !stable || import.active.is_some() || import.utxos_started || import.utxos_imported {
            return None;
        }
        let view = Self { instance, generation, tip: c.get_checked_sink_v1().ok()?, daa, epoch: import.epoch };
        if !view.current(c) {
            return None;
        }
        let candidates = c.palw_capacity_audit_candidates_v1(bond);
        view.current(c).then_some((view, candidates))
    }

    // Also called inside mempool admission. No blocking import read here.
    pub(super) fn current(&self, c: &dyn ConsensusApi) -> bool {
        std::ptr::addr_eq(self.instance.as_ptr(), c)
            && c.palw_producer_read_generation_v1() == Some(self.generation)
            && c.palw_producer_view_current_v1(self.tip, self.daa, self.epoch)
            && c.palw_producer_read_generation_v1() == Some(self.generation)
    }

    pub(super) fn at(&self, daa: u64) -> bool {
        self.daa == daa
    }
}

// A signed batch is indivisible. A receipt for one settled or replaced
// claim must not be funded just because other claims are still pending.
pub(super) fn offered(entries: &[PalwAuditEntryV1], candidates: &[PalwAuditCandidateV1], bond: &PalwBondKeyV2, daa: u64) -> bool {
    !entries.is_empty()
        && entries.iter().all(|e| {
            candidates.iter().any(|c| {
                c.claim_id == e.claim_id
                    && c.job.execution_root == e.reproduced_root
                    && !c.receipted.contains(bond)
                    && c.receipted.len() < c.k_aud
                    && c.licensed_daa <= daa
                    && palw_audit_on_turn_v1(c, bond, daa)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1, tx::TransactionOutpoint};
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    };

    #[derive(Default)]
    struct Ledger {
        generation: AtomicU64,
        epoch: AtomicU64,
        tip: AtomicU64,
        moving: bool,
        unstable: bool,
    }

    impl ConsensusApi for Ledger {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(self.tip.load(SeqCst))
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((PruningImportSessionStateV1 { epoch: self.epoch.load(SeqCst), ..Default::default() }, !self.unstable))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(SeqCst))
        }
        fn palw_producer_view_current_v1(&self, tip: Hash64, daa: u64, epoch: u64) -> bool {
            tip == self.get_sink() && daa == 27 && epoch == self.epoch.load(SeqCst)
        }
        fn palw_capacity_audit_candidates_v1(&self, _: PalwBondKeyV2) -> Vec<PalwAuditCandidateV1> {
            if self.moving {
                self.generation.fetch_add(1, SeqCst);
            }
            vec![]
        }
    }

    fn read(c: &Arc<Ledger>) -> Option<AuditView> {
        let api: Arc<dyn ConsensusApi> = c.clone();
        let bond = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(1), 3));
        AuditView::read(c.as_ref(), Arc::downgrade(&api), 27, bond).map(|(view, _)| view)
    }
    #[test]
    fn changed_publication_during_candidate_read_is_not_cached() {
        assert!(read(&Arc::new(Ledger { moving: true, ..Default::default() })).is_none());
        assert!(read(&Arc::new(Ledger { unstable: true, ..Default::default() })).is_none());
    }
    #[test]
    fn fee_wait_cannot_cross_a_same_daa_reorg_or_an_import() {
        let c = Arc::new(Ledger::default());
        let view = read(&c).unwrap();
        assert!(view.current(c.as_ref()) && view.at(27) && !view.at(28));
        assert!(!view.current(&Ledger::default()));
        c.tip.store(4, SeqCst);
        assert!(!view.current(c.as_ref()));
        let next = read(&c).unwrap();
        c.epoch.store(2, SeqCst);
        assert!(!next.current(c.as_ref()));
        let pin = read(&c).unwrap();
        c.generation.fetch_add(2, SeqCst);
        assert!(!pin.current(c.as_ref()));
    }
}
