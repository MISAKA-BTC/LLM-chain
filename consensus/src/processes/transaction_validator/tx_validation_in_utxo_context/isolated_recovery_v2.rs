//! The explicit isolated V2 entry. Ordinary validation never calls it.
use super::{TransactionValidator, TxResult, TxRuleError};
use kaspa_consensus_core::{
    config::params::Params, network::NetworkType, palw_native_resource_v1::NativeCoverageV1,
    pq_accounts::native::recovery_fee::transport_v2::{self, owner, Block, Effect, FrozenDecision, Policy, State},
    tx::{PopulatedTransaction, VerifiableTransaction},
};

use kaspa_consensus_core::{Hash64, tx::{Transaction, UtxoEntry}, utxo::utxo_collection::UtxoCollection};

impl TransactionValidator {
    fn isolated_native_inputs(
        &self, params: &Params, block: &Block<'_>, tx: &(impl VerifiableTransaction + Sync), past_median_time: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>, owner_frame: bool,
    ) -> TxResult<(Transaction, UtxoEntry, u64, Hash64)> {
        let selected = block.selected.parent();
        if params.net.network_type != NetworkType::Devnet
            || !self.recovery_native_active_v1(
                params.native_pq_launch().map(|p| p.activation_daa), block.containing_daa, block.accepting_daa,
            )
            || !block.window.allows(params, selected, block.containing_daa, block.accepting_daa)
        {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        if owner_frame {
            self.check_isolated_owner_window_shape(tx.tx())?;
        } else {
            self.check_isolated_recovery_shape_v2(tx.tx())?;
        }
        let snapshot = tx.tx().clone();
        self.validate_tx_in_header_context_with_args(&snapshot, block.containing_daa, past_median_time)?;
        let entry = tx.utxo(0).cloned().ok_or(TxRuleError::MissingTxOutpoints)?;
        let populated = PopulatedTransaction::new(&snapshot, vec![entry.clone()]);
        let fee = self.recovery_native_fee_v1(params, &populated, block.accepting_daa, mass_and_feerate_threshold)?;
        Ok((snapshot, entry, fee, selected))
    }

    /// Private owner window only. Native and owner checks share the frozen
    /// transaction snapshot, ordered selected view and fee accounting.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_isolated_owner_window(
        &self, params: &Params, ledger: &mut owner::Ledger, funds: &mut UtxoCollection, policy: &Policy<'_>,
        block: &Block<'_>, index: u32, enrollment: &owner::Enrollment, tx: &(impl VerifiableTransaction + Sync),
        past_median_time: u64, mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<owner::Receipt> {
        let (snapshot, entry, fee, selected) = self.isolated_native_inputs(
            params, block, tx, past_median_time, mass_and_feerate_threshold, true,
        )?;
        let unavailable = || TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
            "isolated owner recovery", "selected owner state changed or unavailable",
        ));
        if block.selected.parent() != selected || tx.tx().mass() != snapshot.mass() {
            return Err(unavailable());
        }
        let populated = PopulatedTransaction::new(&snapshot, vec![entry]);
        ledger.apply(funds, params, policy, block, index, enrollment, &populated, fee).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData { TxRuleError::PqInputUnauthorized(0) } else { unavailable() }
        })
    }

    /// Recheck the exact selected prefix and transaction at acceptance. The
    /// effect is published with its native UTXO/nonce batch by the caller.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_isolated_recovery_v2(
        &self, params: &Params, state: &State, policy: &Policy<'_>, block: &Block<'_>, decision: &FrozenDecision<'_>,
        tx: &(impl VerifiableTransaction + Sync), past_median_time: u64, mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<Effect> {
        let (snapshot, entry, fee, selected) = self.isolated_native_inputs(
            params, block, tx, past_median_time, mass_and_feerate_threshold, false,
        )?;
        let populated = PopulatedTransaction::new(&snapshot, vec![entry]);
        let unavailable = || TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
            "isolated recovery V2", "selected recovery state changed or unavailable",
        ));
        let effect = transport_v2::preview(state, params, policy, block, decision, &populated).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData { TxRuleError::PqInputUnauthorized(0) } else { unavailable() }
        })?;
        if block.selected.parent() != selected || tx.tx().mass() != snapshot.mass() {
            return Err(unavailable());
        }
        if effect.fee != fee || effect.signed_tx_hash != kaspa_consensus_core::hashing::tx::hash(&snapshot) {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        Ok(effect)
    }
}

#[cfg(test)]
mod tests;
