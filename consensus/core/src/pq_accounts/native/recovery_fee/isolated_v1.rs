//! Isolated RECOVERY_FEE V1 framing experiment. The ASCII labels below are
//! local to these diagnostics, not an assignment in the consensus registry.
//! In particular, a complete frame exceeds T12's ordinary script limit.
use super::{Error as FeeError, Operation, SelectedParent, Terms};
use crate::{
    config::params::Params,
    mass::{MassCalculator, NonContextualMasses},
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    palw_mode_v2::{PALW_MIRRORED_STANDARD_TX_MASS, PALW_STANDARD_TX_BYTES},
    tx::{PopulatedTransaction, VerifiableTransaction},
};
use misaka_pq_auth::account::{KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};

pub(super) const LABEL: &[u8] = b"RECOVERY_FEE/V1";
const SLH_BYTES: usize = SIGNATURE_PAIR_BYTES - MLDSA87_SIGNATURE_LEN;
pub const WITNESS_BYTES: usize = LABEL.len() + 1 + 3 * 8 + KEY_PAIR_BYTES + SLH_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidWitness,
    InvalidPlacement,
    OverBudget,
    Fee(FeeError),
}

/// Fixed-width borrowed data. Never allocate based on an embedded length.
pub struct Witness<'a> {
    pub terms: Terms,
    pub keys: &'a [u8],
    pub signature: &'a [u8],
}

impl<'a> Witness<'a> {
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        if self.keys.len() != KEY_PAIR_BYTES || self.signature.len() != SLH_BYTES {
            return Err(Error::InvalidWitness);
        }
        let mut frame = Vec::with_capacity(WITNESS_BYTES);
        frame.extend_from_slice(LABEL);
        frame.push(match self.terms.operation {
            Operation::AuthRecover => b'R',
            Operation::CryptoRecoveryActivate => b'A',
        });
        for value in [self.terms.nonce, self.terms.expires_daa, self.terms.fee_limit] {
            frame.extend_from_slice(&value.to_be_bytes());
        }
        frame.extend_from_slice(self.keys);
        frame.extend_from_slice(self.signature);
        Ok(frame)
    }

    pub fn decode(frame: &'a [u8]) -> Result<Self, Error> {
        if frame.len() != WITNESS_BYTES {
            return Err(Error::InvalidWitness);
        }
        let body = frame.strip_prefix(LABEL).ok_or(Error::InvalidWitness)?;
        let operation = match body[0] {
            b'R' => Operation::AuthRecover,
            b'A' => Operation::CryptoRecoveryActivate,
            _ => return Err(Error::InvalidWitness),
        };
        let mut rest = &body[1..];
        let mut word = || {
            let (bytes, tail) = rest.split_first_chunk::<8>().ok_or(Error::InvalidWitness)?;
            rest = tail;
            Ok::<_, Error>(u64::from_be_bytes(*bytes))
        };
        let terms = Terms { operation, nonce: word()?, expires_daa: word()?, fee_limit: word()? };
        let (keys, signature) = rest.split_at(KEY_PAIR_BYTES);
        Ok(Self { terms, keys, signature })
    }
}

pub(super) fn frame(tx: &crate::tx::Transaction) -> Result<Witness<'_>, Error> {
    let (first, other) = tx.inputs.split_first().ok_or(Error::InvalidPlacement)?;
    if first.sig_op_count != 1 || other.iter().any(|i| i.sig_op_count != 0 || !i.signature_script.is_empty()) {
        return Err(Error::InvalidPlacement);
    }
    Witness::decode(&first.signature_script)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub fee: u64,
    pub masses: NonContextualMasses,
    pub exceeds_script_limit: bool,
    pub(super) owner: crate::Hash64,
    pub(super) signed: crate::Hash64,
    pub(super) entries: crate::Hash64,
    pub(super) terms: Terms,
}

/// Only measures the ordinary calculator's cost. This does not price SLH
/// verification, reserve capacity, or grant an exception to any script limit.
pub fn inspect(
    params: &Params,
    parent: &(impl SelectedParent + ?Sized),
    populated: &impl VerifiableTransaction,
    accepting_daa: u64,
) -> Result<Inspection, Error> {
    let tx = populated.tx();
    if tx.inputs.len() > params.max_tx_inputs
        || tx.outputs.len() > params.max_tx_outputs
        || tx.payload.len() as u64 > PALW_STANDARD_TX_BYTES
    {
        return Err(Error::OverBudget);
    }
    let witness = frame(tx)?;
    // Check every variable-size field before copying any transaction data.
    if tx.outputs.iter().any(|out| p2pkh_mldsa87_payload(&out.script_public_key).is_none()) {
        return Err(Error::Fee(FeeError::NonstandardScript));
    }
    if crate::mass::transaction_estimated_serialized_size(tx).max(borsh::object_length(tx).map_err(|_| Error::OverBudget)? as u64)
        > PALW_STANDARD_TX_BYTES
    {
        return Err(Error::OverBudget);
    }
    let masses = MassCalculator::new_with_consensus_params(params).calc_non_contextual_masses(tx);
    if masses.max() > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS) {
        return Err(Error::OverBudget);
    }
    let mut entries = Vec::with_capacity(tx.inputs.len());
    for index in 0..tx.inputs.len() {
        let entry = populated.utxo(index).ok_or(Error::Fee(FeeError::MissingOrLockedInput))?;
        p2pkh_mldsa87_payload(&entry.script_public_key).ok_or(Error::Fee(FeeError::NonstandardScript))?;
        entries.push(entry.clone());
    }
    // Bind the ephemeral inspection to the ordered entries, including
    // creation scores and coinbase flags that do not appear in the txid.
    let origin = kaspa_hashes::blake2b_512_keyed(
        b"MISAKA/isolated/recovery-fee/checked-inputs/v1",
        &borsh::to_vec(&entries).map_err(|_| Error::OverBudget)?,
    );
    let mut unsigned = tx.clone();
    let signed = crate::hashing::tx::hash(&unsigned);
    let owner = p2pkh_mldsa87_payload(&entries[0].script_public_key).ok_or(Error::Fee(FeeError::NonstandardScript))?;
    unsigned.inputs[0].signature_script.clear();
    let restored = PopulatedTransaction::new(&unsigned, entries);
    let fee = witness.terms.verify(parent, &restored, accepting_daa, witness.keys, witness.signature).map_err(Error::Fee)?;
    Ok(Inspection {
        fee,
        masses,
        owner,
        signed,
        entries: origin,
        terms: witness.terms,
        exceeds_script_limit: WITNESS_BYTES > params.max_signature_script_len,
    })
}
