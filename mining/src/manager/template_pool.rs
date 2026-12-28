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
    fn only_unsigned_builder_contention_or_missing_snapshots_request_a_live_retry() {
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
        let retry = |error| exec_template_wait(&MiningManagerError::BlockTemplateBuilderError(error));
        assert!(retry(BuilderError::ExecBuilderBusy));
        for fault in [Fault::CapacityUnavailable, Fault::HistoryUnavailable] {
            assert!(retry(BuilderError::ConsensusError(BlockRuleError::LocalNativeStateContextUnavailable(fault))));
        }
        for error in [
            BlockRuleError::LocalExecTemplateExpired,
            BlockRuleError::LocalNativeStateContextUnavailable(Fault::StoreUnreadable),
            BlockRuleError::BadPalwCommitmentShape("busy".into()),
        ] {
            assert!(!retry(BuilderError::ConsensusError(error)));
        }
        assert!(!exec_template_wait(&MiningManagerError::LocalSubmissionWithheld("busy".into())));
    }

    #[test]
    fn exec_rejects_retired_owner_and_mid_build_generation_change_on_both_paths() {
        use kaspa_consensus_core::block::VirtualStateApproxId;
        use kaspa_consensusmanager::{ConsensusCtl, ConsensusManager};
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Branch(AtomicU64);
        impl ConsensusCtl for Branch {
            fn start(&self) -> Vec<std::thread::JoinHandle<()>> { unreachable!() }
            fn stop(&self) { unreachable!() }
            fn make_active(&self) { unreachable!() }
        }
        impl ConsensusApi for Branch {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                Some(self.0.load(Ordering::SeqCst))
            }
            fn get_virtual_state_approx_id(&self) -> VirtualStateApproxId {
                ConsensusMock::new().get_virtual_state_approx_id()
            }
            fn get_sink_blue_score(&self) -> u64 { 0 }
            fn build_block_template(
                &self, data: MinerData, selector: Box<dyn TemplateTransactionSelector>, mode: TemplateBuildMode,
            ) -> Result<BlockTemplate, BlockRuleError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                ConsensusMock::new().build_block_template(data, selector, mode)
            }
        }
        let current = Arc::new(Branch(AtomicU64::new(9)));
        let retired = Branch(AtomicU64::new(9));
        let owner = Arc::new(ConsensusManager::from_consensus(current.clone()));
        let manager = manager().with_consensus_owner(&owner);
        let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]);
        let refill = ExecRefill {
            deadline: Instant::now() + Duration::from_secs(10),
            select: &|_, _| Default::default(),
            deferred: Default::default(),
        };
        for branch in [&retired, current.as_ref()] {
            for purpose in [TemplatePurpose::ScheduledTx, TemplatePurpose::RealtimeTx(&refill)] {
                let result = manager.template_for_producer(branch, &miner, purpose);
                assert!(matches!(result, Err(MiningManagerError::LocalSubmissionWithheld(_))));
            }
        }
        assert_eq!(retired.0.load(Ordering::SeqCst), 9, "no attempt on a retired owner");
        assert_eq!(current.0.load(Ordering::SeqCst), 11, "each current build must reach the final publication check");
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
