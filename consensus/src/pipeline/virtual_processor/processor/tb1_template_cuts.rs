//! Local Testnet-12 template policy, after sink selection, before the virtual
//! UTXO fold. Never changes how a received block, DAA or Blue score is judged.
use super::*;
use crate::processes::window::DaaWindow;
use kaspa_consensus_core::{
    config::genesis::PALW_T12_GENESIS,
    constants::EVM_HEADER_VERSION,
    evm::EvmExecutionPayload,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2},
    pow_layer0::{POW_ALGO_ID_HEARTBEAT_V1, is_palw_attempt_algo_id},
};

mod decision;
use decision::{Step, selected_plan, skipped_cut};

impl VirtualStateProcessor {
    /// A singleton parent is already bounded and introduces no side merge.
    /// The ordinary virtual UTXO, PALW, EVM, bits and median-time calculations
    /// must all run on the chosen parents. No tip is removed from the DAG.
    pub(in crate::pipeline::virtual_processor) fn tb1_cut_template(
        &self,
        state: &PalwChainStateV2,
        full: &GhostdagData,
        window: &DaaWindow,
    ) -> Option<(Vec<BlockHash>, GhostdagData, DaaWindow)> {
        let params = &self.native_redemption_params_v33;
        if self.genesis.hash != PALW_T12_GENESIS.hash
            || !params.palw_tb1_common_roles_active_at(window.daa_score)
            || !params.palw_common_recovery_active_at(window.daa_score)
            || params.isolated_gc2_profile_at(window.daa_score).is_some()
        {
            return None;
        }
        let point = state.last_point()?;
        if point.block != full.selected_parent || point.blue_score.checked_add(1)? >= full.blue_score {
            return None;
        }
        let cut = skipped_cut(&selected_plan(state)?, point.blue_score, full.blue_score, window.daa_score)?;
        self.tb1_parents_at_cut(point, full, window, cut)
    }

    /// The schedule is resolved above, exclusively from selected state. Keep
    /// the DAG/body/clock calculation separate so a harness with a different
    /// genesis can exercise it without installing a fictitious receipt.
    pub(in crate::pipeline::virtual_processor) fn tb1_parents_at_cut(
        &self,
        point: &PalwBlockContextV2,
        full: &GhostdagData,
        window: &DaaWindow,
        cut: u64,
    ) -> Option<(Vec<BlockHash>, GhostdagData, DaaWindow)> {
        let sink = full.selected_parent;
        if point.block != sink || !(point.blue_score < cut && cut < full.blue_score) {
            return None;
        }
        let parent = self.headers_store.get_header(sink).ok()?;
        if parent.hash != sink
            || parent.blue_score != point.blue_score
            || parent.daa_score != point.daa_score
            || parent.pow_algo_id != POW_ALGO_ID_HEARTBEAT_V1
        {
            return None;
        }

        // Do not delay payments, lifecycle carriers, mixed mergesets or
        // unknown bodies. Neither a bond ID nor its authorization decides this.
        let empty = EvmExecutionPayload::default().payload_hash();
        for hash in full.unordered_mergeset_without_selected_parent() {
            let h = self.headers_store.get_header(hash).ok()?;
            if h.hash != hash
                || !is_palw_attempt_algo_id(h.pow_algo_id)
                || h.version != EVM_HEADER_VERSION
                || h.evm_payload_hash != empty
            {
                return None;
            }
            let txs = self.block_transactions_store.get(hash).ok()?;
            if txs.len() != 1 || !txs.first()?.is_coinbase() {
                return None;
            }
        }
        let parents = vec![sink];
        let next = self.ghostdag_manager.ghostdag(&parents);
        let fresh = self.window_manager.block_daa_window(&next).ok()?;
        let original = Step { sink, blue: full.blue_score, daa: window.daa_score, clock: window.clock };
        let step = Step { sink: next.selected_parent, blue: next.blue_score, daa: fresh.daa_score, clock: fresh.clock };
        if !step.preserves(original, point.blue_score, cut) || self.palw_virtual_steps_past_lead_cap(&next, self.template_now()) {
            return None;
        }
        kaspa_core::debug!(
            "TB1 local template keeps sink {sink} at DAA {} and defers side attempts across Blue cut {cut} ({} -> {})",
            fresh.daa_score,
            full.blue_score,
            next.blue_score
        );
        Some((parents, next, fresh))
    }
}
