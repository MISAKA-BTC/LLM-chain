//! Local-only fence for pool decisions made without a writer. The native
//! API reads one atomic publication counter, not a ledger or a store lock.
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct PoolView<'a> {
    api: &'a dyn ConsensusApi,
    generation: Option<u64>,
}

impl<'a> PoolView<'a> {
    pub(crate) fn capture(api: &'a dyn ConsensusApi) -> Self {
        Self { api, generation: api.palw_producer_read_generation_v1() }
    }

    pub(super) fn current(self, manager: &MiningManager) -> bool {
        let observed = self.api.palw_producer_read_generation_v1();
        // Compatibility for unversioned legacy implementations only.
        // Loss of a pinned generation or receipt support is never success.
        observed == self.generation && (observed.is_some() || manager.selected_profile.get().is_none())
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
