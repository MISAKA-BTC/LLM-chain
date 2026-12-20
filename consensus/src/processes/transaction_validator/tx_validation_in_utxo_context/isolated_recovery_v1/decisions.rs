//! Single-decision overlays for the private transport. Neither a local vote
//! cache nor a successful preflight publishes a ledger effect.
use super::super::TxValidationFlags;
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport::{ActivationEffect, ActivationView, FreezeEffect, FreezeView};

pub type ActivationLedger<'a> = DecisionLedger<ActivationView<'a>, ActivationEffect>;
pub type FreezeLedger<'a> = DecisionLedger<FreezeView<'a>, FreezeEffect>;

/// Publish and undo the complete effect as one unit. The view holds the
/// selected snapshot and the branch replay index for the decision ID.
pub struct DecisionLedger<V, E> {
    view: V,
    effect: Option<E>,
}

impl<V, E: PartialEq> DecisionLedger<V, E> {
    pub fn new(view: V) -> Self {
        Self { view, effect: None }
    }

    pub fn effect(&self) -> Option<&E> {
        self.effect.as_ref()
    }

    pub fn undo(&mut self, expected: &E) -> bool {
        if self.effect.as_ref() != Some(expected) {
            return false;
        }
        self.effect = None;
        true
    }

    fn apply_once(&mut self, prepare: impl FnOnce(&mut V) -> TxResult<E>) -> TxResult<()> {
        if self.effect.is_some() {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let effect = prepare(&mut self.view)?;
        self.effect = Some(effect);
        Ok(())
    }
}

/// A borrow of a successful acceptance. An undone or preflight-only
/// decision cannot supply archive data. Never serialize an approval bit.
pub struct AcceptedVotes<'a> {
    pub(crate) signed_fee_hash: kaspa_consensus_core::Hash64,
    block: &'a kaspa_consensus_core::pq_accounts::native::recovery_fee::transport::Block<'a>,
}

impl<'a> AcceptedVotes<'a> {
    pub(crate) fn source(&self) -> &'a kaspa_consensus_core::pq_accounts::native::recovery_fee::transport::Block<'a> {
        self.block
    }
}

impl FreezeLedger<'_> {
    pub fn accepted_votes(&self) -> Option<AcceptedVotes<'_>> {
        self.effect.as_ref().map(|effect| AcceptedVotes { signed_fee_hash: effect.signed_fee_hash, block: &self.view.block })
    }
}

impl ActivationLedger<'_> {
    pub fn accepted_votes(&self) -> Option<AcceptedVotes<'_>> {
        self.effect.as_ref().map(|effect| AcceptedVotes { signed_fee_hash: effect.signed_fee_hash, block: self.view.block() })
    }
}

fn decision_error(error: acceptance::Error) -> TxRuleError {
    match error {
        acceptance::Error::Changed | acceptance::Error::Unavailable => {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<TransactionValidator>(
                "isolated recovery decision",
                "selected decision context changed or unavailable",
            ))
        }
        _ => TxRuleError::PqInputUnauthorized(0),
    }
}

impl TransactionValidator {
    /// Preflight only. The activation view supplies the complete decision and
    /// fragment context. A generic fee authority cannot select operation A.
    #[allow(clippy::too_many_arguments)]
    pub fn validate_isolated_activation_v1(
        &self,
        params: &Params,
        view: &ActivationView<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<VerifiedFee> {
        self.validate_isolated_fee_v1(
            params,
            view.window(),
            view,
            tx,
            containing_daa,
            past_median_time,
            accepting_daa,
            mass_and_feerate_threshold,
            Operation::CryptoRecoveryActivate,
            |signed| view.preflight(params, signed, containing_daa, accepting_daa).map(|_| ()).map_err(decision_error),
        )
    }

    /// Repeat native and payer checks at acceptance. Publish only after the
    /// view rechecks the signed transaction and supplies the entire effect.
    pub fn accept_isolated_activation_v1(
        &self,
        params: &Params,
        ledger: &mut ActivationLedger<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
    ) -> TxResult<()> {
        ledger.apply_once(|view| {
            let token =
                self.validate_isolated_activation_v1(params, view, tx, containing_daa, past_median_time, accepting_daa, None)?;
            view.preview(params, tx, containing_daa, accepting_daa, token).map_err(decision_error)
        })
    }

    /// A freeze must precede loss of ordinary spend authority. It has no
    /// recovery witness exception and cannot be paid by an operation A token.
    #[allow(clippy::too_many_arguments)]
    pub fn validate_isolated_freeze_v1(
        &self,
        params: &Params,
        view: &FreezeView<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<u64> {
        self.checked_freeze_payment(params, view, tx, containing_daa, past_median_time, accepting_daa, mass_and_feerate_threshold)
            .map(|effect| effect.cost.fee)
    }

    #[allow(clippy::too_many_arguments)]
    fn checked_freeze_payment(
        &self,
        params: &Params,
        view: &FreezeView<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
        mass_and_feerate_threshold: Option<(u64, f64)>,
    ) -> TxResult<FreezeEffect> {
        let selected = view.selected_parent();
        let raw = tx.tx();
        if !self.recovery_native_active_v1(params.native_pq_launch().map(|p| p.activation_daa), containing_daa, accepting_daa)
            || !view.window().allows(params, selected, containing_daa, accepting_daa)
        {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        self.check_isolated_freeze_shape_v1(raw)?;
        self.validate_tx_in_header_context_with_args(raw, containing_daa, past_median_time)?;
        let snapshot = raw.clone();
        if !snapshot.id_is_current() {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let entries = (0..snapshot.inputs.len())
            .map(|i| tx.utxo(i).cloned().ok_or(TxRuleError::MissingTxOutpoints))
            .collect::<TxResult<Vec<_>>>()?;
        let populated = PopulatedTransaction::new(&snapshot, entries);
        self.check_isolated_fee_mass_v1(params, &populated, mass_and_feerate_threshold)?;
        view.preflight(params, &populated, containing_daa, accepting_daa).map_err(decision_error)?;
        let fee = self.validate_with_native_registry(
            &populated,
            accepting_daa,
            TxValidationFlags::Full,
            mass_and_feerate_threshold,
            None,
            Some(view.registry()),
        )?;
        if selected != view.selected_parent() || snapshot.mass() != raw.mass() {
            return Err(decision_error(acceptance::Error::Changed));
        }
        view.preview(params, &populated, containing_daa, accepting_daa, fee).map_err(decision_error)
    }

    pub fn accept_isolated_freeze_v1(
        &self,
        params: &Params,
        ledger: &mut FreezeLedger<'_>,
        tx: &(impl VerifiableTransaction + Sync),
        containing_daa: u64,
        past_median_time: u64,
        accepting_daa: u64,
    ) -> TxResult<()> {
        ledger.apply_once(|view| self.checked_freeze_payment(params, view, tx, containing_daa, past_median_time, accepting_daa, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE;

    // Shape only. No fee, vote or actual admission is derived from these IDs.
    fn payload(kind: u8) -> Vec<u8> {
        let mut bytes = b"PQVOTE-TX/V1".to_vec();
        bytes.push(kind);
        for id in 1..=3 {
            bytes.extend_from_slice(&[id; 64]);
        }
        bytes.extend_from_slice(&[3, 3]);
        bytes
    }

    #[test]
    fn isolated_recovery_activation_pairs_only_a_with_the_exact_decision() {
        let (validator, mut tx) = super::super::tests::fixture();
        let activation = Operation::CryptoRecoveryActivate;
        let invalid = Err(TxRuleError::PqInputUnauthorized(0));
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), invalid);
        tx.payload = payload(b'A');
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), invalid);
        tx.inputs[0].signature_script[b"RECOVERY_FEE/V1".len()] = b'A';
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), Ok(()));
        assert!(validator.validate_tx_in_isolation(&tx).is_err());
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, Operation::AuthRecover), invalid);
        tx.payload.push(0);
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), invalid);
        tx.payload = payload(b'F');
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), invalid);
        tx.payload = payload(b'A');
        tx.inputs[0].signature_script.clear();
        assert_eq!(validator.check_isolated_fee_shape_v1(&tx, activation), invalid);
    }

    #[test]
    fn isolated_recovery_freeze_keeps_ordinary_script_limits_and_subnetwork() {
        let (validator, mut tx) = super::super::tests::fixture();
        tx.payload = payload(b'F');
        assert_eq!(validator.check_isolated_freeze_shape_v1(&tx), Err(TxRuleError::TooBigSignatureScript(0, 16_384)));
        tx.inputs[0].signature_script.clear();
        assert_eq!(validator.check_isolated_freeze_shape_v1(&tx), Ok(()));
        assert!(validator.validate_tx_in_isolation(&tx).is_err());
        tx.payload = payload(b'A');
        assert!(validator.check_isolated_freeze_shape_v1(&tx).is_err());
        tx.payload = payload(b'F');
        tx.subnetwork_id = SUBNETWORK_ID_NATIVE;
        assert!(validator.check_isolated_freeze_shape_v1(&tx).is_err());
    }

    #[test]
    fn isolated_recovery_decision_overlay_commits_once_and_requires_exact_undo() {
        let mut ledger = DecisionLedger::new(());
        assert!(ledger.apply_once(|_| Err(TxRuleError::MissingTxOutpoints)).is_err());
        assert!(ledger.effect().is_none());
        ledger.apply_once(|_| Ok(7)).unwrap();
        assert!(ledger.apply_once(|_| panic!("duplicate decision was prepared")).is_err());
        assert!(!ledger.undo(&8));
        assert_eq!(ledger.effect(), Some(&7));
        assert!(ledger.undo(&7));
        assert!(!ledger.undo(&7));
        assert!(ledger.effect().is_none());
        ledger.apply_once(|_| Ok(8)).unwrap();
        assert_eq!(ledger.effect(), Some(&8));
    }

    #[test]
    fn isolated_recovery_decision_distinguishes_missing_material_from_duplicate() {
        assert!(matches!(decision_error(acceptance::Error::Unavailable), TxRuleError::LocalNativeCapacityUnavailable(_)));
        assert_eq!(decision_error(acceptance::Error::DuplicateOperation), TxRuleError::PqInputUnauthorized(0));
    }
}
