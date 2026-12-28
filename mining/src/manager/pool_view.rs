//! Local-only fence for pool decisions made without a writer. The native
//! API reads one atomic publication counter, not a ledger or a store lock.
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct PoolView<'a> {
    pub(super) api: &'a dyn ConsensusApi,
    generation: Option<u64>,
}

impl<'a> PoolView<'a> {
    pub(crate) fn capture(api: &'a dyn ConsensusApi) -> Self {
        Self { api, generation: api.palw_producer_read_generation_v1() }
    }

    #[cfg(feature = "evm")]
    pub(super) fn at_generation(api: &'a dyn ConsensusApi, generation: u64) -> Self {
        Self { api, generation: Some(generation) }
    }

    pub(super) fn current(self, manager: &MiningManager) -> bool {
        self.same_publication(manager) && manager.consensus_owner.as_ref().is_none_or(|owner| {
            owner.upgrade().is_some_and(|live| live.is_current_consensus_v1(self.api))
        })
    }

    // Called under a pool writer. Never wait for a swap or pending prune.
    // Do not call current() under the manager guard: that would re-enter it.
    pub(super) fn try_update<T>(self, manager: &MiningManager, change: impl FnOnce() -> T) -> Option<T> {
        let apply = || self.same_publication(manager).then(change);
        match &manager.consensus_owner {
            Some(owner) => owner.upgrade()?.try_with_current_consensus_v1(self.api, apply).flatten(),
            None => apply(),
        }
    }

    fn same_publication(self, manager: &MiningManager) -> bool {
        let observed = self.api.palw_producer_read_generation_v1();
        // Compatibility for unversioned legacy implementations only.
        // Loss of a pinned generation or receipt support is never success.
        observed == self.generation && (observed.is_some() || (manager.consensus_owner.is_none() && manager.selected_profile.get().is_none()))
    }
}

// An input can move between the ledger and the pool during a read. A
// same-ID replacement of the parent is also a different signed witness.
pub(super) fn same_parents(pool: &Mempool, tx: &Transaction, expected: &[Option<Arc<Transaction>>]) -> bool {
    expected.len() == tx.inputs.len() && tx.inputs.iter().zip(expected).all(|(input, before)| {
        match (before, pool.pooled_witness(&input.previous_outpoint.transaction_id)) {
            (None, None) => true,
            (Some(old), Some(current)) => Arc::ptr_eq(old, current),
            _ => false,
        }
    })
}
