//! Same-point custody checks during cold start and pruning import.
use super::*;
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;

#[path = "bmr1_restore.rs"]
mod bmr1_restore;
#[path = "gc2_court_restore.rs"]
mod gc2_court_restore;
#[path = "payout_restore.rs"]
mod payout_restore;
#[path = "external_restore.rs"]
mod external_restore;
#[path = "round_restore.rs"]
mod round_restore;

impl VirtualStateProcessor {
    fn restored_body_v1(&self, hash: BlockHash) -> std::io::Result<kaspa_consensus_core::block::Block> {
        use crate::{consensus::reader_store_io_error, model::stores::block_transactions::BlockTransactionsStoreReader};
        use kaspa_consensus_core::{block::Block, palw_native_resource_v1::NativeDecodeErrorV1};
        use std::io::{Error, ErrorKind};
        let header = self.headers_store.get_header(hash).map_err(reader_store_io_error)?;
        let body = self.block_transactions_store.get(hash).map_err(reader_store_io_error)?;
        let block = Block::from_arcs(header, body);
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash).map_err(|error| match error {
            NativeDecodeErrorV1::Decode(()) => Error::new(ErrorKind::InvalidData, "restored block body differs from its header"),
            NativeDecodeErrorV1::Resource(why) => Error::new(ErrorKind::WouldBlock, why.to_string()),
        })?;
        Ok(block)
    }

    /// Activation belongs to the selected state, not the later virtual
    /// acceptance DAA. Genesis installs native objects without running a book.
    fn check_restored_market_v1(
        &self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    ) -> Result<(), kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
        use kaspa_consensus_core::palw_state_v2::PalwStateV2Error;
        let tip = state.last_point().ok_or(PalwStateV2Error::DeltaMismatch("market checkpoint lacks selected point"))?;
        let expected = if tip.block == self.genesis.hash {
            None
        } else {
            let daa = self.headers_store.get_daa_score(tip.block).map_err(|error| {
                PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>("market checkpoint header", &error.to_string()))
            })?;
            if daa != tip.daa_score {
                return Err(PalwStateV2Error::DeltaMismatch("market checkpoint differs from selected header DAA"));
            }
            self.native_redemption_params_v33.palw_market_book_at(daa)
        };
        state.check_market_checkpoint_v1(expected)
    }

    /// The point served to other nodes can lag far behind
    /// virtual. Its settlement and collateral must open against the served
    /// UTXOs, even when all corresponding tip obligations have since closed.
    pub(crate) fn validate_recovery_pruning_v1(&self, expected: BlockHash) -> std::io::Result<()> {
        use crate::{consensus::reader_store_io_error, model::stores::pruning::PruningStoreReader};
        use std::io::{Error, ErrorKind};
        let pending = |why: String| Error::new(ErrorKind::WouldBlock, why);
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing native recovery policy".into()))?;
        let point = self.pruning_point_store.read().pruning_point().map_err(reader_store_io_error)?;
        if point != expected { return Err(pending("served point moved during validation".into())); }
        let store = self.palw_state_v2_store.read().clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty);
        let captured = store.load_pruning_snapshot_retained_v1(params).map_err(reader_store_io_error)?;
        let Some((at, state)) = captured else {
            if point == self.genesis.hash { return Ok(()) }
            return Err(pending("missing served native state".into()));
        };
        let header = self.headers_store.get_header(point).map_err(reader_store_io_error)?;
        if at != point || state.last_point().map(|p| (p.block, p.daa_score, p.blue_score))
            != Some((point, header.daa_score, header.blue_score)) {
            return Err(Error::new(ErrorKind::InvalidData, "served native state differs from pruning header"));
        }
        if header.hash != point || kaspa_consensus_core::hashing::header::hash(&header) != point
            || self.gc2_palw_inner_root_checked_v1(point)? != state.state_root() {
            return Err(Error::new(ErrorKind::InvalidData, "served snapshot differs from retained history"));
        }
        self.check_pq_restored_state(point, &state)
            .map_err(|e| pending(e.into_rule_error_v1().to_string()))?;
        self.validate_first_exec_checkpoint_v4(&state).map_err(|e| pending(e.to_string()))?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33)?;
        self.check_restored_market_v1(&state).map_err(|e| pending(e.to_string()))?;
        self.restore_minimal_gc2_activation_history_v1(&state)?;
        self.check_selected_rounds_v1(&state)?;
        self.check_retained_gc2_court_v1(&state)?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(|e| pending(e.to_string()))?;
        let table = {
            let meta = self.pruning_meta_stores.read();
            if meta.utxoset_position().map_err(reader_store_io_error)? != point {
                return Err(pending("served UTXOs changed during recovery".into()));
            }
            meta.utxo_set.clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty)
        };
        self.check_served_payouts_v1(point, &state)?;
        self.check_external_settlement_v1(&state, &table, None)?;
        self.check_restored_custody_v1(&state, &table, None)
    }

    /// Run before processors start. The virtual UTXO set includes its own
    /// acceptance diff; reverse that diff to obtain the committed sink view.
    /// A pending IBD generation is checked against its staged table at import,
    /// before the existing incomplete-import flag can become stable.
    pub(crate) fn validate_maturity_cold_start_v1(&self) -> Result<(), NativeCoverageV1> {
        let Some(params) = self.palw_state_params_v2.as_ref() else { return Ok(()) };
        let bad = |why: &str| NativeCoverageV1::unsupported::<Self>("maturity cold restore", why);
        let meta = self.pruning_meta_stores.read();
        if !meta.try_pruning_utxoset_stable_flag().map_err(|e| bad(&e.to_string()))? {
            return Ok(());
        }
        let virtual_read = self.virtual_stores.read();
        let virtual_state = virtual_read.state.get().map_err(|e| bad(&e.to_string()))?;
        let sink = self.gc2_virtual_ledger_tip_v1(&virtual_state)?;
        let (point, state) = self.palw_v2_cold_reader_state_v1(params)
            .map_err(|e| bad(&e.to_string()))?
            .ok_or_else(|| bad("committed sink has no native state"))?;
        if point != sink || state.last_point().map(|p| p.block) != Some(sink) {
            return Err(bad("native state and virtual sink differ"));
        }
        self.check_pq_restored_state(sink, &state)
            .map_err(|fault| bad(&fault.into_rule_error_v1().to_string()))?;
        self.validate_first_exec_checkpoint_v4(&state).map_err(|e| bad(&e.to_string()))?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(|e| bad(&e.to_string()))?;
        self.check_restored_market_v1(&state).map_err(|e| bad(&e.to_string()))?;
        self.restore_minimal_gc2_activation_history_v1(&state).map_err(|e| bad(&e.to_string()))?;
        if self.gc2_template_security_parent(&virtual_state)? != sink { return Err(bad("GC2 cold restore execution base changed")); }
        self.check_selected_rounds_v1(&state).and_then(|()| self.check_retained_gc2_court_v1(&state)).map_err(|e| bad(&e.to_string()))?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(|e| bad(&e.to_string()))?;
        self.check_selected_payouts_v1(sink, Some(&state), &virtual_read.utxo_set, &virtual_state)
            .map_err(|e| bad(&e.to_string()))?;
        self.check_restored_custody_v1(&state, &virtual_read.utxo_set, Some(&virtual_state))
            .map_err(|e| bad(&e.to_string()))
    }

    /// The caller owns the staged UTXO table and has verified its whole MuHash
    /// against this exact point's header. Do not substitute the current virtual
    /// UTXO view or a historical state's predecessor.
    pub(super) fn validate_maturity_import_utxos_v1(
        &self, header: &Header, view: &crate::model::stores::utxo_set::DbUtxoSetStore, staged_multiset: &MuHash,
    ) -> PruningImportResult<()> {
        let point = header.hash;
        let unavailable = |why: String| PruningImportError::PruningPointImportContextUnavailable(point, why);
        let adopted = self.native_redemption_params_v33.isolated_gc2_profile()
            .filter(|profile| profile.manifest().bootstrap.block == point);
        let Some(params) = self.palw_state_params_v2.as_ref() else {
            if adopted.is_some() { return Err(unavailable("GC2 bootstrap requires native state".into())); }
            return Ok(());
        };
        let store = self.palw_state_v2_store.try_read()
            .ok_or_else(|| unavailable("maturity sidecar is changing; retry import".into()))?;
        let (at, state) = store.load_tip_cached(params).map_err(|e| unavailable(e.to_string()))?
            .ok_or_else(|| unavailable("maturity import has no authenticated native sidecar".into()))?;
        if at != point || state.last_point().map(|p| p.block) != Some(point) {
            return Err(PruningImportError::PruningPointImportGenerationMismatch(
                point, "maturity sidecar and staged UTXO point differ".into(),
            ));
        }
        if let Some(profile) = adopted {
            let local = self.gc2_verified_bootstrap_v1(profile).map_err(|e| unavailable(e.to_string()))?;
            // An imported point has no ordinary per-block delta. Both durable
            // identities were written atomically with this same state.
            let inner = local.inner_root_v1();
            let expected = Some((point, inner));
            if store.tip_key().map_err(|e| unavailable(e.to_string()))? != expected
                || store.pruning_snapshot_key().map_err(|e| unavailable(e.to_string()))? != expected
            {
                return Err(PruningImportError::PruningPointImportGenerationMismatch(
                    point, "GC2 audited bootstrap and staged native identities differ".into(),
                ));
            }
            let evm = self.gc2_executed_evm_root_v1(point).map_err(|e| unavailable(e.to_string()))?;
            local.check_staged_predecessor_v1(
                &self.db, &self.native_redemption_params_v33, header, &state, inner, view, staged_multiset, evm,
            ).map_err(|e| {
                if e.kind() == std::io::ErrorKind::InvalidData {
                    PruningImportError::PruningPointImportGenerationMismatch(point, e.to_string())
                } else {
                    unavailable(e.to_string())
                }
            })?;
        }
        drop(store);
        self.validate_first_exec_checkpoint_v4(&state).map_err(|e| unavailable(e.to_string()))?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(|e| unavailable(e.to_string()))?;
        self.check_restored_market_v1(&state).map_err(|e| {
            use kaspa_consensus_core::palw_state_v2::PalwStateV2Error;
            match &e {
                PalwStateV2Error::NativeResource(_) | PalwStateV2Error::NativeContextUnavailable(_) => unavailable(e.to_string()),
                _ => PruningImportError::PruningPointImportGenerationMismatch(point, e.to_string()),
            }
        })?;
        self.restore_minimal_gc2_activation_history_v1(&state).map_err(|e| unavailable(e.to_string()))?;
        if let Some(profile) = state.last_point().and_then(|p| self.native_redemption_params_v33.isolated_gc2_profile_at(p.daa_score)) {
            let sidecar = self.gc2_virtual_sidecar_v1().map_err(|e| unavailable(e.to_string()))?
                .ok_or_else(|| unavailable("GC2 import is missing its authenticated ledger sidecar".into()))?;
            sidecar.check_profile(profile).map_err(|e| unavailable(e.to_string()))?;
            if sidecar.ledger_tip != point || self.palw_committed_root_v1(&state) != sidecar.parent_palw_commitment {
                return Err(unavailable("GC2 import sidecar and staged native point differ".into()));
            }
            let link = self.gc2_accepted_link_at_v1(point).map_err(|e| unavailable(e.to_string()))?;
            if link.record().utxo_commitment != sidecar.parent_utxo_commitment {
                return Err(unavailable("GC2 import sidecar lacks the same actual accepted UTXO fold".into()));
            }
        }
        self.check_selected_rounds_v1(&state).and_then(|()| self.check_retained_gc2_court_v1(&state)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData {
                PruningImportError::PruningPointImportGenerationMismatch(point, e.to_string())
            } else {
                unavailable(e.to_string())
            }
        })?;
        self.check_maturity_checkpoint_profile_v1(&state).map_err(|e| unavailable(e.to_string()))?;
        self.check_external_settlement_v1(&state, view, None)
            .and_then(|()| self.check_restored_custody_v1(&state, view, None)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData {
                PruningImportError::PruningPointImportGenerationMismatch(point, e.to_string())
            } else {
                unavailable(e.to_string())
            }
        })
    }
}
