//! The signing body is an unsigned lifecycle transaction.
//! Isolated V1 diagnostics restore it from a single first-input witness.
//! Only private integration builds and tests can admit this form.
use crate::{
    Hash64,
    constants::TX_VERSION,
    hashing::tx::hash,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    pq_accounts::internal_address,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use misaka_pq_auth::account::recovery_fee::{Context, Input, Operation, Output, Rejection, Request};
use std::io;

pub mod isolated_v1;

#[cfg(any(test, feature = "private-integration-config"))]
pub mod acceptance;
#[cfg(any(test, feature = "private-integration-config"))]
mod carrier;
#[cfg(any(test, feature = "private-integration-config"))]
pub use carrier::{IsolatedCarrier, isolated_carrier};
#[cfg(any(test, feature = "private-integration-config"))]
pub mod ledger;
#[cfg(any(test, feature = "private-integration-config"))]
pub mod transport;
#[cfg(any(test, feature = "private-integration-config"))]
pub mod transport_capacity;
#[cfg(any(test, feature = "private-integration-config"))]
pub mod transport_v2;

/// Framing only. This must never authorize an input, a payload or a fee.
#[cfg(any(test, feature = "private-integration-config"))]
pub fn is_isolated_v1_frame(tx: &crate::tx::Transaction) -> bool {
    tx.version == TX_VERSION
        && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.gas == 0
        && !tx.payload.is_empty()
        && isolated_v1::frame(tx).is_ok()
}

/// All methods must consult the same authenticated selected-parent snapshot.
/// No default implementation assumes an unlocked UTXO or an active plan.
pub trait SelectedParent {
    fn registry(&self) -> &PalwKernelRouteStateV1;

    /// Return the exact entry only after checking maturity, liability bonds,
    /// bridge reserves and other locks. Missing or uncertain state must fail.
    fn ordinary_funds(&self, point: &TransactionOutpoint, accepting_daa: u64) -> io::Result<Option<UtxoEntry>>;

    /// Require the complete canonical payload and its own owner or quorum
    /// authorization under the active recovery plan. Derive eligibility,
    /// limits, nonce and the allowed operation independently of the witness.
    fn authorized_recovery(&self, payload: &[u8], payer: Hash64, accepting_daa: u64) -> io::Result<Context>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Terms {
    pub operation: Operation,
    pub nonce: u64,
    pub expires_daa: u64,
    pub fee_limit: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidCarrier,
    MixedWitness,
    MissingOrLockedInput,
    NonstandardScript,
    UnauthorizedPayload,
    RegistryMismatch,
    Fee(Rejection),
}

impl Terms {
    pub fn digest(
        &self,
        parent: &(impl SelectedParent + ?Sized),
        tx: &impl VerifiableTransaction,
        accepting_daa: u64,
    ) -> Result<Hash64, Error> {
        self.with_request(parent, tx, accepting_daa, |ctx, req| ctx.digest(req, accepting_daa))
    }

    /// Return the fee only. The caller still owns native checks, resource
    /// accounting, and atomic application of payload, spend and nonce.
    pub fn verify(
        &self,
        parent: &(impl SelectedParent + ?Sized),
        tx: &impl VerifiableTransaction,
        accepting_daa: u64,
        keys: &[u8],
        signature: &[u8],
    ) -> Result<u64, Error> {
        self.with_request(parent, tx, accepting_daa, |ctx, req| ctx.verify(req, accepting_daa, keys, signature))
    }

    fn with_request<T>(
        &self,
        parent: &(impl SelectedParent + ?Sized),
        populated: &impl VerifiableTransaction,
        daa: u64,
        check: impl FnOnce(&Context, &Request<'_>) -> Result<T, Rejection>,
    ) -> Result<T, Error> {
        let tx = populated.tx();
        if tx.version != TX_VERSION
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.gas != 0
            || tx.payload.is_empty()
            || tx.inputs.is_empty()
        {
            return Err(Error::InvalidCarrier);
        }
        if tx.inputs.iter().any(|input| !input.signature_script.is_empty()) {
            return Err(Error::MixedWitness);
        }
        let first = populated.utxo(0).ok_or(Error::MissingOrLockedInput)?;
        let payer = p2pkh_mldsa87_payload(&first.script_public_key).ok_or(Error::NonstandardScript)?;
        let ctx = parent.authorized_recovery(&tx.payload, payer, daa).map_err(|_| Error::UnauthorizedPayload)?;
        if tx.inputs.len() > ctx.max_inputs as usize || tx.outputs.len() > ctx.max_outputs as usize {
            return Err(Error::Fee(Rejection::Capacity));
        }
        let registry = parent.registry();
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        if network != ctx.network
            || payer != ctx.account.owner
            || registry.pq_account(payer, internal_address(network, payer)).map_err(|_| Error::RegistryMismatch)? != Some(ctx.account)
        {
            return Err(Error::RegistryMismatch);
        }
        let mut inputs = Vec::with_capacity(tx.inputs.len());
        for (i, input) in tx.inputs.iter().enumerate() {
            let point = input.previous_outpoint;
            let entry = parent
                .ordinary_funds(&point, daa)
                .map_err(|_| Error::MissingOrLockedInput)?
                .filter(|entry| populated.utxo(i) == Some(entry))
                .ok_or(Error::MissingOrLockedInput)?;
            inputs.push(Input {
                txid: point.transaction_id,
                index: point.index,
                sequence: input.sequence,
                owner: p2pkh_mldsa87_payload(&entry.script_public_key).ok_or(Error::NonstandardScript)?,
                amount: entry.amount,
                unencumbered: true,
            });
        }
        let outputs = tx
            .outputs
            .iter()
            .map(|output| {
                let owner = p2pkh_mldsa87_payload(&output.script_public_key).ok_or(Error::NonstandardScript)?;
                Ok(Output { owner, amount: output.value })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        // Recompute the full transaction hash, never the cached ID. This
        // commits the canonical payload plus lock time, sigops and mass.
        let request = Request {
            operation: self.operation,
            payload: hash(tx),
            nonce: self.nonce,
            expires_daa: self.expires_daa,
            fee_limit: self.fee_limit,
            inputs: &inputs,
            outputs: &outputs,
        };
        check(&ctx, &request).map_err(Error::Fee)
    }
}

#[cfg(test)]
mod tests;
