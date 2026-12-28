//! Inactive verifier for the incident proposal. The profile supplies exact
//! canonical terms before the first registration. Never learn the contract
//! from a first speaker, a fee plan, or a user-supplied closing transaction.
use super::super::Cost;
use super::*;

/// For comparison on an unmodified T12 parent only. This is neither an
/// adoption record nor authority to dispatch the experimental tags.
pub struct ReviewContract {
    pub(in crate::palw_state_v2::t12_expired) draft: Draft,
    pub(in crate::palw_state_v2::t12_expired) rule: Hash64,
}

impl ReviewContract {
    /// All three expectations must come from outside the encoded descriptor.
    /// The rules digest does not recurse through the concrete contract ID.
    pub fn decode(rule: Hash64, fence: u64, contract: Hash64, bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() != DRAFT || rule == Hash64::default() || contract == Hash64::default() || fence < 36852 {
            return Err(invalid());
        }
        let draft: Draft = borsh::from_slice(bytes)?;
        if draft.rules != rule || draft.fence != fence || draft.id()? != contract || borsh::to_vec(&draft)? != bytes {
            return Err(invalid());
        }
        Ok(Self { draft, rule })
    }

    /// Revalidate the incident, pinned expiry, schedule, owner keys and
    /// spend against the checked tip. No wallet quote or signer data.
    pub fn review_wire(
        &self,
        native: &dyn crate::api::ConsensusApi,
        params: &Params,
        parent: Hash64,
        at: &PalwBlockContextV2,
        extras: &PalwTransitionExtrasV1,
        tx: &Transaction,
    ) -> io::Result<EnrollmentReview> {
        use crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial;
        // Never call the UTXO reader under the schedule-state reader lock.
        super::super::proposal::pinned_tip(native, parent, || {
            let state = initial::at(native, parent, parent, |s| Ok(s.clone()))?;
            review_at_tip(native, params, &state, at, extras, self.rule, &self.draft, None, tx)
        })
    }
}

// The native validator must still enforce input availability, locks, ordinary
// transaction rules and block limits. The wallet's ceiling and local fee quote
// are not properties of a selected ledger.
pub(super) fn measure(params: &Params, parent: &PalwBlockContextV2, tx: &Transaction, entry: UtxoEntry) -> io::Result<Cost> {
    Payment::from_tx(tx)?;
    let output = &tx.outputs[0];
    let fee = entry.amount.checked_sub(output.value).filter(|v| *v > 0).ok_or_else(invalid)?;
    if entry.block_daa_score > parent.daa_score
        || (entry.is_coinbase
            && !crate::dns_finality::coinbase_spend_settled(
                entry.block_daa_score,
                parent.daa_score,
                params.coinbase_spend_maturity(),
                None,
            ))
        || entry.script_public_key != output.script_public_key
    {
        return Err(invalid());
    }
    let calc = crate::mass::MassCalculator::new_with_consensus_params(params);
    let mass = calc.calc_non_contextual_masses(tx);
    let populated = PopulatedTransaction::new(tx, vec![entry]);
    let storage = calc.calc_contextual_masses(&populated).ok_or_else(invalid)?.storage_mass;
    use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
    let envelope = NativeCarrierEnvelopeV22 {
        max_payload_bytes: tx.payload.len() as u64,
        max_storage_mass: mass.max(),
        ..funded_control_envelope()
    };
    NativeCarriageMassParamsV22::from_consensus_params(params).check_transaction(&envelope, &populated).map_err(io::Error::other)?;
    if tx.mass() != storage || crate::mldsa87_primitives::authenticated_first_payer(&populated).is_none() {
        return Err(invalid());
    }
    Ok(Cost { payload: tx.payload.len() as u64, compute: mass.compute_mass, transient: mass.transient_mass, storage, fee })
}

impl Enrollment<'_> {
    // Drop the entire scratch builder on error. A single successful part
    // neither consumes the incident nor authorizes a service.
    pub(super) fn trial(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        at: &PalwBlockContextV2,
        extras: &PalwTransitionExtrasV1,
        rule: Hash64,
        tx: &Transaction,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<EnrollmentReview> {
        if tx.payload.starts_with(CLOSE) {
            let opening = self.opening(tx)?;
            return review_inner(params, state, at, extras, rule, self.parts.draft, self.parts.packets()?, Some(opening), unspent)
                .map(EnrollmentReview::Close);
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
        let mut b = TransitionBuilder::try_new(state, &bundle.state, false, false, false, false, extras).map_err(io::Error::other)?;
        match self.stage(&mut b, at, tx)? {
            part @ EnrollmentReview::Part { .. } => Ok(part),
            _ => Err(invalid()),
        }
    }
}
