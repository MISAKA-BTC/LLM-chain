//! Authorized transfers leave both recovery counters untouched.
use super::*;
use crate::model::stores::isolated_recovery_v2::Origin;
use kaspa_consensus_core::{
    hashing::tx::hash, pq_accounts::native::recovery_fee::transport_capacity::Resources, utxo::utxo_diff::UtxoDiff,
};

/// Only the validator can construct a receipt. The DB compares the ordered
/// inputs and full signed transaction hash, never an unordered diff encoding.
pub(crate) struct Spent {
    origin: Origin,
    active: owner::spend::Active,
    signed: Hash64,
    daa: u64,
    fee: u64,
    required: Resources,
    diff: UtxoDiff,
}

impl Spent {
    pub(crate) fn read_receipt(&self, tx: &Transaction) -> owner::SuccessorReceipt {
        owner::SuccessorReceipt {
            txid: tx.id(),
            signed_hash: self.signed,
            block: self.origin.accepting,
            index: self.origin.ordinal,
            daa: self.daa,
            fee: self.fee,
            active: self.active,
        }
    }

    pub(crate) fn daa(&self) -> u64 {
        self.daa
    }
    #[cfg(test)]
    pub(crate) fn required(&self) -> Resources {
        self.required
    }
    pub(crate) fn diff(&self) -> &UtxoDiff {
        &self.diff
    }
    pub(crate) fn active(&self) -> owner::spend::Active {
        self.active
    }
    pub(crate) fn checkpoint(&self, origin: Origin, tx: &Transaction) -> std::io::Result<Vec<u8>> {
        if origin != self.origin || !tx.id_is_current() || hash(tx) != self.signed {
            return Err(std::io::Error::other("successor spend differs from verified transaction"));
        }
        let inputs: Vec<_> = tx.inputs.iter().map(|i| &self.diff.remove[&i.previous_outpoint]).collect();
        borsh::to_vec(&(origin, self.active, self.signed, self.daa, self.fee, self.required.0, inputs))
    }
}

impl TransactionValidator {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn accept_isolated_successor_spend(
        &self,
        params: &Params,
        ledger: &owner::Ledger,
        policy: &Policy<'_>,
        block: &Block<'_>,
        funding: &RecoveryFunds<'_>,
        index: u32,
        enrollment: &owner::Enrollment,
        tx: &(impl VerifiableTransaction + Sync),
        past_median_time: u64,
        threshold: Option<(u64, f64)>,
    ) -> TxResult<Spent> {
        let (snapshot, entries, fee, parent) =
            self.isolated_native_inputs(params, block, funding, tx, past_median_time, threshold, owner::spend::is_frame)?;
        let populated = PopulatedTransaction::new(&snapshot, entries);
        let unavailable = || {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated successor spend",
                "selected owner state changed or unavailable",
            ))
        };
        let active = ledger.finalized().ok_or(TxRuleError::PqInputUnauthorized(0))?;
        let required = ledger.check_spend(params, policy, block, enrollment, &populated).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData { TxRuleError::PqInputUnauthorized(0) } else { unavailable() }
        })?;
        let signed = hash(&snapshot);
        if block.selected.active_successor(enrollment.terms().account.owner).map_err(|_| unavailable())? != Some(active)
            || block.selected.parent() != parent
            || hash(tx.tx()) != signed
            || tx.tx().mass() != snapshot.mass()
        {
            return Err(unavailable());
        }
        let mut diff = UtxoDiff::default();
        diff.add_transaction(&populated, block.accepting_daa).map_err(|_| TxRuleError::PqInputUnauthorized(0))?;
        if diff.remove.len() != snapshot.inputs.len() || diff.add.len() != snapshot.outputs.len() {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let origin = Origin { parent, accepting: block.block, carrier: block.block, ordinal: index };
        Ok(Spent { origin, active, signed, daa: block.accepting_daa, fee, required, diff })
    }
}
