//! The explicit isolated V2 entry. Ordinary validation never calls it.
use super::{TransactionValidator, TxResult, TxRuleError};
use kaspa_consensus_core::{
    config::params::Params,
    network::NetworkType,
    palw_native_resource_v1::NativeCoverageV1,
    pq_accounts::native::recovery_fee::transport_v2::{self, Block, Effect, FrozenDecision, Policy, State},
    tx::{PopulatedTransaction, VerifiableTransaction},
};

impl TransactionValidator {
    /// Recheck the exact selected prefix and transaction at acceptance. The
    /// effect is published with its native UTXO/nonce batch by the caller.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_isolated_recovery_v2(
        &self,
        params: &Params,
        state: &State,
        policy: &Policy<'_>,
        block: &Block<'_>,
        decision: &FrozenDecision<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        past_median_time: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<Effect> {
        let selected = block.selected.parent();
        if params.net.network_type != NetworkType::Devnet
            || !self.recovery_native_active_v1(
                params.native_pq_launch().map(|p| p.activation_daa),
                block.containing_daa,
                block.accepting_daa,
            )
            || !block.window.allows(params, selected, block.containing_daa, block.accepting_daa)
        {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        self.check_isolated_recovery_shape_v2(tx.tx())?;
        let snapshot = tx.tx().clone();
        self.validate_tx_in_header_context_with_args(&snapshot, block.containing_daa, past_median_time)?;
        let entry = tx.utxo(0).cloned().ok_or(TxRuleError::MissingTxOutpoints)?;
        let populated = PopulatedTransaction::new(&snapshot, vec![entry]);
        let fee = self.recovery_native_fee_v1(params, &populated, block.accepting_daa, mass_and_feerate_threshold)?;
        let unavailable = || {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery V2",
                "selected recovery state changed or unavailable",
            ))
        };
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
