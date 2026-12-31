//! Same-point custody checks during cold start and pruning import.
use super::*;
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;

impl VirtualStateProcessor {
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
        let (point, state) = self
            .palw_v2_cold_reader_state_v1(params)
            .map_err(|e| bad(&e.to_string()))?
            .ok_or_else(|| bad("committed sink has no native state"))?;
        if point != sink || state.last_point().map(|p| p.block) != Some(sink) {
            return Err(bad("native state and virtual sink differ"));
        }
        self.check_pq_restored_state(sink, &state).map_err(|fault| bad(&fault.into_rule_error_v1().to_string()))?;
        self.validate_first_exec_checkpoint_v4(&state).map_err(|e| bad(&e.to_string()))?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(|e| bad(&e.to_string()))?;
        self.check_minimal_gc2_activation_history_v1(&state).map_err(|e| bad(&e.to_string()))?;
        if self.gc2_template_security_parent(&virtual_state)? != sink {
            return Err(bad("GC2 cold restore execution base changed"));
        }
        self.check_maturity_checkpoint_profile_v1(&state).map_err(|e| bad(&e.to_string()))?;
        let reverse = virtual_state.utxo_diff.as_reversed();
        let selected = (&virtual_read.utxo_set).compose(&reverse);
        state.check_moe3_maturity_utxos(self.genesis.hash, |outpoint| selected.get(&outpoint)).map_err(|e| bad(&e.to_string()))
    }

    /// The caller owns the staged UTXO table and has verified its whole MuHash
    /// against this exact point's header. Do not substitute the current virtual
    /// UTXO view or a historical state's predecessor.
    pub(super) fn validate_maturity_import_utxos_v1(&self, point: BlockHash, view: &impl UtxoView) -> PruningImportResult<()> {
        let Some(params) = self.palw_state_params_v2.as_ref() else { return Ok(()) };
        let unavailable = |why: String| PruningImportError::PruningPointImportContextUnavailable(point, why);
        let store =
            self.palw_state_v2_store.try_read().ok_or_else(|| unavailable("maturity sidecar is changing; retry import".into()))?;
        let (at, state) = store
            .load_tip_cached(params)
            .map_err(|e| unavailable(e.to_string()))?
            .ok_or_else(|| unavailable("maturity import has no authenticated native sidecar".into()))?;
        if at != point || state.last_point().map(|p| p.block) != Some(point) {
            return Err(PruningImportError::PruningPointImportGenerationMismatch(
                point,
                "maturity sidecar and staged UTXO point differ".into(),
            ));
        }
        drop(store);
        self.validate_first_exec_checkpoint_v4(&state).map_err(|e| unavailable(e.to_string()))?;
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(|e| unavailable(e.to_string()))?;
        self.restore_minimal_gc2_activation_history_v1(&state).map_err(|e| unavailable(e.to_string()))?;
        if let Some(profile) = state.last_point().and_then(|p| self.native_redemption_params_v33.isolated_gc2_profile_at(p.daa_score))
        {
            let sidecar = self
                .gc2_virtual_sidecar_v1()
                .map_err(|e| unavailable(e.to_string()))?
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
        self.check_maturity_checkpoint_profile_v1(&state).map_err(|e| unavailable(e.to_string()))?;
        state
            .check_moe3_maturity_utxos(self.genesis.hash, |outpoint| view.get(&outpoint))
            .map_err(|e| PruningImportError::PruningPointImportGenerationMismatch(point, e.to_string()))
    }
}
