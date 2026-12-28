//! A realtime EXEC attempt has one absolute cut, including retries. Limit
//! lock admission, never interrupt a pool mutation once it has started.
use super::*;
use parking_lot::{RwLockReadGuard, RwLockWriteGuard};
use std::time::Instant;

fn before_cut<T>(guard: T, deadline: Option<Instant>) -> Result<T, BlockRuleError> {
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(BlockRuleError::LocalExecTemplateExpired);
    }
    Ok(guard)
}

impl MiningManager {
    pub(super) fn template_read_until(&self, deadline: Option<Instant>) -> Result<RwLockReadGuard<'_, Mempool>, BlockRuleError> {
        let pool = match deadline {
            Some(end) => self.mempool.try_read_until(end).ok_or(BlockRuleError::LocalExecTemplateExpired)?,
            None => self.mempool.read(),
        };
        before_cut(pool, deadline)
    }

    pub(super) fn template_write_until(&self, deadline: Option<Instant>) -> Result<RwLockWriteGuard<'_, Mempool>, BlockRuleError> {
        let pool = match deadline {
            Some(end) => self.mempool.try_write_until(end).ok_or(BlockRuleError::LocalExecTemplateExpired)?,
            None => self.mempool.write(),
        };
        before_cut(pool, deadline)
    }
}

impl MiningSelectorFactory<'_> {
    pub(super) fn template_pool(&self) -> Result<RwLockReadGuard<'_, Mempool>, BlockRuleError> {
        self.manager.template_read_until(self.realtime_exec_deadline())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutils::consensus_mock::ConsensusMock;
    use kaspa_consensus_core::tx::{ScriptPublicKey, scriptvec};
    use std::time::Duration;

    fn manager() -> MiningManager {
        MiningManager::new(1_000, true, 500_000, Some(u64::MAX), Arc::new(MiningCounters::default()))
    }

    #[test]
    fn expired_selector_never_looks_like_a_successful_empty_batch() {
        let manager = manager();
        let expired = ExecRefill { deadline: Instant::now(), select: &|_, _| Default::default(), deferred: Default::default() };
        let mut factory = MiningSelectorFactory {
            manager: &manager,
            exec_tx: true,
            exec_refill: Some(&expired),
            recovery: None,
            scanned_elected_keys: Default::default(),
            split_orders: Default::default(),
        };
        assert!(matches!(factory.try_build_selector(None), Err(BlockRuleError::LocalExecTemplateExpired)));
        assert!(matches!(factory.try_build_selector_with_native_carriage(None, None), Err(BlockRuleError::LocalExecTemplateExpired)));
        assert!(factory.funded_original_candidates().is_empty());
        assert_eq!(manager.original_turn.load(std::sync::atomic::Ordering::Relaxed), 0);
        factory.exec_refill = None;
        assert!(factory.try_build_selector(None).unwrap().select_transactions().is_empty());
        assert!(factory.try_build_selector_with_native_carriage(None, None).unwrap().select_transactions().is_empty());
    }

    #[test]
    fn busy_frontier_cannot_keep_the_exec_turn_after_the_slot() {
        let manager = manager();
        let consensus = ConsensusMock::new();
        let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
        let writer = manager.mempool.write();
        let refill = ExecRefill {
            deadline: Instant::now() + Duration::from_millis(5),
            select: &|_, _| panic!("selection started without a pool snapshot"),
            deferred: Default::default(),
        };
        let result = manager.template_for_producer(&consensus, &miner, TemplatePurpose::RealtimeTx(&refill));
        assert!(matches!(
            result,
            Err(MiningManagerError::BlockTemplateBuilderError(BuilderError::ConsensusError(BlockRuleError::LocalExecTemplateExpired)))
        ));
        drop(writer);
        manager.template_for_producer(&consensus, &miner, TemplatePurpose::ScheduledTx).unwrap();
    }
}
