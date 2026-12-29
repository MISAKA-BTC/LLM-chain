//! Unpinned restarts have no imported generation to drive verify_recovery_v1.
//! Keep the prior publication fenced until the same authenticated observations
//! and existing virtual fold have been reconstructed. Nothing is persisted here.
use super::*;
use crate::{
    consensus::reader_store_io_error,
    model::stores::gc2_ledger::{DbGc2LedgerStore, Gc2VirtualPublication, reserve_virtual_diff},
};
use kaspa_consensus_core::palw_gc2::profile::Gc2Profile;
use std::io;

// Keep the checked prior generation separate from an unpublished
// successor. Rebuilding the old index on each resolver slice would
// continually reset the scorer of the new root after a crash.
#[derive(Default)]
pub(super) struct ReplayFence(std::sync::atomic::AtomicU8);
impl ReplayFence {
    const READING: u8 = 1;
    const WAITING_FOR_PUBLICATION: u8 = 2;
    pub(super) fn begin(&self) {
        self.0.store(Self::READING, Ordering::Release);
    }
    pub(super) fn needs_history(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::READING
    }
    pub(super) fn checked(&self, confirmed: bool, unchanged: bool, pending: bool) -> bool {
        let retain = confirmed && unchanged && !pending;
        self.0.store(if retain { 0 } else { Self::WAITING_FOR_PUBLICATION }, Ordering::Release);
        retain
    }
    pub(super) fn published(&self) {
        self.0.store(0, Ordering::Release);
    }
    fn held(&self) -> bool {
        self.0.load(Ordering::Acquire) != 0
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn replay_error(error: RuleError) -> io::Error {
    use crate::model::stores::gc2_bootstrap::recovery::availability::{Wait, native};
    use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Context;
    match error {
        RuleError::ConsensusExiting => io::ErrorKind::Interrupted.into(),
        RuleError::LocalNativeCapacityUnavailable(why) | RuleError::LocalNativeStateContextUnavailable(Context::Capacity(why)) => {
            native(why)
        }
        RuleError::LocalNativeStateContextUnavailable(Context::CapacityUnavailable) => {
            Wait::Memory.error("GC2 virtual acceptance workspace unavailable")
        }
        RuleError::LocalNativeStateContextUnavailable(Context::HistoryUnavailable) => {
            super::palw_historical_state_v1::missing_history_v1("GC2 virtual acceptance history is incomplete")
        }
        RuleError::LocalNativeStateContextUnavailable(Context::StoreUnreadable) => {
            invalid("GC2 virtual acceptance overlay is inconsistent")
        }
        _ => invalid("GC2 virtual acceptance could not replay the stored parent groups"),
    }
}

fn require_roundtrip(saved: &UtxoDiff, reproduced: &UtxoDiff, residual: &UtxoDiff) -> io::Result<()> {
    if !residual.add.is_empty() || !residual.remove.is_empty() || saved != reproduced {
        return Err(invalid("GC2 virtual replay did not reproduce the exact UTXO overlay"));
    }
    Ok(())
}

fn require_order(actual: Option<BlockHash>, stored: BlockHash) -> io::Result<()> {
    if actual != Some(stored) || stored == BlockHash::default() {
        return Err(invalid("GC2 reconstructed effective order differs from published acceptance"));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(crate) fn gc2_replay_pending_v1(&self) -> bool {
        self.gc2_reopen.held()
    }

    pub(super) fn gc2_replay_order_v1(
        &self,
        profile: Gc2Profile,
        state: &VirtualState,
        row: Gc2VirtualPublication,
        stores: &VirtualStores,
    ) -> io::Result<()> {
        let view = self.palw_historical_view_checked_v1()?;
        row.check_view(profile, state).map_err(reader_store_io_error)?;
        let tip = self.gc2_virtual_ledger_tip_store_v1(state).map_err(reader_store_io_error)?;
        if tip != row.ledger_tip {
            return Err(invalid("GC2 virtual acceptance lost its SecurityParent"));
        }
        let parent = self.palw_certificate_state_v1(tip, Some(view))?;
        if parent.committed_root() != row.parent_palw_commitment {
            return Err(invalid("GC2 virtual acceptance parent changed"));
        }
        // Reverse the existing virtual diff, then use the ordinary group and
        // transaction fold. The flattened tx list alone omits empty groups,
        // source positions and the adopted codec. Never choose today's tips.
        {
            let order = self.gc2_effective_order_inner_checked_v1(profile, tip, &state.parents)?;
            for &block in order.blocks() {
                self.gc2_recovery_guard_v1(view)?;
                let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
                super::gc2_history_checked_v1::check_history_header_v1(&header, block)?;
                let body = self.block_transactions_store.get(block).map_err(reader_store_io_error)?;
                if body.first().is_none_or(|tx| !tx.is_coinbase()) || calc_hash_merkle_root(body.iter()) != header.hash_merkle_root {
                    return Err(invalid("GC2 restored virtual body differs from its original header"));
                }
            }
        }
        let reverse_owner = reserve_virtual_diff(state).map_err(reader_store_io_error)?;
        let mut reverse = state.utxo_diff.clone().to_reversed();
        if let Some(owner) = &reverse_owner {
            owner.materialized_v1();
        }
        let multiset = self.utxo_multisets_store.get(tip).map_err(reader_store_io_error)?;
        let (next, order) = self
            .calculate_virtual_fold_v1(
                stores,
                state.parents.clone(),
                state.ghostdag_data.clone(),
                multiset,
                &mut reverse,
                &self.initial_active_bond_view(),
                Some(&parent),
            )
            .map_err(replay_error)?;
        self.check_palw_historical_state_v1(&parent)?;
        self.check_palw_historical_view_v1(&view)?;
        require_order(order, row.effective_order)?;
        // UTXO composition cancels matching outpoints by DAA. Compare the
        // full entries as well so a changed amount or script cannot cancel.
        require_roundtrip(&state.utxo_diff, &next.utxo_diff, &reverse)?;
        row.check_view(profile, &next).map_err(reader_store_io_error)
    }

    // Only the virtual worker can finish a local restart. This read never
    // installs a confirmation for a legacy row: the worker must republish.
    pub(super) fn replay_gc2_publication_v1(&self, profile: Gc2Profile, stores: &VirtualStores) -> io::Result<bool> {
        let (generation, state, row) = self.lkg_virtual_state.load_gc2_versioned();
        let row = row.ok_or_else(|| invalid("GC2 restart missing virtual publication"))?;
        let view = self.palw_historical_view_checked_v1()?;
        let store = DbGc2LedgerStore::new(self.db.clone());
        if store.virtual_record().map_err(reader_store_io_error)? != Some(row) {
            return Err(invalid("GC2 reopen changed the durable virtual publication"));
        }
        row.check_view(profile, &state).map_err(reader_store_io_error)?;
        self.gc2_recovery_distance_v1(profile, view, profile.manifest().bootstrap.block, row.ledger_tip)?;
        self.reopen_gc2_observations_v1(profile, view, row, true)?;
        self.gc2_replay_order_v1(profile, &state, row, stores)?;
        self.gc2_recovery_guard_v1(view)?;
        if self.lkg_virtual_state.load_versioned().0 != generation {
            return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed(
                "GC2 restart changed publication",
            ));
        }
        Ok(row.confirmed_head().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_keeps_capacity_missing_history_and_contradictory_overlays_distinct() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Context;
        let why = |reason| replay_error(RuleError::LocalNativeStateContextUnavailable(reason));
        assert!(matches!(Wait::classify(&why(Context::CapacityUnavailable)), Some(Wait::Memory)));
        let absent = why(Context::HistoryUnavailable);
        assert_eq!(absent.kind(), io::ErrorKind::WouldBlock);
        assert!(Wait::classify(&absent).is_none());
        assert_eq!(why(Context::StoreUnreadable).kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn reopen_holds_contradictory_utxo_steps_and_rejects_same_daa_value_changes() {
        use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
        let mut saved = UtxoDiff::default();
        let key = TransactionOutpoint::new(BlockHash::from_u64_word(5), 0);
        saved.add.insert(key, UtxoEntry::new(12, Default::default(), 4, false));
        let mut overlay = saved.clone();
        assert!(matches!(compose_virtual_diff_v1(&mut overlay, &saved), Err(PalwLocalTransitionFaultV1::Context(_))));
        assert_eq!(overlay, saved);
        assert!(require_roundtrip(&saved, &saved, &overlay).is_err());
        compose_virtual_diff_v1(&mut overlay, &saved.as_reversed()).unwrap();
        require_roundtrip(&saved, &saved, &overlay).unwrap();
        let mut changed = saved.clone();
        changed.add.get_mut(&key).unwrap().amount += 1;
        assert!(require_roundtrip(&saved, &changed, &overlay).is_err());
    }

    #[test]
    fn pending_finals_survive_history_slices_without_restarting_the_old_credit_cursor() {
        let fence = ReplayFence::default();
        assert!(!fence.held());
        fence.begin();
        for _ in 0..3 {
            // No transition on a partial read, rejected order or unavailable parent.
            assert!(fence.needs_history() && fence.held());
        }
        assert!(!fence.checked(true, true, true));
        for _ in 0..3 {
            // The full observed root now owns the scoring continuation.
            assert!(!fence.needs_history() && fence.held());
        }
        fence.published();
        assert!(!fence.needs_history() && !fence.held());
        fence.begin();
        assert!(fence.needs_history() && fence.held());
    }

    #[test]
    fn only_reauthenticated_unchanged_confirmed_publications_can_retain_the_generation() {
        for (confirmed, unchanged, pending, retained) in
            [(true, true, false, true), (false, true, false, false), (true, false, false, false), (true, true, true, false)]
        {
            let fence = ReplayFence::default();
            fence.begin();
            assert_eq!(fence.checked(confirmed, unchanged, pending), retained);
            assert_eq!(fence.held(), !retained);
            assert!(!fence.needs_history());
        }
    }

    #[test]
    fn reopened_virtual_requires_the_complete_group_commitment() {
        let stored = BlockHash::from_u64_word(1);
        assert!(require_order(Some(stored), stored).is_ok());
        for absent_or_other in [None, Some(BlockHash::from_u64_word(2)), Some(BlockHash::default())] {
            assert!(require_order(absent_or_other, stored).is_err());
        }
        assert!(require_order(Some(BlockHash::default()), BlockHash::default()).is_err());
    }
}
