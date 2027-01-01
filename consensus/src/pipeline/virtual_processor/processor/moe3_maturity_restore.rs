//! Same-point custody checks during cold start and pruning import.
use super::*;
#[cfg(test)]
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;

#[path = "bmr1_restore.rs"]
mod bmr1_restore;
#[path = "gc2_court_restore.rs"]
mod gc2_court_restore;
#[path = "payout_restore.rs"]
mod payout_restore;
#[path = "gc2_recovery_installation.rs"]
mod recovery_installation;
#[path = "external_restore.rs"]
mod external_restore;
#[path = "round_restore.rs"]
mod round_restore;

// The staging owner has not published virtual UTXOs yet. Preserve the
// selected reader's reason across the import boundary. Only memory and
// storage waits can replay the same work; a missing source, generation
// change or continuation must return to the owner of the original input.
fn import_fault(point: BlockHash, error: std::io::Error) -> PruningImportError {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    use std::io::ErrorKind;

    match (error.kind(), VirtualStateProcessor::history_read_kind_v1(&error)) {
        (ErrorKind::Interrupted, _) | (_, H::Interrupted) => PruningImportError::PruningValidationInterrupted,
        (ErrorKind::InvalidData, _) | (_, H::InvalidData) => {
            PruningImportError::PruningPointImportGenerationMismatch(point, error.to_string())
        }
        (_, kind @ (H::Memory | H::Storage | H::Source | H::GenerationChanged | H::Continue)) => {
            PruningImportError::PruningUtxoResourceWait(point, kind, error.to_string())
        }
        (_, H::Unavailable) => PruningImportError::PruningPointImportContextUnavailable(point, error.to_string()),
    }
}

impl VirtualStateProcessor {
    fn restored_body_v1(&self, hash: BlockHash) -> std::io::Result<kaspa_consensus_core::block::Block> {
        use crate::{consensus::reader_store_io_error, model::stores::block_transactions::BlockTransactionsStoreReader};
        use kaspa_consensus_core::block::Block;
        let header = self.headers_store.get_header(hash).map_err(reader_store_io_error)?;
        let body = self.block_transactions_store.get(hash).map_err(reader_store_io_error)?;
        let block = Block::from_arcs(header, body);
        crate::model::stores::qf1_legacy::verify_stored_body(&block, hash)?;
        Ok(block)
    }

    /// Activation belongs to the selected state, not the later virtual
    /// acceptance DAA. Genesis installs native objects without running a book.
    pub(super) fn check_restored_market_v1(
        &self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    ) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        let tip = state.last_point().ok_or_else(|| Error::new(ErrorKind::InvalidData, "market checkpoint lacks selected point"))?;
        let params = &self.native_redemption_params_v33;
        state.check_market_fee_history(params)?;
        let genesis = tip.block == self.genesis.hash;
        let header = if genesis {
            None
        } else {
            let header = self.headers_store.get_header(tip.block).map_err(crate::consensus::reader_store_io_error)?;
            super::gc2_history_checked_v1::check_history_header_v1(&header, tip.block)?;
            if header.daa_score != tip.daa_score || header.blue_score != tip.blue_score {
                return Err(Error::new(ErrorKind::InvalidData, "market checkpoint differs from selected header clock"));
            }
            Some(header)
        };
        let listing = header.as_ref().and_then(|h| params.listing_contract_at(h.daa_score));
        state.check_listing_contract_v1(listing).map_err(bmr1_restore::state_error)?;
        let expected = header.as_ref().and_then(|h| params.palw_market_book_at(h.daa_score));
        // T13-MARKET-1 owns native rewards and queued payments even without
        // a Falcon launch. Keep the old checkpoint for earlier contracts.
        // An activated native registry also depends on the original
        // occupancy view. It never installs an EVM spending profile.
        let fresh_accounts = self.pq_history_profile_v1().is_some_and(|history| {
            params.native_pq_v1.is_none() || tip.daa_score >= history.activation_daa()
        });
        if listing.is_none() && !fresh_accounts {
            return state.check_market_checkpoint_v1(expected).map_err(bmr1_restore::state_error);
        }
        let holdings = state.selected_holdings_v1(tip.block, expected).map_err(bmr1_restore::state_error)?;
        // Genesis installs the native objects, but never executes an EVM block.
        let Some(header) = header else { return Ok(()) };
        if !fresh_accounts || holdings.daa < self.evm_activation_daa_score {
            return Ok(());
        }
        #[cfg(not(feature = "evm"))]
        {
            let _ = header;
            Err(Error::new(ErrorKind::Unsupported, "active EVM asset checkpoint requires the execution reader"))
        }
        #[cfg(feature = "evm")]
        {
            // Cold sink, retained point and staged imports use the exact block.
            // Only an absent 206 row permits an authenticated reconstruction.
            // Never acquire another pruning-point guard below virtual.
            let selected = holdings.block;
            let (execution, snapshot) = match self.evm_state_store.get(selected) {
                Ok(snapshot) => (self.evm_header_store.get(selected).map_err(crate::consensus::reader_store_io_error)?, snapshot),
                Err(StoreError::KeyNotFound(_)) if self.evm_flat_authoritative && self.evm_shadow_state_backend => {
                    self.validated_flat_parent_seed(selected).ok_or_else(|| Error::new(
                        ErrorKind::WouldBlock, "missing validated flat EVM execution or account snapshot",
                    ))?
                }
                Err(error) => return Err(crate::consensus::reader_store_io_error(error)),
            };
            let invalid = |why: &'static str| Error::new(ErrorKind::InvalidData, why);
            if header.version < kaspa_consensus_core::constants::EVM_HEADER_VERSION {
                return Err(invalid("selected header does not commit to EVM occupancy"));
            }
            let accounts = kaspa_evm::pq_assets::SelectedAccounts::read(header.evm_commitment_root, &execution, &snapshot)
                .map_err(invalid)?;
            let launch = params.evm_pq_launch.filter(|p| p.activation_daa <= holdings.daa);
            let fresh = launch.is_some_and(|p| p.activation_daa <= self.evm_activation_daa_score);
            // Pre-fence totals were only an estimate. Preserve every actual
            // account while checking the committed state on both sides.
            if fresh || self.evm_bridge_ledger_activation_daa_score <= self.evm_activation_daa_score {
                accounts.check_backing(fresh).map_err(invalid)?;
            }
            if let Some(profile) = launch {
                let registry = state.kernel_route_state_v1().ok_or_else(|| invalid("missing selected EVM authority"))?;
                let authority = kaspa_evm::executor::PqExecutionAuthority::from_profile(registry, &profile, self.genesis.hash)
                    .ok_or_else(|| invalid("invalid selected EVM contract profile"))?;
                accounts.check_bindings(&authority).map_err(invalid)?;
            }
            Ok(())
        }
    }

    /// The point served to other nodes can lag far behind
    /// virtual. Its settlement and collateral must open against the served
    /// UTXOs, even when all corresponding tip obligations have since closed.
    pub(crate) fn validate_recovery_pruning_v1(&self, expected: BlockHash) -> std::io::Result<()> {
        use crate::{model::stores::gc2_bootstrap::recovery::availability::completed, model::stores::pruning::PruningStoreReader};
        use std::io::{Error, ErrorKind};
        let pending = |why: String| Error::new(ErrorKind::WouldBlock, why);
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing native recovery policy".into()))?;
        let point = self.pruning_point_store.read().pruning_point().map_err(completed)?;
        if point != expected { return Err(pending("served point moved during validation".into())); }
        let store = self.palw_state_v2_store.read().clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty);
        let captured = store.load_pruning_snapshot_retained_v1(params).map_err(completed)?;
        let Some((at, state)) = captured else {
            if point == self.genesis.hash { return Ok(()) }
            return Err(Error::new(ErrorKind::InvalidData, "missing served native state"));
        };
        let header = self.headers_store.get_header(point).map_err(completed)?;
        if at != point || state.last_point().map(|p| (p.block, p.daa_score, p.blue_score))
            != Some((point, header.daa_score, header.blue_score)) {
            return Err(Error::new(ErrorKind::InvalidData, "served native state differs from pruning header"));
        }
        if header.hash != point || kaspa_consensus_core::hashing::header::hash(&header) != point
            || self.gc2_palw_inner_root_checked_v1(point)? != state.state_root() {
            return Err(Error::new(ErrorKind::InvalidData, "served snapshot differs from retained history"));
        }
        self.check_pq_restored_state(point, &state)?;
        self.validate_first_exec_checkpoint_v4(&state).map_err(bmr1_restore::state_error)?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33)?;
        self.check_restored_market_v1(&state)?;
        self.restore_minimal_gc2_activation_history_v1(&state)?;
        self.check_selected_rounds_v1(&state)?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(bmr1_restore::state_error)?;
        let table = {
            let meta = self.pruning_meta_stores.read();
            if meta.utxoset_position().map_err(completed)? != point {
                return Err(pending("served UTXOs changed during recovery".into()));
            }
            meta.utxo_set.clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty)
        };
        let observed = self.check_court_custody_v1(&state, &table, None)?;
        self.check_served_payouts_v1(point, &state)?;
        self.check_external_settlement_v1(&state, &table, None)?;
        self.check_restored_custody_v1(&state, &table, None)?;
        gc2_court_restore::report("served", observed);
        Ok(())
    }

    /// Run before processors start. The virtual UTXO set includes its own
    /// acceptance diff; reverse that diff to obtain the committed sink view.
    /// A pending IBD generation is checked against its staged table at import,
    /// before the existing incomplete-import flag can become stable.
    pub(crate) fn validate_maturity_cold_start_v1(&self) -> std::io::Result<()> {
        use crate::model::stores::{gc2_bootstrap::recovery::availability::completed, gc2_ledger::DbGc2LedgerStore};
        use std::io::{Error, ErrorKind};
        let Some(params) = self.palw_state_params_v2.as_ref() else { return Ok(()) };
        let bad = |why: &'static str| Error::new(ErrorKind::InvalidData, why);
        if !self.pruning_meta_stores.read().try_pruning_utxoset_stable_flag().map_err(completed)? {
            return Ok(());
        }
        let virtual_read = self.virtual_stores.read();
        let virtual_state = virtual_read.state.get().map_err(completed)?;
        let sink = self.gc2_virtual_ledger_tip_store_v1(&virtual_state).map_err(completed)?;
        let (point, state) = if self.native_redemption_params_v33.isolated_gc2_profile_at(virtual_state.daa_score).is_some() {
            // A crash may leave the physical native tip ahead of the last
            // published sink. No worker can yet consume a queued continuation.
            // Validate the physical anchor, then replay the immutable suffix
            // in bounded slices under this same import and pruning capture.
            use crate::model::stores::pruning::PruningStoreReader;
            let view = self.palw_historical_view_checked_v1()?;
            let pruning = self.pruning_point_store.read().pruning_point().map_err(completed)?;
            let blue = self.headers_store.get_blue_score(pruning).map_err(completed)?;
            let store = self.palw_state_v2_store.read().clone();
            let (tip, anchor) = store.load_tip_cached(params).map_err(completed)?
                .ok_or_else(|| bad("GC2 published sink has no retained native anchor"))?;
            self.restore_minimal_gc2_activation_history_v1(&anchor)?;
            self.validate_reader_native_checkpoint_v1(&anchor, params, blue).map_err(completed)?;
            let selected = if tip == sink {
                anchor
            } else {
                drop(anchor);
                let owner = self.palw_certificate_state_v1(sink, Some(view))?;
                self.validate_reader_native_checkpoint_v1(owner.state(), params, blue).map_err(completed)?;
                self.check_palw_historical_state_v1(&owner)?;
                owner.state_owner()
            };
            self.check_palw_historical_view_v1(&view)?;
            (sink, selected)
        } else {
            self.palw_v2_cold_reader_state_v1(params).map_err(completed)?
                .ok_or_else(|| bad("committed sink has no native state"))?
        };
        if point != sink || state.last_point().map(|p| p.block) != Some(sink) {
            return Err(bad("native state and virtual sink differ"));
        }
        self.check_pq_restored_state(sink, &state)?;
        self.check_falcon_suffix_v1(sink, &state)?;
        self.validate_first_exec_checkpoint_v4(&state).map_err(bmr1_restore::state_error)?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33)?;
        self.check_restored_market_v1(&state)?;
        self.restore_minimal_gc2_activation_history_v1(&state)?;
        // Use the already checked cold owner. The template wrapper erases
        // store causes and may initiate another independent history slice.
        if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(virtual_state.daa_score) {
            let row = DbGc2LedgerStore::new(self.db.clone()).virtual_record().map_err(completed)?
                .ok_or_else(|| bad("GC2 cold restore lost its ledger sidecar"))?;
            row.check_view(profile, &virtual_state).map_err(completed)?;
            if row.ledger_tip != sink || row.parent_palw_commitment != self.palw_committed_root_v1(&state) {
                return Err(bad("GC2 cold restore execution base or native commitment changed"));
            }
            // Pinned generations have a separate, mandatory verification
            // before the factory can promote them. Ordinary opens require
            // the carrier reader attached by the factory after construction.
            if crate::model::stores::gc2_bootstrap::recovery::configured(profile).is_none() {
                // The sidecar and replayed overlay alone do not cover a
                // missing or changed unspent coin outside the last fold.
                // Check the physical table once before starting workers,
                // including the reverse projection to this exact sink.
                let header = self.headers_store.get_header(sink).map_err(completed)?;
                gc2_history_checked_v1::check_history_header_v1(&header, sink)?;
                crate::model::stores::gc2_bootstrap::recovery::verify_utxos(
                    &self.db, &self.native_redemption_params_v33, &virtual_state, &header,
                )?;
                self.gc2_reopen.begin();
            }
        }
        self.check_selected_rounds_v1(&state)?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(bmr1_restore::state_error)?;
        let observed = self.check_court_custody_v1(&state, &virtual_read.utxo_set, Some(&virtual_state))?;
        self.check_selected_payouts_v1(sink, Some(&state), &virtual_read.utxo_set, &virtual_state)?;
        if let Some(route) = state.kernel_route_state_v1()
            && crate::model::stores::palw_state_v2::DbPalwStateV2Store::has_snapshot_relays_v2(&route.aux)
        {
            use crate::consensus::reader_store_io_error;
            use crate::model::stores::pruning::PruningStoreReader;
            // Cold open only. Do not wait on a writer under the virtual
            // view. An interrupted pruning move cannot attest a GC cutoff.
            let pruning = self.pruning_point_store.try_read().ok_or(ErrorKind::WouldBlock)?;
            let completed_cut = pruning.retention_checkpoint().map_err(reader_store_io_error)?;
            if completed_cut != pruning.retention_period_root().map_err(reader_store_io_error)? {
                self.palw_state_v2_store
                    .try_write()
                    .ok_or(ErrorKind::WouldBlock)?
                    .reopen_interrupted_relay_archive_v2(&route.aux)
                    .map_err(reader_store_io_error)?;
            }
        }
        self.check_restored_custody_v1(&state, &virtual_read.utxo_set, Some(&virtual_state))?;
        gc2_court_restore::report("cold", observed);
        Ok(())
    }

    /// The caller owns the staged UTXO table and has verified its whole MuHash
    /// against this exact point's header. Do not substitute the current virtual
    /// UTXO view or a historical state's predecessor.
    pub(super) fn validate_maturity_import_utxos_v1(
        &self, header: &Header, view: &crate::model::stores::utxo_set::DbUtxoSetStore, staged_multiset: &MuHash,
    ) -> PruningImportResult<()> {
        let point = header.hash;
        let unavailable = |why: String| PruningImportError::PruningPointImportContextUnavailable(point, why);
        let from_io = |error| import_fault(point, error);
        let from_store = |error| from_io(crate::consensus::reader_store_io_error(error));
        let from_state = |error| from_io(bmr1_restore::state_error(error));
        let adopted = self.native_redemption_params_v33.isolated_gc2_profile()
            .filter(|profile| profile.manifest().bootstrap.block == point);
        let Some(params) = self.palw_state_params_v2.as_ref() else {
            if adopted.is_some() { return Err(unavailable("GC2 bootstrap requires native state".into())); }
            return Ok(());
        };
        let store = self.palw_state_v2_store.try_read()
            .ok_or_else(|| unavailable("maturity sidecar is changing; retry import".into()))?;
        let (at, state) = store.load_tip_cached(params).map_err(from_store)?
            .ok_or_else(|| unavailable("maturity import has no authenticated native sidecar".into()))?;
        if at != point || state.last_point().map(|p| p.block) != Some(point) {
            return Err(PruningImportError::PruningPointImportGenerationMismatch(
                point, "maturity sidecar and staged UTXO point differ".into(),
            ));
        }
        if let Some(profile) = adopted {
            let local = self.gc2_verified_bootstrap_v1(profile).map_err(from_io)?;
            // An imported point has no ordinary per-block delta. Both durable
            // identities were written atomically with this same state.
            let inner = local.inner_root_v1();
            let expected = Some((point, inner));
            if store.tip_key().map_err(from_store)? != expected
                || store.pruning_snapshot_key().map_err(from_store)? != expected
            {
                return Err(PruningImportError::PruningPointImportGenerationMismatch(
                    point, "GC2 audited bootstrap and staged native identities differ".into(),
                ));
            }
            super::gc2_history_checked_v1::check_history_header_v1(header, point).map_err(from_io)?;
            let evm = if point == self.genesis.hash || header.daa_score < self.evm_activation_daa_score {
                None
            } else {
                let executed = self.evm_header_store.get(point).map_err(from_store)?.commitment_root();
                if executed != header.evm_commitment_root {
                    return Err(PruningImportError::PruningPointImportGenerationMismatch(point, "GC2 EVM execution root differs".into()));
                }
                Some(executed)
            };
            local.check_staged_predecessor_v1(
                &self.db, &self.native_redemption_params_v33, header, &state, inner, view, staged_multiset, evm,
            ).map_err(from_io)?;
        }
        drop(store);
        self.validate_first_exec_checkpoint_v4(&state).map_err(from_state)?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(from_io)?;
        self.check_restored_market_v1(&state).map_err(from_io)?;
        self.restore_minimal_gc2_activation_history_v1(&state).map_err(from_io)?;
        if let Some(profile) = state.last_point().and_then(|p| self.native_redemption_params_v33.isolated_gc2_profile_at(p.daa_score)) {
            let sidecar = crate::model::stores::gc2_ledger::DbGc2LedgerStore::new(self.db.clone()).virtual_record().map_err(from_store)?
                .ok_or_else(|| unavailable("GC2 import is missing its authenticated ledger sidecar".into()))?;
            sidecar.check_profile(profile).map_err(from_store)?;
            if sidecar.ledger_tip != point || self.palw_committed_root_v1(&state) != sidecar.parent_palw_commitment {
                return Err(PruningImportError::PruningPointImportGenerationMismatch(point, "GC2 import sidecar and staged native point differ".into()));
            }
            let link = self.gc2_accepted_link_inner_checked_v1(point).map_err(from_io)?;
            if link.record().utxo_commitment != sidecar.parent_utxo_commitment {
                return Err(PruningImportError::PruningPointImportGenerationMismatch(point, "GC2 import sidecar lacks the same actual accepted UTXO fold".into()));
            }
        }
        self.check_selected_rounds_v1(&state).map_err(from_io)?;
        let observed = self.check_court_custody_v1(&state, view, None).map_err(from_io)?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(from_state)?;
        self.check_external_settlement_v1(&state, view, None)
            .and_then(|()| self.check_restored_custody_v1(&state, view, None)).map_err(from_io)?;
        gc2_court_restore::report("staged", observed);
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn maturity_recovery_separates_capacity_context_and_permanent_mismatch() {
    use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
    use kaspa_consensus_core::palw_state_v2::PalwStateV2Error;
    use std::io::ErrorKind;
    let at = BlockHash::from_u64_word(4);
    let lease = bmr1_restore::state_error(PalwStateV2Error::NativeResource(
        NativeCoverageV1::unsupported::<u64>("snapshot", "busy")));
    assert_eq!(Wait::classify(&lease), Some(Wait::Memory));
    assert!(matches!(
        import_fault(at, lease),
        PruningImportError::PruningUtxoResourceWait(id, kaspa_consensus_core::errors::consensus::HistoryReadV1::Memory, _)
            if id == at
    ));
    let context = bmr1_restore::state_error(PalwStateV2Error::NativeContextUnavailable(
        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::StoreUnreadable));
    assert_eq!(context.kind(), ErrorKind::WouldBlock);
    assert_eq!(Wait::classify(&context), None);
    assert!(matches!(import_fault(at, context), PruningImportError::PruningPointImportContextUnavailable(id, _) if id == at));
    let invalid = bmr1_restore::state_error(PalwStateV2Error::DeltaMismatch("changed restored custody"));
    assert_eq!(Wait::classify(&invalid), None);
    assert!(matches!(import_fault(at, invalid), PruningImportError::PruningPointImportGenerationMismatch(id, _) if id == at));
}

#[cfg(test)]
#[test]
fn maturity_import_keeps_missing_payment_rows_distinct_from_local_resource_waits() {
    use crate::consensus::reader_store_io_error;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    use kaspa_database::{
        prelude::{DbKey, StoreError},
        registry::DatabaseStorePrefixes as P,
    };
    let at = BlockHash::from_u64_word(7);
    let source = BlockHash::from_u64_word(3);
    for prefix in [
        P::Headers, P::CompressedHeaders, P::HeadersCompact, P::BlockTransactions, P::Statuses,
        P::AcceptanceData, P::UtxoDiffs, P::UtxoMultisets,
    ] {
        let key = DbKey::new(&[prefix as u8], source);
        let message = key.to_string();
        let missing = reader_store_io_error(StoreError::KeyNotFound(key));
        assert!(matches!(
            import_fault(at, missing),
            PruningImportError::PruningUtxoResourceWait(point, H::Source, detail) if point == at && detail.contains(&message)
        ));
        // Matching text alone cannot turn a generic hold into a source request.
        let unknown = std::io::Error::new(std::io::ErrorKind::WouldBlock, message);
        assert!(matches!(import_fault(at, unknown), PruningImportError::PruningPointImportContextUnavailable(point, _) if point == at));
    }
}

#[cfg(test)]
#[test]
fn maturity_import_preserves_pinned_read_reasons_and_does_not_retry_corruption_or_shutdown() {
    use super::palw_historical_state_v1::{HistoryGenerationChanged, missing_history_v1};
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    use std::io::{Error, ErrorKind};
    let at = BlockHash::from_u64_word(7);
    for (reason, error) in [
        (H::Source, missing_history_v1("missing selected payment link")),
        (H::GenerationChanged, Error::new(ErrorKind::WouldBlock, HistoryGenerationChanged)),
        (H::Continue, ConsensusError::History(H::Continue, "pending".into()).into_history_io_v1()),
        (H::Memory, Error::from(ErrorKind::OutOfMemory)),
        (H::Storage, Error::from(ErrorKind::StorageFull)),
    ] {
        assert!(matches!(
            import_fault(at, error),
            PruningImportError::PruningUtxoResourceWait(point, kind, _) if point == at && kind == reason
        ));
    }
    let invalid = Error::new(ErrorKind::InvalidData, ConsensusError::History(H::Source, "missing".into()));
    assert!(matches!(import_fault(at, invalid), PruningImportError::PruningPointImportGenerationMismatch(point, _) if point == at));
    assert!(matches!(import_fault(at, ErrorKind::Interrupted.into()), PruningImportError::PruningValidationInterrupted));
}
