//! Header context for the consensus-derived archived native settlement row.
//! Historical references below the import boundary do not create EVM heads;
//! positive head certification still requires the ordinary executed-chain walk.
use super::super::gc2_history_checked_v1::check_history_header_v1;
use super::*;
use crate::processes::reachability::ReachabilityError;
use kaspa_consensus_core::{
    palw_native_resource_v1::NativeCoverageV1,
    palw_native39_settlement_checkpoint_v1::read_native39_settlement_checkpoint_v1,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as ContextFault,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error},
};
use kaspa_database::prelude::{StoreError, StoreResult};

// The consensus callback speaks PalwStateV2Error. Keep the actual store
// error for the reader so that disk pressure, a missing key and malformed
// bytes survive that callback without parsing the diagnostic string.
#[derive(Default)]
pub(super) struct CheckpointRead(Option<StoreError>);

impl CheckpointRead {
    pub(super) fn failure(&mut self, component: &'static str, error: StoreError) -> PalwStateV2Error {
        let state = match &error {
            StoreError::LocalResourceUnavailable(_) => {
                PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<PalwChainStateV2>(component, &error.to_string()))
            }
            StoreError::KeyNotFound(_) => PalwStateV2Error::NativeContextUnavailable(ContextFault::HistoryUnavailable),
            StoreError::DbError(db) if !matches!(db.kind(), rocksdb::ErrorKind::Corruption | rocksdb::ErrorKind::NotFound) => {
                PalwStateV2Error::NativeContextUnavailable(ContextFault::StoreUnreadable)
            }
            _ => PalwStateV2Error::CarriageInconsistent(format!("{component}: {error}")),
        };
        self.0 = Some(error);
        state
    }

    fn ancestry(&mut self, error: ReachabilityError) -> PalwStateV2Error {
        match error {
            ReachabilityError::StoreError(store) => self.failure("native checkpoint ancestry", store),
            other => PalwStateV2Error::CarriageInconsistent(format!("native checkpoint ancestry: {other}")),
        }
    }

    fn reader_error(self, error: PalwStateV2Error) -> StoreError {
        if let Some(store) = self.0 {
            return store;
        }
        match error {
            PalwStateV2Error::NativeResource(_) | PalwStateV2Error::NativeContextUnavailable(_) => {
                StoreError::LocalResourceUnavailable(error.to_string())
            }
            other => StoreError::DataInconsistency(other.to_string()),
        }
    }
}

pub(super) fn checked_header(block: BlockHash, header: Arc<Header>) -> StoreResult<Arc<Header>> {
    check_history_header_v1(&header, block).map_err(|e| StoreError::DataInconsistency(e.to_string()))?;
    Ok(header)
}

impl VirtualStateProcessor {
    /// The witness child may be the first block above the fence. Its parent
    /// snapshot still belongs to the old rules, even on that import.
    pub(in crate::pipeline::virtual_processor::processor) fn validate_first_exec_checkpoint_v4(
        &self,
        state: &PalwChainStateV2,
    ) -> Result<(), PalwStateV2Error> {
        self.first_exec_headers_v4(state, &mut CheckpointRead::default())
    }

    fn first_exec_headers_v4(&self, state: &PalwChainStateV2, read: &mut CheckpointRead) -> Result<(), PalwStateV2Error> {
        let Some(fence) = self.native_redemption_params_v33.palw_first_lead_t12.filter(|f| f.exec_history.is_some()) else {
            return Ok(());
        };
        let point =
            state.last_point().ok_or_else(|| PalwStateV2Error::CarriageInconsistent("missing first EXEC state point".into()))?;
        let daa = self
            .headers_store
            .get_header(point.block)
            .and_then(|header| checked_header(point.block, header))
            .map_err(|error| read.failure("first EXEC checkpoint header", error))?
            .daa_score;
        if daa != point.daa_score || !fence.exec_checkpoint_matches(daa, state.bond_budget()) {
            return Err(PalwStateV2Error::CarriageInconsistent("first EXEC pool differs from checkpoint height or allocation".into()));
        }
        Ok(())
    }

    pub(crate) fn validate_reader_native_checkpoint_v1(
        &self,
        state: &PalwChainStateV2,
        params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
        boundary_blue: u64,
    ) -> kaspa_database::prelude::StoreResult<()> {
        let mut read = CheckpointRead::default();
        kaspa_consensus_core::palw_native39_frontier_v1::validate_native39_frontier_context_v1(
            state,
            params,
            self.palw_exec_quantum_maturity_daa,
        )
        .and_then(|()| self.check_native_headers_v1(state, boundary_blue, &mut read))
        .map_err(|why| read.reader_error(why))
    }

    pub(crate) fn validate_native_checkpoint_headers_v1(
        &self,
        state: &PalwChainStateV2,
        boundary_blue: u64,
    ) -> Result<(), PalwStateV2Error> {
        self.check_native_headers_v1(state, boundary_blue, &mut CheckpointRead::default())
    }

    fn check_native_headers_v1(
        &self,
        state: &PalwChainStateV2,
        boundary_blue: u64,
        read: &mut CheckpointRead,
    ) -> Result<(), PalwStateV2Error> {
        self.validate_minimal_gc2_activation_history_v1(state)?;
        self.first_exec_headers_v4(state, read)?;
        self.check_maturity_checkpoint_profile_v1(state)?;
        state.check_moe3_funding_headers(&self.native_redemption_params_v33, |block| {
            // An older award can predate retained headers. Only an
            // explicit absent key may reach the optional DAA policy.
            match self.headers_store.get_header(block).and_then(|header| checked_header(block, header)) {
                Ok(header) => Ok(Some(header.daa_score)),
                Err(StoreError::KeyNotFound(_)) => Ok(None),
                Err(error) => Err(read.failure("MOE3 funding header", error)),
            }
        })?;
        kaspa_consensus_core::palw_state_v2::validate_fact_archives_context_v1(state, &self.native_redemption_params_v33)?;
        let Some(row) = read_native39_settlement_checkpoint_v1(state)? else { return Ok(()) };
        let invalid = |why: &str| PalwStateV2Error::CarriageInconsistent(why.into());
        let Some(retirement) = self.palw_dns_retirement else { return Err(invalid("native archived settlement policy absent")) };
        if row.ruleset != self.native_ruleset_at(row.point.daa_score)
            || row.policy_id != retirement.settlement.id()
            || row.retirement_daa != retirement.activation.daa_score()
            || row.effect.daa_score < self.evm_activation_daa_score
        {
            return Err(invalid("native archived settlement policy/ruleset differs from this node"));
        }
        let tip = state.last_point().ok_or_else(|| invalid("native checkpoint has no state point"))?;
        let mut check_point = |point: &PalwBlockContextV2| -> Result<(), PalwStateV2Error> {
            if point.blue_score < boundary_blue {
                return Ok(());
            }
            let header = self
                .headers_store
                .get_header(point.block)
                .and_then(|header| checked_header(point.block, header))
                .map_err(|error| read.failure("required native checkpoint header", error))?;
            if header.daa_score != point.daa_score || header.blue_score != point.blue_score {
                return Err(invalid("native checkpoint point clock differs from its actual header"));
            }
            let ancestor = point.block == tip.block
                || self.reachability_service.try_is_dag_ancestor_of(point.block, tip.block).map_err(|error| read.ancestry(error))?;
            if !ancestor {
                return Err(invalid("native checkpoint reference is outside this state point's DAG ancestry"));
            }
            Ok(())
        };
        for point in [&row.effect, &row.point, &row.parent] {
            check_point(point)?;
        }
        if row.frontier != row.effect.block || row.frontier_blue != row.effect.blue_score {
            return Err(invalid("archived frontier is not the exact irreversible native effect"));
        }
        if row.point.blue_score >= boundary_blue {
            let header = self
                .headers_store
                .get_header(row.point.block)
                .and_then(|header| checked_header(row.point.block, header))
                .map_err(|error| read.failure("native certification header", error))?;
            if header.palw_state_root != row.parent_committed_root_v1(self.palw_fork_choice_commitment_v1)
                || !header.direct_parents().contains(&row.parent.block)
            {
                return Err(invalid("native archival checkpoint parent commitment/header differs"));
            }
            if row.parent.blue_score >= boundary_blue {
                let parent = self
                    .ghostdag_store
                    .get_selected_parent(row.point.block)
                    .map_err(|error| read.failure("native certification selected parent", error))?;
                if parent != row.parent.block {
                    return Err(invalid("native certificate parent is not the actual selected parent"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_database::prelude::DbKey;

    #[test]
    fn checkpoint_headers_keep_missing_local_context_distinct_from_damaged_rows() {
        let mut read = CheckpointRead::default();
        let state = read.failure("first EXEC", StoreError::KeyNotFound(DbKey::new(&[1], &[2u8][..])));
        assert!(matches!(state, PalwStateV2Error::NativeContextUnavailable(ContextFault::HistoryUnavailable)));
        assert!(matches!(read.reader_error(state), StoreError::KeyNotFound(_)));
        for component in ["first EXEC", "MOE3 funding", "native certification"] {
            let mut read = CheckpointRead::default();
            let corrupt = read.failure(component, StoreError::DataInconsistency("bad bytes".into()));
            assert!(matches!(corrupt, PalwStateV2Error::CarriageInconsistent(_)));
            assert!(matches!(read.reader_error(corrupt), StoreError::DataInconsistency(_)));
            let mut read = CheckpointRead::default();
            let held = read.failure(component, StoreError::LocalResourceUnavailable("lease".into()));
            assert!(matches!(held, PalwStateV2Error::NativeResource(_)));
            assert!(matches!(read.reader_error(held), StoreError::LocalResourceUnavailable(_)));
        }
        let h = BlockHash::from_u64_word;
        let mut header = Header::new_finalized(
            1,
            vec![vec![h(1)]].try_into().unwrap(),
            h(2),
            h(3),
            h(4),
            12,
            15,
            16,
            0,
            20,
            18u64.into(),
            19,
            h(5),
        );
        let block = header.hash;
        checked_header(block, Arc::new(header.clone())).unwrap();
        header.blue_score += 1;
        assert!(matches!(checked_header(block, Arc::new(header)), Err(StoreError::DataInconsistency(_))));
        let independent = PalwStateV2Error::NativeContextUnavailable(ContextFault::CapacityUnavailable);
        assert!(matches!(CheckpointRead::default().reader_error(independent), StoreError::LocalResourceUnavailable(_)));
    }

    #[test]
    fn native_checkpoint_ancestry_does_not_retry_inconsistent_or_overflowing_paths() {
        for error in
            [ReachabilityError::BadQuery, ReachabilityError::DataInconsistency, ReachabilityError::DataOverflow("depth".into())]
        {
            let mut read = CheckpointRead::default();
            let state = read.ancestry(error);
            assert!(matches!(read.reader_error(state), StoreError::DataInconsistency(_)));
        }
        let mut read = CheckpointRead::default();
        let state = read.ancestry(ReachabilityError::StoreError(StoreError::LocalResourceUnavailable("lease".into())));
        assert!(matches!(read.reader_error(state), StoreError::LocalResourceUnavailable(_)));
    }
}
