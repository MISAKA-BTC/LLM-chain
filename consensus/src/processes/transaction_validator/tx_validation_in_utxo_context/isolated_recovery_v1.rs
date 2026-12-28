//! Explicit private admission. No ordinary validation entry calls this module.
use super::{TransactionValidator, TxResult, TxRuleError};
use kaspa_consensus_core::{
    config::params::Params,
    network::NetworkType,
    palw_mode_v2::{PALW_MIRRORED_STANDARD_TX_MASS, PALW_STANDARD_TX_BYTES},
    palw_native_resource_v1::NativeCoverageV1,
    pq_accounts::native::recovery_fee::{
        acceptance::{self, Authority, VerifiedFee},
        ledger::{Effect, Operation, OwnerView, Window},
    },
    tx::{PopulatedTransaction, VerifiableTransaction},
};

mod decisions;
pub use decisions::{AcceptedVotes, ActivationLedger, FreezeLedger};

/// Only the validator can publish a branch effect. Replacing this snapshot
/// or accepting another operation requires an updated selected-state view.
pub struct OwnerLedger<'a> {
    view: OwnerView<'a>,
    effect: Option<Effect>,
}
impl<'a> OwnerLedger<'a> {
    pub fn new(view: OwnerView<'a>) -> Self {
        Self { view, effect: None }
    }
    pub fn effect(&self) -> Option<&Effect> {
        self.effect.as_ref()
    }
    pub fn undo(&mut self, expected: &Effect) -> bool {
        if self.effect.as_ref() != Some(expected) {
            return false;
        }
        self.effect = None;
        true
    }
}

impl TransactionValidator {
    /// Apply only to a private branch overlay. Re-run native validation
    /// with the acceptance clocks, even for a prechecked mempool transaction.
    pub fn accept_isolated_owner_recovery_v1(
        &self,
        params: &Params,
        ledger: &mut OwnerLedger<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
    ) -> TxResult<()> {
        if ledger.effect.is_some() {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let token = self.validate_isolated_recovery_v1(
            params,
            ledger.view.window(),
            &ledger.view,
            tx,
            containing_daa,
            past_median_time,
            accepting_daa,
            None,
        )?;
        let effect = ledger.view.preview(params, tx, containing_daa, accepting_daa, token).map_err(|_| {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery",
                "selected recovery overlay changed or unavailable",
            ))
        })?;
        ledger.effect = Some(effect);
        Ok(())
    }

    /// Validate the signed transaction against the caller's selected-parent
    /// authority. Only the mempool supplies a replacement fee threshold.
    /// The ledger must recheck the returned authorization at atomic commit.
    #[allow(clippy::too_many_arguments)]
    pub fn validate_isolated_recovery_v1(
        &self,
        params: &Params,
        window: &Window,
        parent: &(impl Authority + ?Sized),
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<VerifiedFee> {
        self.validate_isolated_fee_v1(
            params,
            window,
            parent,
            tx,
            containing_daa,
            past_median_time,
            accepting_daa,
            mass_and_feerate_threshold,
            Operation::AuthRecover,
            |_| Ok(()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_isolated_fee_v1(
        &self,
        params: &Params,
        window: &Window,
        parent: &(impl Authority + ?Sized),
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
        expected: Operation,
        preflight: impl FnOnce(&PopulatedTransaction<'_>) -> TxResult<()>,
    ) -> TxResult<VerifiedFee> {
        let selected = parent.selected_parent();
        let raw = tx.tx();
        if params.net.network_type != NetworkType::Devnet
            || !self.recovery_native_active_v1(params.native_pq_launch().map(|p| p.activation_daa), containing_daa, accepting_daa)
            || !window.allows(params, selected, containing_daa, accepting_daa)
            || raw.payload.len() as u64 > PALW_STANDARD_TX_BYTES
        {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        self.check_isolated_fee_shape_v1(raw, expected)?;
        self.validate_tx_in_header_context_with_args(raw, containing_daa, past_median_time)?;

        // Freeze the interior-mutable mass together with the exact entries
        // used for both the native checks and recovery signature digest.
        let snapshot = raw.clone();
        let entries = (0..snapshot.inputs.len())
            .map(|i| tx.utxo(i).cloned().ok_or(TxRuleError::MissingTxOutpoints))
            .collect::<TxResult<Vec<_>>>()?;
        let populated = PopulatedTransaction::new(&snapshot, entries);
        let fee = self.recovery_native_fee_v1(params, &populated, accepting_daa, mass_and_feerate_threshold)?;

        preflight(&populated)?;
        let unavailable = || {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery",
                "selected recovery authority changed or unavailable",
            ))
        };
        let verified = acceptance::verify(params, parent, &populated, accepting_daa).map_err(|error| match error {
            acceptance::Error::Unavailable | acceptance::Error::Changed => unavailable(),
            _ => TxRuleError::PqInputUnauthorized(0),
        })?;
        if verified.selected_parent() != selected || parent.selected_parent() != selected || raw.mass() != snapshot.mass() {
            return Err(unavailable());
        }
        if verified.fee() != fee || verified.operation() != expected {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        Ok(verified)
    }

    pub(super) fn recovery_native_active_v1(&self, launch: Option<u64>, containing_daa: u64, accepting_daa: u64) -> bool {
        launch.is_some_and(|cut| {
            cut != u64::MAX
                && self.native_pq_from_daa == Some(cut)
                && containing_daa >= cut
                && accepting_daa >= cut
                && self.resolved_script_policy(containing_daa).pq_only
                && self.resolved_script_policy(accepting_daa).pq_only
        })
    }

    pub(super) fn recovery_native_fee_v1(
        &self,
        params: &Params,
        populated: &PopulatedTransaction<'_>,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<u64> {
        if populated.entries.iter().any(|entry| entry.block_daa_score > accepting_daa) {
            return Err(TxRuleError::MissingTxOutpoints);
        }
        self.check_dns_retirement(populated.tx(), accepting_daa)?;
        self.check_transaction_coinbase_maturity(populated, accepting_daa, None)?;
        let total_in = self.check_transaction_input_amounts(populated)?;
        let fee = self.check_output_values_and_compute_fee(populated, total_in)?;
        self.check_mass_commitment(populated)?;
        Self::check_sequence_lock(populated, accepting_daa)?;
        self.check_isolated_fee_mass_v1(params, populated, mass_and_feerate_threshold)?;
        super::super::relay_policy::check_feerate_threshold(fee, mass_and_feerate_threshold)?;
        self.check_input_script_classes(populated, accepting_daa)?;
        Ok(fee)
    }

    fn check_isolated_fee_mass_v1(
        &self,
        params: &Params,
        populated: &PopulatedTransaction<'_>,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<()> {
        // Include every witness, output and carrier byte. The lifecycle
        // payload limit alone does not bound the serialized transaction.
        let raw = populated.tx();
        let bytes = kaspa_consensus_core::mass::transaction_estimated_serialized_size(raw)
            .max(borsh::object_length(raw).map_err(|_| TxRuleError::MassIncomputable)? as u64);
        if bytes > PALW_STANDARD_TX_BYTES
            || raw.inputs.iter().enumerate().any(|(index, _)| populated.utxo(index).is_none_or(|entry| entry.amount == 0))
        {
            return Err(TxRuleError::MassIncomputable);
        }
        let mass = self.mass_calculator.calc_non_contextual_masses(raw).max().max(raw.mass());
        if mass == 0 || mass > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS) {
            return Err(TxRuleError::MassIncomputable);
        }
        if let Some((expected, threshold)) = mass_and_feerate_threshold {
            if mass != expected || !threshold.is_finite() || threshold < 0.0 {
                return Err(TxRuleError::FeerateTooLow);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        config::params::{DEVNET_PARAMS, PqEnforcementMode},
        constants::TX_VERSION,
        mass::MassCalculator,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        pq_accounts::native::recovery_fee::{isolated_v1::WITNESS_BYTES, ledger::PAYLOAD_BYTES},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
    };

    // Structurally valid framing only. Neither the payload nor the witness
    // carries an authorization in these native precondition tests.
    pub(super) fn fixture() -> (TransactionValidator, Transaction) {
        let mut validator = TransactionValidator::new_for_tests(4, 4, 16_384, 256, 100, 10, 32, Default::default())
            .with_lifecycle_undecodable_tolerated_for_tests(false)
            .with_native_pq_activation(Some(100));
        validator.pq_enforcement = PqEnforcementMode::Consensus;
        validator.mass_calculator = MassCalculator::new_with_consensus_params(&DEVNET_PARAMS);
        let mut frame = b"RECOVERY_FEE/V1R".to_vec();
        frame.resize(WITNESS_BYTES, 0);
        let mut payload = b"AUTH_RECOVER/V1".to_vec();
        payload.resize(PAYLOAD_BYTES, 0);
        let point = TransactionOutpoint::new(Hash64::from_bytes([1; 64]), 0);
        let tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, frame, 2, 1)],
            vec![TransactionOutput::new(100_000_000, p2pkh_mldsa87_spk(&[2; 64]))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        (validator, tx)
    }

    #[test]
    fn isolated_recovery_shape_does_not_open_the_ordinary_door() {
        let (validator, mut tx) = fixture();
        let too_big = Err(TxRuleError::TooBigSignatureScript(0, 16_384));
        assert_eq!(validator.validate_tx_in_isolation(&tx), too_big);
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), Ok(()));
        assert_eq!(validator.validate_tx_in_header_context_with_args(&tx, 99, 0), too_big);
        assert_eq!(validator.validate_tx_in_header_context_with_args(&tx, 100, 0), Ok(()));
        let mut ordinary = tx.clone();
        ordinary.inputs[0].signature_script.clear();
        assert!(matches!(validator.validate_tx_in_isolation(&ordinary), Err(TxRuleError::InvalidPalwLifecyclePayload(_))));
        tx.outputs[0].value = 0;
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), Err(TxRuleError::TxOutZero(0)));
        tx.outputs[0].value = 1;
        tx.inputs[0].signature_script.pop();
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), Err(TxRuleError::PqInputUnauthorized(0)));
    }

    #[test]
    fn isolated_witness_cannot_enter_an_ordinary_populated_validation_shortcut() {
        use super::super::TxValidationFlags;
        let (validator, tx) = fixture();
        let entry = UtxoEntry::new(100_000_007, tx.outputs[0].script_public_key.clone(), 100, false);
        let populated = PopulatedTransaction::new(&tx, vec![entry]);
        tx.set_mass(validator.mass_calculator.calc_contextual_masses(&populated).unwrap().storage_mass);
        for flags in [TxValidationFlags::SkipScriptChecks, TxValidationFlags::SkipMassCheck, TxValidationFlags::Full] {
            assert_eq!(
                validator.validate_populated_transaction_and_get_fee(&populated, 110, flags, None, None),
                Err(TxRuleError::PqInputUnauthorized(0))
            );
        }
    }

    #[test]
    fn isolated_recovery_requires_matching_owner_payload_and_fee_operation() {
        let (validator, mut tx) = fixture();
        let invalid = Err(TxRuleError::PqInputUnauthorized(0));
        tx.inputs[0].signature_script[b"RECOVERY_FEE/V1".len()] = b'A';
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), invalid);
        tx.inputs[0].signature_script[b"RECOVERY_FEE/V1".len()] = b'R';
        tx.payload.push(0);
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), invalid);
        tx.payload.pop();
        tx.payload[0] ^= 1;
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), invalid);
    }

    #[test]
    fn isolated_recovery_requires_native_activation_at_both_clocks() {
        let (validator, _) = fixture();
        assert!(!validator.recovery_native_active_v1(None, 100, 100));
        assert!(!validator.recovery_native_active_v1(Some(99), 100, 100));
        assert!(!validator.recovery_native_active_v1(Some(100), 99, 100));
        assert!(!validator.recovery_native_active_v1(Some(100), 100, 99));
        assert!(validator.recovery_native_active_v1(Some(100), 100, 100));
        let dormant = validator.with_native_pq_activation(None);
        assert!(!dormant.recovery_native_active_v1(Some(100), 100, 100));
    }

    #[test]
    fn isolated_recovery_native_fee_requires_maturity_relative_lock_and_exact_mass() {
        let (validator, tx) = fixture();
        let entry = UtxoEntry::new(100_000_007, tx.outputs[0].script_public_key.clone(), 100, true);
        let mut populated = PopulatedTransaction::new(&tx, vec![entry]);
        let mass = validator.mass_calculator.calc_contextual_masses(&populated).unwrap().storage_mass;
        tx.set_mass(mass);
        assert!(matches!(
            validator.recovery_native_fee_v1(&DEVNET_PARAMS, &populated, 109, None),
            Err(TxRuleError::ImmatureCoinbaseSpend(..))
        ));
        assert_eq!(validator.recovery_native_fee_v1(&DEVNET_PARAMS, &populated, 110, None), Ok(7));
        populated.entries[0].is_coinbase = false;
        assert_eq!(
            validator.recovery_native_fee_v1(&DEVNET_PARAMS, &populated, 101, None),
            Err(TxRuleError::SequenceLockConditionsAreNotMet)
        );
        tx.set_mass(mass + 1);
        assert_eq!(
            validator.recovery_native_fee_v1(&DEVNET_PARAMS, &populated, 110, None),
            Err(TxRuleError::WrongMass(mass, mass + 1))
        );
    }
}

#[cfg(test)]
mod signed;
