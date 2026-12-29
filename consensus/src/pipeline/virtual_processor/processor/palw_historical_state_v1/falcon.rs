//! First-launch Falcon uses the original accepted carriers. A post-state
//! alone cannot identify a command superseded later in the same block.
use super::super::gc2_history_checked_v1::{check_history_header_v1, reachability_error};
use super::*;
use kaspa_consensus_core::{
    acceptance_data::MergesetBlockAcceptanceData as Group,
    merkle::chained_accepted_id_root,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_state_v2::PalwStateDeltaV2,
    pq_accounts::{LaunchRules, auth_limits::Block as ReplayAuth, check_falcon_history, has_authority_delta, is_authority_carrier},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

fn reserve(bytes: usize) -> io::Result<Option<NativeDemandLeaseV1>> {
    reserve_native_pending_requests_v1(bytes.try_into().map_err(|_| ErrorKind::OutOfMemory)?).map_err(availability::native)
}

/// Reconstruct the original per-transaction charge, including its inputs,
/// before retaining bytes or opening any signatures. Even a superseded
/// command consumes its reservation. This is the authority subset of the
/// accepting block's checks, not a new budget for each contributing group.
fn retain_authority(meter: &mut Option<ReplayAuth>, tx: &Transaction) -> io::Result<bool> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || tx.inputs.is_empty() || !is_authority_carrier(&tx.payload) {
        return Ok(false);
    }
    if let Some(block) = meter {
        block.reserve_native(tx).map_err(|_| invalid("Falcon replay exceeds the original authorization limits"))?;
    }
    Ok(true)
}

// The accepted-ID root sorts its leaves. Group order is separately checked
// against the effective order, and positions against the original bodies.
fn check_ids(parent: BlockHash, prior: Hash64, expected: Hash64, groups: &[Group]) -> io::Result<()> {
    if groups.first().map(|g| g.block_hash) != Some(parent) {
        return Err(invalid("Falcon acceptance belongs to a different parent"));
    }
    let n = groups.iter().try_fold(0usize, |n, g| n.checked_add(g.accepted_transactions.len())).ok_or(ErrorKind::OutOfMemory)?;
    let lease = reserve(n.checked_mul(std::mem::size_of::<Hash64>()).ok_or(ErrorKind::OutOfMemory)?)?;
    let mut ids = Vec::new();
    ids.try_reserve_exact(n).map_err(|_| ErrorKind::OutOfMemory)?;
    ids.extend(groups.iter().flat_map(|g| g.accepted_transactions.iter().map(|row| row.transaction_id)));
    if let Some(lease) = &lease {
        lease.materialized_v1();
    }
    if ids.is_empty() || chained_accepted_id_root(prior, ids) != expected {
        return Err(invalid("Falcon acceptance differs from original ID commitment"));
    }
    Ok(())
}

fn check_staged_roots(point: BlockHash, root: Hash64, at: BlockHash, restored: Hash64) -> io::Result<()> {
    if (point, root) != (at, restored) {
        return Err(invalid("Falcon staging snapshot differs from the imported tip"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Capture {
    tip: BlockHash,
    root: Hash64,
    view: PalwHistoricalViewV1,
    publication: u64,
    sequence: u64,
}

pub(super) struct ColdCursor {
    capture: Capture,
    at: BlockHash,
    state: Arc<NativeChainStateV1>,
}

// Keep only the last fully authenticated edge across a resource wait.
// An interrupted import, replacement of the DB or a new publication
// invalidates even the successful part of a mixed read.
fn retain_on_wait<T>(slot: &mut Option<T>, result: io::Result<()>, current: bool) -> io::Result<()> {
    if !current || !matches!(&result, Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::OutOfMemory)) {
        *slot = None;
    }
    if !current {
        return Err(pending(HistoryGenerationChanged));
    }
    result
}

pub(in super::super) fn walk_fault(error: io::Error) -> PalwStateWalkError {
    use kaspa_consensus_core::{
        palw_native_resource_v1::NativeCoverageV1, palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
        palw_state_v2::PalwStateV2Error,
    };
    if let Some(reason) = error.get_ref().and_then(|e| e.downcast_ref::<NativeCoverageV1>()) {
        return PalwStateWalkError::Resource(reason.clone());
    }
    if error.kind() == ErrorKind::OutOfMemory {
        return PalwStateWalkError::Resource(NativeCoverageV1::unsupported::<NativeChainStateV1>(
            "Falcon historical replay",
            &error.to_string(),
        ));
    }
    if error.kind() == ErrorKind::InvalidData {
        return PalwStateWalkError::Store(kaspa_database::prelude::StoreError::DataInconsistency(error.to_string()));
    }
    PalwStateWalkError::State(PalwStateV2Error::NativeContextUnavailable(PalwSourceBootstrapContextFaultV1::StoreUnreadable))
}

impl VirtualStateProcessor {
    pub(in super::super) fn falcon_history_profile_v1(&self) -> Option<LaunchRules> {
        kaspa_consensus_core::pq_accounts::fresh_falcon_profile(&self.native_redemption_params_v33)
    }

    pub(in super::super) fn check_falcon_edge_v1(&self, parent: &NativeChainStateV1, at: BlockHash, delta: &PalwStateDeltaV2) -> io::Result<()> {
        let Some(profile) = self.falcon_history_profile_v1() else { return Ok(()) };
        let point = &delta.point;
        let header = self.headers_store.get_header(point.block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, point.block)?;
        if (header.daa_score, header.blue_score) != (point.daa_score, point.blue_score)
            || parent.last_point().map_or(self.genesis.hash, |p| p.block) != at
        {
            return Err(invalid("Falcon source clock or selected parent differs"));
        }
        if point.daa_score < profile.activation_daa {
            if has_authority_delta(delta) {
                return Err(invalid("Falcon journal before activation"));
            }
            return Ok(());
        }
        let prior = self.headers_store.get_header(at).map_err(reader_store_io_error)?;
        check_history_header_v1(&prior, at)?;
        if parent.last_point().is_some_and(|p| (p.daa_score, p.blue_score) != (prior.daa_score, prior.blue_score)) {
            return Err(invalid("Falcon parent clock differs from signed history"));
        }
        let data = self.accepted_data_with_parent_v1(point.block, Some(parent))?;
        check_ids(at, prior.accepted_id_merkle_root, header.accepted_id_merkle_root, &data)?;
        // Match UTXO acceptance, including the case of an omitted journal.
        // Retain only authority payloads, never every mergeset body.
        type Carrier = (Vec<u8>, Option<NativeDemandLeaseV1>);
        let mut carriers = Vec::<Carrier>::new();
        // Use the authenticated edge clock for both directions. The current
        // tip and the source groups may be on opposite sides of activation.
        let mut meter = self.transaction_validator.source_auth_meter(point.daa_score);
        self.visit_accepted_groups_v1(&data, |tx| {
            if retain_authority(&mut meter, tx)? {
                let lease = reserve(tx.payload.len().checked_add(std::mem::size_of::<Carrier>()).ok_or(ErrorKind::OutOfMemory)?)?;
                carriers.try_reserve(1).map_err(|_| ErrorKind::OutOfMemory)?;
                let mut bytes = Vec::new();
                bytes.try_reserve_exact(tx.payload.len()).map_err(|_| ErrorKind::OutOfMemory)?;
                bytes.extend_from_slice(&tx.payload);
                if let Some(lease) = &lease {
                    lease.materialized_v1();
                }
                carriers.push((bytes, lease));
            }
            Ok(())
        })?;
        check_falcon_history(parent, delta, &profile, carriers.iter().map(|(bytes, _)| bytes.as_slice()))
    }

    // Called before moving the UTXO diff or publishing a pruning snapshot.
    // Local unavailability must never disqualify an already accepted block.
    pub(in super::super) fn checked_retained_step_v1(
        &self,
        store: &DbPalwStateV2Store,
        params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
        state: &NativeChainStateV1,
        child: BlockHash,
        undo: bool,
    ) -> Result<NativeChainStateV1, PalwStateWalkError> {
        use kaspa_database::prelude::StoreError;
        if self.falcon_history_profile_v1().is_none() {
            let (_, delta) = store.delta_of_retained_v1(child).map_err(|e| match e {
                StoreError::KeyNotFound(_) => PalwStateWalkError::MissingDelta(child),
                other => PalwStateWalkError::Store(other),
            })?;
            return state.try_delta_v1(&delta, params, undo).map_err(PalwStateWalkError::from);
        }
        self.historical_edge_v1(child).and_then(|edge| self.historical_fold_v1(store, state, child, edge, undo)).map_err(walk_fault)
    }

    pub(in super::super) fn checked_repair_path_v1(
        &self,
        store: &DbPalwStateV2Store,
        params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
        mut state: NativeChainStateV1,
        removed: &[BlockHash],
        added: &[BlockHash],
        mut stop: impl FnMut() -> bool,
    ) -> Result<crate::processes::palw_state_walk::PalwStateWalkOutcomeV1, PalwStateWalkError> {
        use crate::processes::palw_state_walk::{PalwStateWalkOutcomeV1 as Outcome, walk_chain_path_retained_until_v1};
        if self.falcon_history_profile_v1().is_none() {
            return walk_chain_path_retained_until_v1(store, params, state, removed, added, stop);
        }
        for (blocks, undo) in [(removed, true), (added, false)] {
            for &child in blocks {
                if stop() {
                    return Ok(Outcome::ConsensusExiting);
                }
                state = self.checked_retained_step_v1(store, params, &state, child, undo)?;
            }
        }
        Ok(if stop() { Outcome::ConsensusExiting } else { Outcome::Complete(state) })
    }

    // Ordinary staging has imported the pruning point, but no subsequent
    // virtual deltas. Its owner holds the import lock across publication.
    // Reopen both durable copies without sharing a speculative tip cache.
    pub(crate) fn validate_falcon_staging_v1(&self, session: PruningImportSessionV1) -> io::Result<()> {
        if self.falcon_history_profile_v1().is_none() {
            return Ok(());
        }
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("Falcon staging parameters unavailable"))?;
        let view = self.palw_historical_view_checked_v1()?;
        if (view.pruning_point, view.epoch) != (session.point, session.epoch) {
            return Err(pending(HistoryGenerationChanged));
        }
        let store = self
            .palw_state_v2_store
            .try_read()
            .ok_or_else(|| pending("Falcon staging store busy"))?
            .clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty);
        let result = (|| {
            let root = {
                let (tip, state) = store
                    .load_tip_retained_v1(params)
                    .map_err(reader_store_io_error)?
                    .ok_or_else(|| missing_history_v1("Falcon staging tip missing"))?;
                if tip != session.point {
                    return Err(invalid("Falcon staging tip differs from import"));
                }
                self.check_pq_restored_state(tip, &state)?;
                state.state_root()
            };
            let (block, state) = store
                .load_pruning_snapshot_retained_v1(params)
                .map_err(reader_store_io_error)?
                .ok_or_else(|| missing_history_v1("Falcon staging snapshot missing"))?;
            check_staged_roots(session.point, root, block, state.state_root())?;
            self.check_pq_restored_state(block, &state)?;
            self.check_restored_market_v1(&state)?;
            // Staging verifies the retained snapshot without the synchronous
            // GC2 history restore used by normal startup and anchor recovery.
            state.check_permanent_lp_history(&self.native_redemption_params_v33)?;
            state.check_retired_pool_history(&self.native_redemption_params_v33)?;
            let expected = Some((block, root));
            if store.tip_key().map_err(reader_store_io_error)? != expected
                || store.pruning_snapshot_key().map_err(reader_store_io_error)? != expected
            {
                return Err(pending(HistoryGenerationChanged));
            }
            Ok(())
        })();
        self.check_palw_historical_view_v1(&view)?;
        result
    }

    // Before workers start, even a cached exact tip must authenticate its
    // retained suffix. Never ask for ancestors behind the adopted boundary.
    pub(in super::super) fn check_falcon_suffix_v1(&self, tip: BlockHash, state: &Arc<NativeChainStateV1>) -> io::Result<()> {
        let Some(rules) = self.falcon_history_profile_v1() else { return Ok(()) };
        let Some(point) = state.last_point() else { return Err(invalid("missing Falcon cold point")) };
        let header = self.headers_store.get_header(tip).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, tip)?;
        if (point.block, point.daa_score, point.blue_score) != (tip, header.daa_score, header.blue_score) {
            return Err(invalid("Falcon cold point differs from header"));
        }
        if point.daa_score < rules.activation_daa || tip == self.genesis.hash {
            return Ok(());
        }
        let params = &self.native_redemption_params_v33;
        let profile = params.isolated_gc2_profile_at(point.daa_score);
        let limit = match profile {
            Some(p) => u64::from(p.manifest().history.max_parent_reads),
            None => params
                .pruning_depth()
                .checked_mul(2)
                .and_then(|n| n.checked_add(2))
                .ok_or_else(|| invalid("Falcon history budget overflow"))?,
        };
        if limit == 0 {
            return Err(invalid("empty Falcon history budget"));
        }
        let view = self.palw_historical_view_checked_v1()?;
        let floor = profile.map_or(view.pruning_point, |p| p.manifest().bootstrap.block);
        let capture = Capture {
            tip,
            root: state.state_root(),
            view,
            publication: self.lkg_virtual_state.load_versioned().0,
            sequence: self.db.latest_sequence_number(),
        };
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| pending("Falcon history store busy"))?.clone();
        let mut slot = self.palw_history_replays.cold.try_lock().ok_or_else(|| pending("Falcon recovery already in progress"))?;
        if slot.as_ref().is_some_and(|old| old.capture != capture) {
            *slot = None;
        }
        let cursor = slot.get_or_insert_with(|| ColdCursor { capture, at: tip, state: Arc::clone(state) });
        let guard = || -> io::Result<bool> {
            self.check_palw_historical_view_v1(&view)?;
            Ok(self.lkg_virtual_state.load_versioned().0 == capture.publication
                && self.db.latest_sequence_number() == capture.sequence)
        };
        let result = (|| loop {
            for _ in 0..limit {
                if cursor.at == floor {
                    if let Some(p) = profile {
                        if self.palw_committed_root_v1(&cursor.state) != p.manifest().bootstrap.palw_state {
                            return Err(invalid("Falcon rewind differs from adopted bootstrap"));
                        }
                    } else if floor != self.genesis.hash {
                        let snapshot = store
                            .pruning_snapshot_key()
                            .map_err(reader_store_io_error)?
                            .ok_or_else(|| missing_history_v1("missing Falcon pruning anchor"))?;
                        if snapshot != (floor, cursor.state.state_root()) {
                            return Err(invalid("Falcon rewind differs from pruning anchor"));
                        }
                    }
                    return self.check_pq_restored_state(cursor.at, &cursor.state);
                }
                if cursor.at == self.genesis.hash {
                    return Err(invalid("Falcon rewind bypassed retained anchor"));
                }
                if cursor.state.last_point().is_some_and(|p| p.daa_score < rules.activation_daa) {
                    return self.check_pq_restored_state(cursor.at, &cursor.state);
                }
                let edge = self.historical_edge_v1(cursor.at)?;
                if edge.parent == cursor.at
                    || edge.parent == BlockHash::default()
                    || !self.reachability_service.try_is_dag_ancestor_of(edge.parent, cursor.at).map_err(reachability_error)?
                {
                    return Err(invalid("Falcon rewind parent is not a strict ancestor"));
                }
                let parent = self.historical_fold_v1(&store, &cursor.state, cursor.at, edge, true)?;
                cursor.at = edge.parent;
                cursor.state = Arc::new(parent);
            }
            if !guard()? {
                return Err(pending(HistoryGenerationChanged));
            }
        })();
        match guard() {
            Ok(current) => retain_on_wait(&mut slot, result, current),
            Err(error) => {
                *slot = None;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::acceptance_data::AcceptedTxEntry;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    // Unsigned frame shapes. No registry, signature or persistent store.
    fn command(n: u64) -> Transaction {
        use kaspa_consensus_core::tx::{TransactionInput, TransactionOutpoint};
        use misaka_pq_auth::account::{COMMAND_MAGIC, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};
        let mut payload = COMMAND_MAGIC.to_vec();
        payload.resize(payload.len() + 66 + KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES, 0);
        let mut script = Vec::new();
        for len in [4628u16, 2592] {
            script.push(0x4d);
            script.extend(len.to_le_bytes());
            script.resize(script.len() + usize::from(len), 0);
        }
        let input = TransactionInput::new(TransactionOutpoint::new(h(n), 0), script, 0, 1);
        Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    #[test]
    fn falcon_replay_shares_one_allowance_across_groups_and_restarts_per_edge() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Scheme, dual};
        let unit = dual().add_checked(Scheme::MlDsa87.cost()).unwrap();
        let count = (BLOCK_MAX.auth_bytes / unit.auth_bytes).min(BLOCK_MAX.checks / unit.checks).min(BLOCK_MAX.units / unit.units);
        for _ in 0..2 {
            let mut edge = Some(ReplayAuth::default());
            for group in [0..count / 2, count / 2..count] {
                for index in group {
                    assert!(retain_authority(&mut edge, &command(index + 1)).unwrap());
                }
            }
            assert_eq!(edge.as_ref().unwrap().used(), unit.times(count).unwrap());
            assert_eq!(retain_authority(&mut edge, &command(count + 1)).unwrap_err().kind(), ErrorKind::InvalidData);
            assert_eq!(edge.unwrap().used(), unit.times(count).unwrap());
        }
    }

    #[test]
    fn replay_input_shape_is_priced_only_for_active_authority_carriers() {
        let mut tx = command(1);
        tx.inputs[0].signature_script.pop();
        let mut meter = Some(ReplayAuth::default());
        assert!(retain_authority(&mut None, &tx).unwrap());
        assert!(retain_authority(&mut meter, &tx).is_err());
        let body = std::mem::take(&mut tx.payload);
        assert!(!retain_authority(&mut meter, &tx).unwrap());
        tx.payload = body;
        tx.inputs.clear();
        assert!(!retain_authority(&mut meter, &tx).unwrap());
        assert_eq!(meter.unwrap().used().checks, 0);
    }

    #[test]
    fn staging_rejects_a_different_branch_even_with_the_same_inner_root() {
        check_staged_roots(h(1), h(2), h(1), h(2)).unwrap();
        for (block, root) in [(h(3), h(2)), (h(1), h(3))] {
            assert_eq!(check_staged_roots(h(1), h(2), block, root).unwrap_err().kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn accepted_history_needs_parent_and_every_id_across_group_boundaries() {
        let mut groups: Vec<_> = (1..=3)
            .map(|n| Group {
                block_hash: h(n),
                accepted_transactions: vec![AcceptedTxEntry {
                    transaction_id: h(n + 10),
                    index_within_block: if n == 1 { 0 } else { 1 },
                }],
            })
            .collect();
        let expected = chained_accepted_id_root(h(9), vec![h(11), h(12), h(13)]);
        check_ids(h(1), h(9), expected, &groups).unwrap();
        for (parent, prior, rows) in [(h(2), h(9), &groups[..]), (h(1), h(8), &groups[..]), (h(1), h(9), &groups[..2])] {
            assert_eq!(check_ids(parent, prior, expected, rows).unwrap_err().kind(), ErrorKind::InvalidData);
        }
        groups[1].accepted_transactions[0].transaction_id = h(15);
        assert_eq!(check_ids(h(1), h(9), expected, &groups).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn cold_replay_resumes_only_verified_edges_and_drops_mixed_generation() {
        let mut slot = Some(h(7));
        assert_eq!(retain_on_wait(&mut slot, Err(missing_history_v1("body")), true).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(slot, Some(h(7)));
        assert!(retain_on_wait(&mut slot, Err(ErrorKind::OutOfMemory.into()), true).is_err());
        assert_eq!(slot, Some(h(7)));
        let err = retain_on_wait(&mut slot, Err(invalid("mixed read")), false).unwrap_err();
        assert!(err.get_ref().unwrap().is::<HistoryGenerationChanged>());
        assert!(slot.is_none());
        for result in [Ok(()), Err(invalid("corrupt row")), Err(ErrorKind::Interrupted.into())] {
            slot = Some(h(7));
            let _ = retain_on_wait(&mut slot, result, true);
            assert!(slot.is_none());
        }
    }

    #[test]
    fn reorg_wait_is_a_local_context_fault_and_invalid_history_stays_distinct() {
        let waiting = walk_fault(missing_history_v1("waiting for authenticated source"));
        assert!(waiting.native_context_v1().is_some());
        assert!(walk_fault(ErrorKind::OutOfMemory.into()).native_capacity_v1().is_some());
        assert!(matches!(
            walk_fault(invalid("source position")),
            PalwStateWalkError::Store(kaspa_database::prelude::StoreError::DataInconsistency(_))
        ));
    }
}
