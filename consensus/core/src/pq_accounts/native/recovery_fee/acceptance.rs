//! Private integration admission only. The selected view includes earlier
//! operations in canonical acceptance order. Public presets have no entry here.
use super::{Operation, SelectedParent, isolated_v1};
use crate::{
    Hash64,
    config::params::Params,
    hashing::tx::hash,
    tx::{Transaction, VerifiableTransaction},
};
use std::io;

/// The payload authorization, payer nonce and replay indexes must all come
/// from the same authenticated view. Missing replay data is an error.
pub trait Authority: SelectedParent {
    fn selected_parent(&self) -> Hash64;
    fn operation_applied(&self, operation_id: Hash64) -> io::Result<bool>;
    fn txid_applied(&self, txid: Hash64) -> io::Result<bool>;
}

/// An identical authorized payload cannot be charged again by choosing new
/// fee outpoints, a different payer, another fee nonce, or a fresh witness.
pub fn operation_id(payload: &[u8]) -> Hash64 {
    kaspa_hashes::blake2b_512_keyed(b"MISAKA/isolated/recovery-operation/v1", payload)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(isolated_v1::Error),
    StaleTransactionId,
    Unavailable,
    DuplicateOperation,
    DuplicateTransaction,
    Changed,
    CommitFailed,
}

/// Constructed only after the complete fee and operation verification.
/// No public constructor, deserialization or independent mutators.
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedFee {
    operation_id: Hash64,
    operation: Operation,
    nonce: u64,
    owner: Hash64,
    fee: u64,
    txid: Hash64,
    signed: Hash64,
    entries: Hash64,
    params_id: kaspa_hashes::Hash,
    selected_parent: Hash64,
    accepting_daa: u64,
}

impl VerifiedFee {
    pub fn operation_id(&self) -> Hash64 {
        self.operation_id
    }
    pub fn operation(&self) -> Operation {
        self.operation
    }
    pub fn nonce(&self) -> u64 {
        self.nonce
    }
    pub fn owner(&self) -> Hash64 {
        self.owner
    }
    pub fn fee(&self) -> u64 {
        self.fee
    }
    pub fn txid(&self) -> Hash64 {
        self.txid
    }
    pub fn selected_parent(&self) -> Hash64 {
        self.selected_parent
    }
    pub fn accepting_daa(&self) -> u64 {
        self.accepting_daa
    }
}

pub fn verify(
    params: &Params,
    parent: &(impl Authority + ?Sized),
    populated: &impl VerifiableTransaction,
    daa: u64,
) -> Result<VerifiedFee, Error> {
    let tx = populated.tx();
    let selected_parent = parent.selected_parent();
    // Inspection bounds the raw frame before hashing it and calls the same
    // authority for payload authorization, the next payer nonce and funds.
    let checked = isolated_v1::inspect(params, parent, populated, daa).map_err(Error::Invalid)?;
    if !tx.id_is_current() {
        return Err(Error::StaleTransactionId);
    }
    let operation_id = operation_id(&tx.payload);
    if parent.operation_applied(operation_id).map_err(|_| Error::Unavailable)? {
        return Err(Error::DuplicateOperation);
    }
    if parent.txid_applied(tx.id()).map_err(|_| Error::Unavailable)? {
        return Err(Error::DuplicateTransaction);
    }
    if selected_parent != parent.selected_parent() || hash(tx) != checked.signed {
        return Err(Error::Changed);
    }
    Ok(VerifiedFee {
        operation_id,
        operation: checked.terms.operation,
        nonce: checked.terms.nonce,
        owner: checked.owner,
        fee: checked.fee,
        txid: tx.id(),
        signed: checked.signed,
        entries: checked.entries,
        params_id: params.consensus_params_id(),
        selected_parent,
        accepting_daa: daa,
    })
}

/// Revalidate under exclusive access immediately before the ledger batch.
/// The writer must atomically publish spend, fee, payload effect, both replay
/// indexes and next payer nonce, or publish nothing. It returns its undo data.
pub fn apply<S: Authority + ?Sized, U>(
    params: &Params,
    state: &mut S,
    populated: &impl VerifiableTransaction,
    daa: u64,
    expected: VerifiedFee,
    commit: impl FnOnce(&mut S, &VerifiedFee, &Transaction) -> io::Result<U>,
) -> Result<U, Error> {
    if state.selected_parent() != expected.selected_parent || daa != expected.accepting_daa {
        return Err(Error::Changed);
    }
    let current = verify(params, state, populated, daa)?;
    if current != expected {
        return Err(Error::Changed);
    }
    // Mass has interior mutability. Pass a fixed copy of the rechecked bytes.
    let snapshot = populated.tx().clone();
    if hash(&snapshot) != current.signed {
        return Err(Error::Changed);
    }
    commit(state, &current, &snapshot).map_err(|_| Error::CommitFailed)
}
