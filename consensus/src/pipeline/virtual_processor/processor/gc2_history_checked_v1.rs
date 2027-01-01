//! Checked historical owners. Transport/RPC readers retain invalid versus
//! retryable causes; the existing NativeCoverage interfaces remain wrappers.
mod rpc;
mod carrier;
mod debits;
mod acceptance;
pub(super) use acceptance::{matches_ids as matches_accepted_ids, read_group as read_accepted_group};
pub(super) use carrier::CarrierFloorV1;
pub(super) use rpc::ReaderPaths;
use super::*;
use super::gc2_history_v1::LedgerChainPathV1;
use crate::{
    consensus::reader_store_io_error,
    model::stores::gc2_ledger::DbGc2LedgerStore,
    processes::reachability::ReachabilityError,
};
use kaspa_consensus_core::{
    header::GC2_HEADER_VERSION,
    palw_gc2::{
        header::{Gc2AcceptedLink, HeaderBindingError, PinnedGc2Header, SecurityParentFold},
        order::{EffectiveAcceptanceOrder, OrderError, effective_acceptance_order},
        profile::Gc2Profile,
    },
    palw_native_resource_v1::reserve_native_pending_requests_v1,
};
use std::io::{self, Error, ErrorKind};

fn pending(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::new(ErrorKind::WouldBlock, why)
}
fn invalid(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::new(ErrorKind::InvalidData, why)
}
/// Authenticate the key, payload and extension before using its DAA to
/// choose legacy reachability or an accepted GC2 SecurityParent.
pub(super) fn check_history_header_v1(header: &Header, block: BlockHash) -> io::Result<()> {
    header.check_gc2_extension_shape().map_err(|error| invalid(format!("semantic history header shape: {error:?}")))?;
    if header.hash != block || kaspa_consensus_core::hashing::header::hash(header) != block {
        return Err(invalid("semantic history header identity differs"));
    }
    Ok(())
}

pub(super) fn reachability_error(error: ReachabilityError) -> Error {
    match error {
        ReachabilityError::StoreError(error) => reader_store_io_error(error),
        other => invalid(other),
    }
}
fn order_error(error: OrderError<io::Error>) -> Error {
    match error {
        OrderError::Store(error) => error,
        // A bounded historical read cannot prove invalidity by exhaustion.
        OrderError::NativeUnavailable => crate::model::stores::gc2_bootstrap::recovery::availability::Wait::Memory.error("GC2 order workspace unavailable"),
        OrderError::MissingHeader(_) | OrderError::MissingAncestry(_) =>
            super::palw_historical_state_v1::missing_history_v1("GC2 effective history context missing"),
        OrderError::Limit => pending(format!("GC2 effective history: {error:?}")),
        other => invalid(format!("GC2 effective history: {other:?}")),
    }
}
fn binding_error(error: HeaderBindingError) -> Error {
    match error {
        HeaderBindingError::Acceptance(OrderError::NativeUnavailable) =>
            crate::model::stores::gc2_bootstrap::recovery::availability::Wait::Memory.error("GC2 actual-acceptance workspace unavailable"),
        // Here the complete, bounded accepted record is present. Its invalid
        // count/order/root is an inconsistency, not an absent record.
        other => invalid(format!("GC2 accepted fold: {other:?}")),
    }
}

impl VirtualStateProcessor {
    pub(crate) fn history_read_kind_v1(error: &io::Error) -> kaspa_consensus_core::errors::consensus::HistoryReadV1 {
        use crate::processes::palw_state_walk::PalwStateWalkError;
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
        use super::palw_historical_state_v1::{HistoryGenerationChanged, MissingHistory};
        let cause = error.get_ref();
        match cause.and_then(|e| e.downcast_ref::<ConsensusError>()) {
            Some(ConsensusError::History(category, _)) => return *category,
            Some(ConsensusError::BlockNotFound(_) | ConsensusError::HeaderNotFound(_) | ConsensusError::MissingData(_))
                if error.kind() != ErrorKind::InvalidData => return H::Source,
            _ => {}
        }
        match error.kind() {
            ErrorKind::Interrupted => H::Interrupted,
            ErrorKind::InvalidData => H::InvalidData,
            ErrorKind::NotFound => H::Source,
            ErrorKind::WouldBlock if cause.is_some_and(|e| e.is::<HistoryGenerationChanged>()) => H::GenerationChanged,
            ErrorKind::WouldBlock if cause.is_some_and(|e|
                e.is::<HistoricalPathTooLong>() || e.is::<super::gc2_ancestry_v1::Gc2RouteContinuationV1>()) => H::Continue,
            ErrorKind::WouldBlock if cause.is_some_and(|e| e.is::<MissingHistory>() ||
                matches!(e.downcast_ref::<PalwStateWalkError>(),
                    Some(PalwStateWalkError::MissingDelta(_) | PalwStateWalkError::NoAnchor)) ||
                matches!(e.downcast_ref::<kaspa_database::prelude::StoreError>(),
                    Some(kaspa_database::prelude::StoreError::KeyNotFound(_)))) => H::Source,
            _ => match Wait::classify(error) {
                Some(Wait::Memory) => H::Memory,
                Some(Wait::Storage) => H::Storage,
                Some(Wait::Source) => H::Source,
                None => H::Unavailable,
            }
        }
    }

    pub(crate) fn history_read_error_v1(error: io::Error) -> kaspa_consensus_core::errors::consensus::ConsensusError {
        use kaspa_consensus_core::errors::consensus::ConsensusError;
        if let Some(ConsensusError::History(category, message)) = error.get_ref().and_then(|e| e.downcast_ref::<ConsensusError>()) {
            return ConsensusError::History(*category, message.clone());
        }
        ConsensusError::History(Self::history_read_kind_v1(&error), error.to_string())
    }

    /// Only a locally verified, matching four-DB adoption can introduce the first GC2 history.
    pub(crate) fn gc2_verified_bootstrap_v1(&self, profile: Gc2Profile)
        -> io::Result<crate::model::stores::gc2_bootstrap::VerifiedBootstrapV1> {
        crate::model::stores::gc2_bootstrap::installed(profile)
    }

    pub(crate) fn checked_history_scope_v1(&self) -> io::Result<kaspa_consensus_core::api::ChainHistoryScopeV1> {
        Ok(self.palw_historical_view_checked_v1()?.chain_history_scope_v1())
    }

    pub(crate) fn gc2_checked_history_read_v1<T>(&self, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let view = self.palw_historical_view_checked_v1()?;
        let result = read();
        // A concurrent import/pruning publication takes precedence over a
        // possible mismatch in the mixed view. Retry without publishing it.
        self.check_palw_historical_view_v1(&view)?;
        result
    }

    pub(crate) fn gc2_read_parent_state_v1(&self,tip:BlockHash,child:BlockHash,
        visit:&mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2)->io::Result<()>) -> io::Result<()> {
        self.gc2_checked_history_read_v1(|| {
            if !self.gc2_is_chain_ancestor_inner_checked_v1(child,tip)? {return Err(invalid("requested GC2 source is outside its selected history"));}
            let link=self.gc2_accepted_link_inner_checked_v1(child)?;
            let owner=self.palw_historical_parent_checked_v1(&link)?;
            let result=visit(owner.state());
            self.check_palw_historical_state_v1(&owner)?;
            result
        })
    }

    pub(crate) fn gc2_check_panel_origin_v2(
        &self, tip: BlockHash, origin: &kaspa_consensus_core::palw_state_v2::gc2_panel_v2::PanelEnrollmentOriginV2,
    ) -> io::Result<()> {
        self.gc2_checked_history_read_v1(|| {
            let accepting = origin.accepted.block;
            let header = self.headers_store.get_header(accepting).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, accepting)?;
            self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score)
                .filter(|p| p.manifest().version == 2).ok_or_else(|| invalid("P2 enrollment precedes activation"))?;
            let parent = self.with_accepted_link_inner_v1(accepting, |link, accepted| {
                let mut matches = accepted.iter().flat_map(|group| group.accepted_transactions.iter()
                    .filter(|entry| entry.transaction_id == origin.transaction)
                    .map(move |entry| (group.block_hash, entry.index_within_block)));
                if matches.next() != Some((origin.source_block, origin.index_within_block)) || matches.next().is_some() {
                    return Err(invalid("P2 historical acceptance differs from its unique source locator"));
                }
                Ok(link.parent())
            })?;
            if origin.version != 2 || origin.index_within_block == 0 || !self.gc2_is_chain_ancestor_inner_checked_v1(accepting, tip)?
                || parent != origin.selected_parent || header.blue_score != origin.accepted.blue_score
                || header.daa_score != origin.accepted.daa_score
                || self.gc2_palw_inner_root_checked_v1(parent)? != origin.parent_inner_root {
                return Err(invalid("P2 historical enrollment parent or acceptance point differs"));
            }
            // The pinned source is scanned before decoding one transaction. These local
            // work limits can only defer a read, and never disqualify the signed packet.
            let (body, _) = self.block_transactions_store.archive_transaction_with_limits_v2(
                origin.source_block, origin.index_within_block, 64 << 20, 16 << 20,
            ).map_err(reader_store_io_error)?.map_err(pending)?;
            if body.transaction.id() != origin.transaction || !body.transaction.id_is_current()
                || body.transaction.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                || !origin.binds_transaction_v2(&body.transaction)? {
                return Err(invalid("P2 historical transaction differs from its accepted signed enrollment"));
            }
            Ok(())
        })
    }

    pub(crate) fn gc2_effective_order_checked_v1(
        &self, profile: Gc2Profile, security_parent: BlockHash, raw_parents: &[BlockHash],
    ) -> io::Result<EffectiveAcceptanceOrder> {
        self.gc2_checked_history_read_v1(|| self.gc2_effective_order_inner_checked_v1(profile, security_parent, raw_parents))
    }

    pub(super) fn gc2_effective_order_inner_checked_v1(
        &self, profile: Gc2Profile, security_parent: BlockHash, raw_parents: &[BlockHash],
    ) -> io::Result<EffectiveAcceptanceOrder> {
        let parent = self.headers_store.get_header(security_parent).map_err(reader_store_io_error)?;
        check_history_header_v1(&parent, security_parent)?;
        if profile.active_at(parent.daa_score) {
            PinnedGc2Header::read(profile, &parent, security_parent).map_err(binding_error)?;
        } else if parent.version == GC2_HEADER_VERSION {
            return Err(invalid("SecurityParent v3 precedes its adopted activation"));
        }
        effective_acceptance_order(
            profile, security_parent, raw_parents,
            |block| self.headers_store.get_header(block).optional().map_err(reader_store_io_error),
            |low, high| self.reachability_service.try_is_dag_ancestor_of(low, high).map(Some).map_err(reachability_error),
        ).map_err(order_error)
    }

    pub(super) fn gc2_palw_inner_root_checked_v1(&self, block: BlockHash) -> io::Result<Hash64> {
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| pending("native root store is changing"))?;
        let tip = store.tip_key().map_err(reader_store_io_error)?;
        let pruning = store.pruning_snapshot_key().map_err(reader_store_io_error)?;
        let retained = super::palw_historical_state_v1::retained_inner_root_v1(block, tip, pruning, || {
            store.state_root_of(block).optional().map_err(reader_store_io_error)
        })?;
        // Imported checkpoints have no delta row once the servable snapshot
        // has moved forward. Only this exact independently audited root may
        // survive that rotation. A contradictory local row still fails.
        if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile()
            && profile.manifest().bootstrap.block == block
        {
            let audited = self.gc2_verified_bootstrap_v1(profile)?.inner_root_v1();
            if retained.is_some_and(|root| root != audited) {
                return Err(invalid("retained GC2 bootstrap root differs from original audit"));
            }
            return Ok(audited);
        }
        retained.ok_or_else(|| super::palw_historical_state_v1::missing_history_v1("SecurityParent has no retained post-transition native root"))
    }

    pub(crate) fn compact_gc2_body_page(
        &self, sweep: &mut crate::model::stores::block_transactions::BodySweep, idle: std::time::Duration,
    ) -> io::Result<()> {
        use kaspa_database::prelude::StoreError;
        // Single pruning worker. Pin the import epoch through the whole
        // bounded page, including its compare and batch publication.
        let _pruning = self.pruning_lock.blocking_read();
        let view = self.palw_historical_view_checked_v1()?;
        sweep.begin_page(view.chain_history_scope_v1());
        sweep.revisit(self.db.latest_sequence_number(), std::time::Instant::now(), idle);
        let cause = std::cell::Cell::new(None);
        let result = self.block_transactions_store.compact_bodies(sweep, || {
            self.gc2_compaction_guard_v1(view).map_err(|error| {
                cause.set(Some(error));
                StoreError::LocalResourceUnavailable("GC2 body compaction held".into())
            })
        });
        result.map_err(|error| cause.take().unwrap_or_else(|| reader_store_io_error(error)))
    }

    fn gc2_compaction_guard_v1(&self, view: super::palw_historical_state_v1::PalwHistoricalViewV1) -> io::Result<()> {
        if kaspa_utils::storage_budget::global().is_some_and(|b| b.is_paused()) {
            use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
            return Err(Wait::Storage.error("GC2 compaction paused for storage"));
        }
        if crate::consensus::factory::inspecting_stopped_gc2_owner(&self.db) {
            return Err(pending("stopped GC2 inspection cannot compact history"));
        }
        self.gc2_recovery_guard_v1(view)
    }

    pub(crate) fn compact_gc2_link_page(
        &self, sweep: &mut crate::model::stores::gc2_ledger::LinkSweep,
    ) -> io::Result<()> {
        use kaspa_database::prelude::StoreError;
        let _pruning = self.pruning_lock.blocking_read();
        let view = self.palw_historical_view_checked_v1()?;
        self.gc2_compaction_guard_v1(view)?;
        let cause = std::cell::Cell::new(None);
        let transient = |error: io::Error| {
            cause.set(Some(error));
            StoreError::LocalResourceUnavailable("GC2 accepted-link compaction held".into())
        };
        sweep.begin_import(view.chain_history_scope_v1().import_epoch);
        let result = DbGc2LedgerStore::new(self.db.clone()).compact_links(sweep,
            |block| self.gc2_accepted_link_inner_checked_v1(block).map(|link| link.record()).map_err(transient),
            || self.gc2_compaction_guard_v1(view).map_err(transient),
        );
        result.map_err(|error| cause.take().unwrap_or_else(|| reader_store_io_error(error)))
    }

    pub(crate) fn gc2_accepted_link_checked_v1(&self, block: BlockHash) -> io::Result<Gc2AcceptedLink> {
        self.gc2_checked_history_read_v1(|| self.gc2_accepted_link_inner_checked_v1(block))
    }

    pub(super) fn gc2_accepted_link_inner_checked_v1(&self, block: BlockHash) -> io::Result<Gc2AcceptedLink> {
        self.with_accepted_link_inner_v1(block, |link, _| Ok(link))
    }

    // Read the same bounded record that was authenticated by restore_link.
    pub(super) fn with_accepted_link_inner_v1<T>(
        &self, block: BlockHash, visit: impl FnOnce(Gc2AcceptedLink, &AcceptanceData) -> io::Result<T>,
    ) -> io::Result<T> {
        self.with_accepted_link_capped_v1(block, u64::MAX, visit)
    }

    pub(super) fn with_accepted_link_capped_v1<T>(
        &self, block: BlockHash, max_bytes: u64, visit: impl FnOnce(Gc2AcceptedLink, &AcceptanceData) -> io::Result<T>,
    ) -> io::Result<T> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score)
            .ok_or_else(|| invalid("accepted v3 link has no active local isolated profile"))?;
        let pinned = PinnedGc2Header::read(profile, &header, block).map_err(binding_error)?;
        let status = self.statuses_store.try_read().ok_or_else(|| pending("GC2 status store is changing"))?
            .get(block).map_err(reader_store_io_error)?;
        if status.is_invalid() { return Err(invalid("GC2 link names an ordinarily invalid block")); }
        if status != StatusUTXOValid { return Err(pending("GC2 block has no completed ordinary UTXO validation")); }
        // Recover only the duplicated identities. The raw row, even with
        // the correct digest, still has to pass verify_parent and restore_link.
        let expected = kaspa_consensus_core::palw_gc2::header::Gc2LinkRecord {
            version: 1, profile: profile.id(), block, parent: pinned.declared_security_parent(),
            parent_palw_commitment: header.palw_state_root, utxo_commitment: header.utxo_commitment,
            ordered_acceptance_root: pinned.effective_order(),
        };
        let record = DbGc2LedgerStore::new(self.db.clone()).accepted_record(expected).map_err(reader_store_io_error)?
            .ok_or_else(|| super::palw_historical_state_v1::missing_history_v1("accepted GC2 link sidecar is missing"))?;
        let order = self.gc2_effective_order_inner_checked_v1(profile, pinned.declared_security_parent(), header.direct_parents())?;
        let order = if profile.exec_annex_at(header.daa_score) {
            let body = self.block_transactions_store.get(block).map_err(reader_store_io_error)?;
            let coinbase = body.first().ok_or_else(|| invalid("GC2 annex history missing coinbase"))?;
            if calc_hash_merkle_root(body.iter()) != header.hash_merkle_root { return Err(invalid("GC2 restored body differs")); }
            self.annex_plan(profile, &header, &coinbase.payload, order, None)?.0
        } else { order };
        let inner_root = self.gc2_palw_inner_root_checked_v1(order.security_parent())?;
        let parent_header = self.headers_store.get_header(order.security_parent()).map_err(reader_store_io_error)?;
        let parent_root = record.verify_parent(&self.native_redemption_params_v33, &parent_header, inner_root)
            .map_err(reader_store_io_error)?;
        let utxo = self.utxo_multisets_store.get(block).map_err(reader_store_io_error)?.finalize();
        let bind = |accepted: &AcceptanceData| pinned.restore_link(&record.record, &SecurityParentFold {
            order: &order, parent_palw_commitment: parent_root, utxo_commitment: utxo, acceptance: accepted,
        });
        let limits = profile.manifest().history;
        self.acceptance_data_store.with_gc2_acceptance_row_v1(block, limits, max_bytes, |row| match row {
            Ok(accepted) => visit(bind(accepted).map_err(binding_error)?, accepted),
            Err(missing) => self.with_reopened_acceptance(
                order.blocks(), profile, parent_header.accepted_id_merkle_root, &header,
                reader_store_io_error(missing), max_bytes, bind, visit,
            ),
        }).map_err(reader_store_io_error)?
    }

    pub(crate) fn gc2_security_parent_checked_v1(&self, block: BlockHash) -> io::Result<BlockHash> {
        self.gc2_checked_history_read_v1(|| self.gc2_security_parent_inner_checked_v1(block))
    }

    pub(super) fn gc2_security_parent_inner_checked_v1(&self, block: BlockHash) -> io::Result<BlockHash> {
        self.gc2_parent_and_algo_checked_v1(block).map(|(parent, _)| parent)
    }

    pub(super) fn gc2_parent_and_algo_checked_v1(&self, block: BlockHash) -> io::Result<(BlockHash, u8)> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile();
        if header.version == GC2_HEADER_VERSION || profile.is_some_and(|p| p.active_at(header.daa_score)) {
            return self.gc2_accepted_link_inner_checked_v1(block).map(|link| (link.parent(), header.pow_algo_id));
        }
        // Only historically pre-activation headers retain their original rule.
        self.ghostdag_store.get_selected_parent(block).map(|parent| (parent, header.pow_algo_id)).map_err(reader_store_io_error)
    }

    /// All route progress, accepted-link validation and cache reservations
    /// remain owned by the same bounded native reader. A changed capture
    /// invalidates the entire request, including a final cached answer.
    pub(crate) fn p2p_chain_ancestor_slice_v1(
        &self, low: BlockHash, high: BlockHash, expected: Option<kaspa_consensus_core::api::ChainHistoryScopeV1>,
    ) -> io::Result<kaspa_consensus_core::api::ChainAncestorSliceV1> {
        let check_scope = || -> io::Result<()> {
            if let Some(scope) = expected {
                let current = self.palw_historical_view_checked_v1()?;
                if current.chain_history_scope_v1() != scope {
                    return Err(pending(super::palw_historical_state_v1::HistoryGenerationChanged));
                }
            }
            Ok(())
        };
        check_scope()?;
        let result = self.gc2_is_chain_ancestor_inner_checked_v1(low, high);
        check_scope()?;
        p2p_ancestry_result_v1(result)
    }

    pub(crate) fn gc2_is_chain_ancestor_checked_v1(&self, low: BlockHash, high: BlockHash) -> io::Result<bool> {
        self.gc2_checked_history_read_v1(|| self.gc2_is_chain_ancestor_inner_checked_v1(low, high))
    }

    pub(super) fn gc2_is_chain_ancestor_inner_checked_v1(&self, low: BlockHash, high: BlockHash) -> io::Result<bool> {
        let high_header = self.headers_store.get_header(high).map_err(reader_store_io_error)?;
        check_history_header_v1(&high_header, high)?;
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(high_header.daa_score) else {
            if high_header.version == GC2_HEADER_VERSION { return Err(invalid("v3 ancestry has no local profile")); }
            if low == high { return Ok(true); }
            return self.reachability_service.try_is_chain_ancestor_of(low, high).map_err(reachability_error);
        };
        if low == high {
            // Even a zero-edge observation requires an ordinarily accepted
            // endpoint. Reading a v3 header alone does not establish that.
            self.gc2_accepted_link_inner_checked_v1(high)?;
            return Ok(true);
        }
        self.gc2_route_v1(profile,low,high,false).map(|route|route.distance.is_some())
    }

    pub(super) fn gc2_declared_parent_checked_v1(&self, block: BlockHash) -> io::Result<BlockHash> {
        self.gc2_checked_history_read_v1(|| self.gc2_declared_parent_inner_checked_v1(block))
    }

    pub(super) fn gc2_declared_parent_inner_checked_v1(&self, block: BlockHash) -> io::Result<BlockHash> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        match self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score) {
            Some(profile) => PinnedGc2Header::read(profile, &header, block).map(|pinned| pinned.declared_security_parent()).map_err(binding_error),
            None if header.version == GC2_HEADER_VERSION => Err(invalid("v3 candidate has no active local profile")),
            None => self.ghostdag_store.get_selected_parent(block).map_err(reader_store_io_error),
        }
    }

    /// A public chain-delta reader may cap additions, but detachments must be
    /// complete and the join must be established from the accepted history.
    pub(crate) fn gc2_rpc_chain_path_v1(
        &self, retention: BlockHash, from: BlockHash, to: BlockHash, added_limit: Option<usize>,
    ) -> io::Result<ChainPath> {
        self.gc2_checked_history_read_v1(|| {
            Ok(self.gc2_reader_delta_v1(Some(retention), from, to, added_limit)?.path)
        })
    }

    fn legacy_transition_path_v1(
        &self, from: BlockHash, to: BlockHash, candidate: bool,
    ) -> io::Result<LedgerChainPathV1> {
        // Called only before activation. The synchronous IBD writer can
        // finish several bounded slices, checking the capture between them.
        let limit = self.native_redemption_params_v33.pruning_depth()
            .checked_mul(2).and_then(|n| n.checked_add(2))
            .ok_or_else(|| pending("legacy historical read budget overflow"))?;
        let read_parent = |block, backwards: bool| {
            if candidate && !backwards {
                self.gc2_declared_parent_inner_checked_v1(block)
            } else {
                self.gc2_security_parent_inner_checked_v1(block)
            }
        };
        if from == to {
            return checked_chain_path_v1(from, to, self.genesis.hash, limit, read_parent);
        }

        // IBD waits on this validation future. Returning a partial result or
        // dropping the walk at the first exhausted slice can strand the peer
        // with the entire batch already stored and no new body to retry it.
        // Keep the charged walk local to this writer. Short paths need no
        // continuation, including during initial import.
        let view = self.palw_historical_view_checked_v1();
        legacy_candidate_path_v1(from, to, self.genesis.hash, limit, read_parent,
            |left, right, _| self.reachability_service.try_is_dag_ancestor_of(left, right)
                .map(|ancestor| !ancestor).map_err(reachability_error), || {
            self.check_shutdown_boundary().map_err(|_| pending("shutdown during legacy history traversal"))?;
            let epoch = view.as_ref().map_err(|_| pending("legacy history generation unavailable"))?;
            self.check_palw_historical_view_v1(epoch)
        })
    }
}

// Distinguish a short, intact slice from a missing body, signature,
// resource lease or changed import. Only the local archive scanner can
// switch to detached streaming replay on this precise result.
#[derive(Debug)]
pub(super) struct HistoricalPathTooLong;
impl std::fmt::Display for HistoricalPathTooLong {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("semantic common ancestor exceeds historical read budget")
    }
}
impl std::error::Error for HistoricalPathTooLong {}

/// A complete chain delta is published in one operation. For an unusually
/// large retained fork the single writer can keep these charged arrays while
/// continuing traversal in bounded slices. Public reads use the separate bounded reader cache.
struct PathWalkV1 {
    left:Vec<BlockHash>, right:Vec<BlockHash>,
    left_index:BTreeMap<BlockHash,usize>, right_index:BTreeMap<BlockHash,usize>,
    common:Option<(usize,usize)>, left_turn:bool,
    charged:u64, owner:Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}
impl PathWalkV1 {
    fn new(from:BlockHash,to:BlockHash)->io::Result<Self>{
        let charged=path_requests_v1(1,1)?;
        let owner=reserve_native_pending_requests_v1(charged).map_err(pending)?;
        let walk=Self{charged,owner,left:vec![from],right:vec![to],left_index:BTreeMap::from([(from,0)]),
            right_index:BTreeMap::from([(to,0)]),common:(from==to).then_some((0,0)),left_turn:true};
        if let Some(owner)=&walk.owner{owner.materialized_v1();}
        Ok(walk)
    }
    fn advance(&mut self,genesis:BlockHash,limit:u64,parent:impl FnMut(BlockHash,bool)->io::Result<BlockHash>)->io::Result<bool>{
        self.advance_by(genesis, limit, parent, |_, _, turn| Ok(turn))
    }

    fn advance_by(
        &mut self, genesis: BlockHash, limit: u64,
        mut parent: impl FnMut(BlockHash, bool) -> io::Result<BlockHash>,
        mut choose_left: impl FnMut(BlockHash, BlockHash, bool) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let mut reads=0;
        while self.common.is_none() && reads<limit {
            let left = *self.left.last().ok_or_else(|| invalid("empty left path"))?;
            let right = *self.right.last().ok_or_else(|| invalid("empty right path"))?;
            let backwards = left != genesis && (right == genesis || choose_left(left, right, self.left_turn)?);
            let (own,index,other)=if backwards{(&mut self.left,&mut self.left_index,&self.right_index)}
                else{(&mut self.right,&mut self.right_index,&self.left_index)};
            let last=*own.last().ok_or_else(||invalid("empty semantic walk"))?;
            if last==genesis{return Err(invalid("semantic paths failed to join at genesis"));}
            let next=parent(last,backwards)?;
            if next==BlockHash::default()||index.contains_key(&next){return Err(invalid("cyclic or zero SecurityParent path"))}
            let position=own.len();
            let memory=path_requests_v1(position.checked_add(1).ok_or_else(||pending("semantic count overflow"))?,other.len())?;
            let add=memory.checked_sub(self.charged).ok_or_else(||pending("semantic reservation decreased"))?;
            if let Some(owner)=&mut self.owner{owner.grow_pending_memory_v1(add).map_err(pending)?;}
            self.charged=memory;index.insert(next,position);own.push(next);
            if let Some(owner)=&self.owner{owner.materialized_v1();}
            if let Some(&other_pos)=other.get(&next){self.common=Some(if backwards{(position,other_pos)}else{(other_pos,position)});}
            self.left_turn=!backwards;reads+=1;
        }
        Ok(self.common.is_some())
    }
    fn finish(mut self)->io::Result<LedgerChainPathV1>{
        let (left,right)=self.common.ok_or_else(||pending(HistoricalPathTooLong))?;
        self.left.truncate(left);self.right.truncate(right);self.right.reverse();
        Ok(LedgerChainPathV1{path:ChainPath{removed:self.left,added:self.right},_owner:self.owner})
    }
}
pub(super) struct TransitionWalkV1{from:BlockHash,to:BlockHash,
    view:super::palw_historical_state_v1::PalwHistoricalViewV1,walk:PathWalkV1,more:bool}

impl VirtualStateProcessor{
    pub(super) fn gc2_outstanding_candidate_slice_v1(&self,from:BlockHash)->Option<BlockHash>{
        self.gc2_transition_paths[1].lock().as_ref().filter(|w|w.from==from && w.more).map(|w|w.to)
    }
    pub(super) fn gc2_transition_path_v1(&self,from:BlockHash,to:BlockHash,candidate:bool)->io::Result<LedgerChainPathV1>{
        let Some(profile)=self.native_redemption_params_v33.isolated_gc2_profile() else{
            return self.legacy_transition_path_v1(from,to,candidate);
        };
        let at=|id|->io::Result<u64>{
            let header=self.headers_store.get_header(id).map_err(reader_store_io_error)?;
            check_history_header_v1(&header,id)?;
            if header.version==GC2_HEADER_VERSION && !profile.active_at(header.daa_score){return Err(invalid("v3 path endpoint precedes activation"))}
            Ok(header.daa_score)
        };
        let a=at(from)?;
        let b=if from==to{a}else{at(to)?};
        if !profile.active_at(a.max(b)){return self.legacy_transition_path_v1(from,to,candidate);}
        if from==to{self.gc2_accepted_link_inner_checked_v1(from)?;}
        let view=self.palw_historical_view_checked_v1()?;
        let mut slot=self.gc2_transition_paths[usize::from(candidate)].lock();
        if slot.as_ref().is_none_or(|w|(w.from,w.to,w.view)!=(from,to,view)){
            *slot = None; // release the old generation before reserving its replacement
            *slot=Some(TransitionWalkV1{from,to,view,walk:PathWalkV1::new(from,to)?,more:false});
        }
        let cursor=slot.as_mut().expect("initialized"); cursor.more=false;
        // A retained join may itself have no accessible parent. As in
        // public reads, advance only a side which cannot be that join.
        let completed = cursor.walk.advance_by(self.genesis.hash, u64::from(profile.manifest().history.max_parent_reads),
            |current, backwards| {
                self.check_shutdown_boundary().map_err(|_| Error::from(ErrorKind::Interrupted))?;
                let next = if candidate && !backwards { self.gc2_declared_parent_inner_checked_v1(current)? }
                    else { self.gc2_security_parent_inner_checked_v1(current)? };
                if !self.reachability_service.try_is_dag_ancestor_of(next,current).map_err(reachability_error)? {
                    return Err(invalid("GC2 transition parent lies outside the block's DAG past"));
                }
                Ok(next)
            },
            |left,right,_| self.reachability_service.try_is_dag_ancestor_of(left,right)
                .map(|ancestor| !ancestor).map_err(reachability_error));
        if let Err(error) = self.check_palw_historical_view_v1(&view) {
            if error.kind() == ErrorKind::WouldBlock && !error.get_ref().is_some_and(|e|
                e.is::<super::palw_historical_state_v1::HistoryGenerationChanged>()) {
                cursor.more = true;
            } else {
                *slot = None;
            }
            return Err(error);
        }
        if !completed? {
            cursor.more=true;
            self.request_gc2_resolution();
            return Err(pending("GC2 complete reorg journal continues next bounded slice"));
        }
        slot.take().expect("locked continuation").walk.finish()
    }
}

/// Keep both sides and their native reservations until a verified join.
/// No public reader or active GC2 profile may use this continuation.
fn legacy_candidate_path_v1(
    from: BlockHash, to: BlockHash, genesis: BlockHash, limit: u64,
    mut parent: impl FnMut(BlockHash, bool) -> io::Result<BlockHash>,
    mut choose_left: impl FnMut(BlockHash, BlockHash, bool) -> io::Result<bool>,
    mut check_view: impl FnMut() -> io::Result<()>,
) -> io::Result<LedgerChainPathV1> {
    if limit == 0 { return Err(pending("empty legacy history slice")); }
    let mut walk = PathWalkV1::new(from, to)?;
    if !walk.advance_by(genesis, limit, &mut parent, &mut choose_left)? {
        check_view()?;
        loop {
            let done = walk.advance_by(genesis, limit, &mut parent, &mut choose_left);
            check_view()?;
            if done? { break; }
        }
    }
    walk.finish()
}

fn checked_chain_path_v1(from:BlockHash,to:BlockHash,genesis:BlockHash,limit:u64,
    parent:impl FnMut(BlockHash,bool)->io::Result<BlockHash>)->io::Result<LedgerChainPathV1>{
    let mut walk=PathWalkV1::new(from,to)?;walk.advance(genesis,limit,parent)?;walk.finish()
}

/// Charge the existing audited BTree node and geometric Vec request envelopes
/// before every growth. The returned path keeps the owner after indexes drop.
fn path_requests_v1(left: usize, right: usize) -> io::Result<u64> {
    use kaspa_consensus_core::palw_native_resource_v1::{
        btree_node_envelope_bytes_v1, growing_vec_request_capacity_v1,
    };
    let left = u64::try_from(left).map_err(|_| pending("semantic path count exceeds u64"))?;
    let right = u64::try_from(right).map_err(|_| pending("semantic path count exceeds u64"))?;
    let nodes = left.checked_add(right)
        .and_then(|n| n.checked_mul(btree_node_envelope_bytes_v1::<BlockHash, usize>() as u64));
    let vectors = growing_vec_request_capacity_v1::<BlockHash>(left)
        .and_then(|l| growing_vec_request_capacity_v1::<BlockHash>(right).and_then(|r| l.checked_add(r)))
        .and_then(|n| n.checked_mul(std::mem::size_of::<BlockHash>() as u64));
    nodes.and_then(|n| vectors.and_then(|v| n.checked_add(v))).and_then(|n| n.checked_add(4096))
        .ok_or_else(|| pending("semantic path typed request overflow"))
}

pub(super) fn gc2_import_would_replace_active_v1(activation: u64, local_daa: u64, published: bool) -> bool {
    published || local_daa >= activation
}

#[cfg(test)]
mod checked_history_tests {
    use super::*;
    fn h(n: u64) -> BlockHash { Hash64::from_u64_word(n) }
    #[test]
    fn gc2_intrusive_import_checks_existing_ledger_before_any_reset() {
        assert!(!gc2_import_would_replace_active_v1(20, 10, false));
        assert!(gc2_import_would_replace_active_v1(20, 20, false));
        assert!(gc2_import_would_replace_active_v1(20, 19, true));
    }

    fn graph() -> BTreeMap<BlockHash, BlockHash> {
        BTreeMap::from([(h(4), h(3)), (h(3), h(1)), (h(6), h(5)), (h(5), h(1))])
    }
    #[test]
    fn checked_history_rejects_a_substituted_daa_or_header_before_choosing_ancestry() {
        let mut header = Header::new_finalized(
            1, vec![vec![h(1)]].try_into().unwrap(), h(2), h(3), h(4), 12, 15, 16, 0, 20, 18u64.into(), 19, h(5),
        );
        let original = header.hash;
        check_history_header_v1(&header, original).unwrap();
        // A decoded cached hash still matches the lookup key after its DAA
        // is changed. The payload must be rehashed before testing activation.
        header.daa_score -= 1;
        assert_eq!(check_history_header_v1(&header, original).unwrap_err().kind(), ErrorKind::InvalidData);
        header.finalize();
        assert_eq!(check_history_header_v1(&header, original).unwrap_err().kind(), ErrorKind::InvalidData);
    }
    #[test]
    fn checked_history_fork_order_uses_checked_intermediate_parents() {
        let rows = graph();
        let path = checked_chain_path_v1(h(4), h(6), h(1), 8,
            |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing intermediate"))).unwrap();
        assert_eq!(path.removed, vec![h(4), h(3)]);
        assert_eq!(path.added, vec![h(5), h(6)]);
    }
    #[test]
    fn history_cause_survives_payment_and_startup_io_wrappers() {
        use crate::processes::palw_state_walk::PalwStateWalkError;
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
        for cause in [PalwStateWalkError::MissingDelta(h(4)), PalwStateWalkError::NoAnchor] {
            assert_eq!(VirtualStateProcessor::history_read_kind_v1(&pending(cause)), H::Source);
        }
        for category in [H::Source, H::Storage, H::Memory, H::Continue, H::GenerationChanged, H::Interrupted, H::InvalidData] {
            let wrapped = io::Error::other(ConsensusError::History(category, "original".into()));
            assert_eq!(VirtualStateProcessor::history_read_kind_v1(&wrapped), category);
            assert!(matches!(VirtualStateProcessor::history_read_error_v1(wrapped),
                ConsensusError::History(actual, text) if actual == category && text == "original"));
        }
    }

    #[test]
    fn short_history_slice_is_distinct_from_absent_or_corrupt_inputs() {
        let rows = graph();
        let short = checked_chain_path_v1(h(4),h(6),h(1),2,
            |id,_| rows.get(&id).copied().ok_or_else(||pending("missing"))).err().unwrap();
        assert_eq!(short.kind(),ErrorKind::WouldBlock);
        assert!(short.get_ref().unwrap().is::<HistoricalPathTooLong>());
        let missing = checked_chain_path_v1(h(4),h(6),h(1),2,|_,_|Err(pending(short.to_string()))).err().unwrap();
        assert!(!missing.get_ref().unwrap().is::<HistoricalPathTooLong>());
    }

    #[test]
    fn gc2_resumed_reorg_requires_complete_join_and_preserves_detach_attach_order() {
        let rows=graph();
        let mut walk=PathWalkV1::new(h(4),h(6)).unwrap();
        let mut done=false;
        for count in 0..4 {
            done=walk.advance(h(1),1,|block,_|rows.get(&block).copied().ok_or_else(||pending("missing intermediate"))).unwrap();
            assert_eq!(done,count==3);
        }
        assert!(done);
        let path=walk.finish().unwrap();
        assert_eq!(path.removed,vec![h(4),h(3)]);
        assert_eq!(path.added,vec![h(5),h(6)]);
    }
    #[test]
    fn gc2_transition_does_not_read_the_missing_parent_of_a_retained_join() {
        let mut walk = PathWalkV1::new(h(2), h(8)).unwrap();
        let mut read = Vec::new();
        for step in 1..=6 {
            let done = walk.advance_by(h(1), 1, |at, backwards| {
                assert!(!backwards);
                read.push(at);
                let n = (3..=8).find(|&n| h(n) == at).ok_or_else(|| pending("beyond retained point"))?;
                Ok(h(n-1))
            }, |left, _, _| Ok(left != h(2))).unwrap();
            assert_eq!(done, step == 6);
        }
        assert_eq!(read, (3..=8).rev().map(h).collect::<Vec<_>>());
        let path = walk.finish().unwrap();
        assert!(path.removed.is_empty());
        assert_eq!(path.added, (3..=8).map(h).collect::<Vec<_>>());
    }

    #[test]
    fn legacy_ibd_retains_the_join_across_slices_and_rechecks_the_generation() {
        let rows = graph();
        let read = |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing link"));
        let mut calls = 0;
        let path = legacy_candidate_path_v1(h(4), h(6), h(1), 2, read, |_,_,turn| Ok(turn), || {
            calls += 1;
            Ok(())
        }).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(path.removed, vec![h(4), h(3)]);
        assert_eq!(path.added, vec![h(5), h(6)]);
        for changed in [1, 2] {
            let mut count = 0;
            let error = legacy_candidate_path_v1(h(4), h(6), h(1), 2, read, |_,_,turn| Ok(turn), || {
                count += 1;
                if count == changed { Err(pending("generation changed")) } else { Ok(()) }
            }).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::WouldBlock);
        }
        let mut broken = rows.clone();
        broken.remove(&h(5));
        let missing = legacy_candidate_path_v1(h(4), h(6), h(1), 2,
            |block, _| broken.get(&block).copied().ok_or_else(|| pending("missing link")), |_,_,turn| Ok(turn), || Ok(()));
        assert_eq!(missing.err().unwrap().kind(), ErrorKind::WouldBlock);
        assert!(checked_chain_path_v1(h(4), h(6), h(1), 2, read).is_err());
    }

    #[test]
    fn gc2_public_chain_delta_limits_only_the_verified_ascending_additions() {
        let rows = graph();
        for (limit, expected) in [(Some(0), vec![]), (Some(1), vec![h(5)]), (None, vec![h(5), h(6)])] {
            let path = checked_chain_path_v1(h(4), h(6), h(1), 8,
                |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing intermediate"))).unwrap()
                .into_limited_path(limit);
            assert_eq!(path.removed, vec![h(4), h(3)]);
            assert_eq!(path.added, expected);
        }
    }
    #[test]
    fn checked_history_missing_middle_is_retry_even_when_endpoints_exist() {
        let mut rows = graph();
        rows.remove(&h(3));
        let error = checked_chain_path_v1(h(4), h(6), h(1), 8,
            |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing intermediate"))).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
    }
    #[test]
    fn checked_history_cycle_is_invalid_and_budget_is_retry() {
        let mut rows = graph();
        let limited = checked_chain_path_v1(h(4), h(6), h(1), 2,
            |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing intermediate"))).err().unwrap();
        assert_eq!(limited.kind(), ErrorKind::WouldBlock);
        rows.insert(h(3), h(4));
        let cyclic = checked_chain_path_v1(h(4), h(6), h(1), 8,
            |block, _| rows.get(&block).copied().ok_or_else(|| pending("missing intermediate"))).err().unwrap();
        assert_eq!(cyclic.kind(), ErrorKind::InvalidData);
    }
}

/// Only the native typed route continuation licenses another service turn.
fn p2p_ancestry_result_v1(result: io::Result<bool>) -> io::Result<kaspa_consensus_core::api::ChainAncestorSliceV1> {
    use kaspa_consensus_core::api::ChainAncestorSliceV1;
    match result {
        Ok(verdict) => Ok(ChainAncestorSliceV1::Complete(verdict)),
        Err(err) => {
            if err.kind() == io::ErrorKind::WouldBlock
                && let Some(next) = err.get_ref().and_then(|e| e.downcast_ref::<super::gc2_ancestry_v1::Gc2RouteContinuationV1>())
            {
                return Ok(ChainAncestorSliceV1::Continue { scope: next.scope, authenticated_edges: next.progress });
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod p2p_ancestry_slice_tests {
    use super::*;
    use kaspa_consensus_core::api::{ChainAncestorSliceV1, ChainHistoryScopeV1};
    use super::super::gc2_ancestry_v1::Gc2RouteContinuationV1;

    #[test]
    fn only_typed_authenticated_progress_is_a_header_service_continuation() {
        let scope = ChainHistoryScopeV1 { import_epoch: 2, pruning_point: BlockHash::default() };
        let continuation = || Gc2RouteContinuationV1 { scope, progress: 14 };
        let typed = io::Error::new(io::ErrorKind::WouldBlock, continuation());
        assert_eq!(p2p_ancestry_result_v1(Err(typed)).unwrap(), ChainAncestorSliceV1::Continue { scope, authenticated_edges: 14 });
        for error in [
            io::Error::new(io::ErrorKind::WouldBlock, continuation().to_string()),
            io::Error::new(io::ErrorKind::InvalidData, continuation()),
            io::Error::from(io::ErrorKind::NotFound),
        ] {
            let kind = error.kind();
            assert_eq!(p2p_ancestry_result_v1(Err(error)).unwrap_err().kind(), kind);
        }
        assert_eq!(p2p_ancestry_result_v1(Ok(false)).unwrap(), ChainAncestorSliceV1::Complete(false));
    }
}

#[cfg(test)]
#[test]
fn history_api_preserves_typed_continuation_scope_capacity_and_faults() {
    use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    use super::palw_historical_state_v1::{HistoryGenerationChanged, missing_history_v1};
    for (err, expected) in [
        (pending(HistoricalPathTooLong), H::Continue),
        (pending(HistoricalPathTooLong.to_string()), H::Unavailable),
        (pending(HistoryGenerationChanged), H::GenerationChanged),
        (missing_history_v1("parent"), H::Source),
        (Wait::Memory.error("reserve"), H::Memory),
        (Wait::Storage.error("disk"), H::Storage),
        (Wait::Source.error("mirror"), H::Source),
        (Error::from(ErrorKind::Interrupted), H::Interrupted),
        (Error::new(ErrorKind::InvalidData, HistoricalPathTooLong), H::InvalidData),
    ] {
        let kind = err.kind();
        let converted = VirtualStateProcessor::history_read_error_v1(err).into_history_io_v1();
        assert_eq!(converted.kind(), kind);
        assert!(matches!(converted.get_ref().unwrap().downcast_ref::<ConsensusError>(),
            Some(ConsensusError::History(actual, _)) if *actual == expected));
    }
}
