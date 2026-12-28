//! Authorized transfers leave both recovery counters untouched.
use super::*;
use crate::model::stores::isolated_recovery_v2::Origin;
use kaspa_consensus_core::{
    hashing::tx::hash, pq_accounts::native::recovery_fee::transport_capacity::Resources, utxo::utxo_diff::UtxoDiff,
};
use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_payload, tx::TransactionOutpoint};

/// Only the validator can construct a receipt. The DB compares the ordered
/// inputs and full signed transaction hash, never an unordered diff encoding.
pub(crate) struct Spent {
    genesis: Hash64,
    owner: Hash64,
    txid: Hash64,
    origin: Origin,
    active: owner::spend::Active,
    signed: Hash64,
    daa: u64,
    fee: u64,
    required: Resources,
    diff: UtxoDiff,
}

impl Spent {
    pub(crate) fn read_receipt(&self) -> owner::SuccessorReceipt {
        owner::SuccessorReceipt {
            genesis: self.genesis,
            owner: self.owner,
            txid: self.txid,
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
        // Compare the original signed transaction with the complete reversible
        // change. Retain the existing checkpoint encoding for old records.
        let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "successor spend differs from verified transaction");
        if origin != self.origin
            || !tx.id_is_current()
            || tx.id() != self.txid
            || hash(tx) != self.signed
            || self.diff.remove.len() != tx.inputs.len()
            || self.diff.add.len() != tx.outputs.len()
        {
            return Err(invalid());
        }
        let mut inputs = Vec::with_capacity(tx.inputs.len());
        let mut seen = std::collections::HashSet::with_capacity(tx.inputs.len());
        let mut balance = 0u64;
        for input in &tx.inputs {
            let coin = self.diff.remove.get(&input.previous_outpoint).ok_or_else(invalid)?;
            if !seen.insert(input.previous_outpoint)
                || coin.block_daa_score > self.daa
                || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(self.owner)
            {
                return Err(invalid());
            }
            balance = balance.checked_add(coin.amount).ok_or_else(invalid)?;
            inputs.push(coin);
        }
        for (index, output) in tx.outputs.iter().enumerate() {
            let point = TransactionOutpoint::new(self.txid, u32::try_from(index).map_err(|_| invalid())?);
            let coin = self.diff.add.get(&point).ok_or_else(invalid)?;
            if coin.amount != output.value
                || coin.script_public_key != output.script_public_key
                || coin.is_coinbase
                || coin.block_daa_score != self.daa
                || self.diff.remove.contains_key(&point)
            {
                return Err(invalid());
            }
            balance = balance.checked_sub(output.value).ok_or_else(invalid)?;
        }
        if balance != self.fee {
            return Err(invalid());
        }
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
        Ok(Spent {
            genesis: params.genesis.hash,
            owner: enrollment.terms().account.owner,
            txid: snapshot.id(),
            origin,
            active,
            signed,
            daa: block.accepting_daa,
            fee,
            required,
            diff,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{TransactionInput, TransactionOutput},
    };

    // Only the checkpoint's consistency contract is under test. This
    // deliberately unsigned fixture is never submitted for authorization.
    #[test]
    fn spend_checkpoint_requires_exact_verified_id_inputs_outputs_and_fee() {
        let h = Hash64::from_u64_word;
        let owner = h(1);
        let point = TransactionOutpoint::new(h(2), 0);
        let input = UtxoEntry::new(19, p2pkh_mldsa87_spk(&owner.as_bytes()), 87, false);
        let tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, vec![], 0, 1)],
            vec![TransactionOutput::new(14, p2pkh_mldsa87_spk(&h(5).as_bytes()))],
            0,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let mut diff = UtxoDiff::default();
        diff.add_transaction(&PopulatedTransaction::new(&tx, vec![input]), 88).unwrap();
        let origin = Origin { parent: h(3), accepting: h(4), carrier: h(4), ordinal: 1 };
        let mut verified = Spent {
            owner,
            genesis: h(6),
            txid: tx.id(),
            origin,
            active: owner::spend::Active { history: h(7), finalized: h(3), generation: 3, key_commitment: h(8) },
            signed: hash(&tx),
            daa: 88,
            fee: 5,
            required: Resources([1; 6]),
            diff,
        };
        let checkpoint = verified.checkpoint(origin, &tx).unwrap();
        let receipt = verified.read_receipt();
        assert_eq!((receipt.owner, receipt.txid, receipt.fee), (owner, tx.id(), 5));
        let mut other = tx.clone();
        other.inputs[0].signature_script.push(1);
        assert_eq!(other.id(), tx.id());
        assert!(verified.checkpoint(origin, &other).is_err());
        assert!(verified.checkpoint(Origin { ordinal: 2, ..origin }, &tx).is_err());
        verified.owner = h(9);
        assert!(verified.checkpoint(origin, &tx).is_err());
        verified.owner = owner;
        verified.fee -= 1;
        assert!(verified.checkpoint(origin, &tx).is_err());
        verified.fee += 1;
        let output = TransactionOutpoint::new(tx.id(), 0);
        verified.diff.add.get_mut(&output).unwrap().block_daa_score -= 1;
        assert!(verified.checkpoint(origin, &tx).is_err());
        verified.diff.add.get_mut(&output).unwrap().block_daa_score += 1;
        let original = verified.diff.remove.remove(&point).unwrap();
        assert!(verified.checkpoint(origin, &tx).is_err());
        verified.diff.remove.insert(point, original);
        assert_eq!(verified.checkpoint(origin, &tx).unwrap(), checkpoint);
    }
}
