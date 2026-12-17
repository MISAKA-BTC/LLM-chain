//! RFC-0001 §11.6 draft fee authorization only. No wire tag or activation.
//!
//! The selected-state caller supplies the frozen eligibility, operation and
//! limits, maps canonical native scripts to full owners, and rejects mixed
//! witnesses. A verified fee must be consumed atomically with the independently
//! authorized payload and nonce. It never authorizes a regular spend.
use super::AccountPolicy;
use crate::SignaturePolicy;
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::{Hash64, blake2b_512_keyed};
use std::collections::BTreeSet;

pub const DOMAIN: &[u8] = b"MISAKA/draft/native/recovery-fee/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    AuthRecover,
    CryptoRecoveryActivate,
}

/// Reconstruct from authenticated state, never from the fee witness.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub network: Hash64,
    pub genesis: Hash64,
    pub plan: Hash64,
    pub crypto_generation: u64,
    pub account: AccountPolicy,
    /// The payer's independently qualified policy frozen before the failure.
    pub pre_enrolled: AccountPolicy,
    /// The specific operation permitted by the plan in the current state.
    pub allowed: Operation,
    pub next_nonce: u64,
    pub max_fee: u64,
    pub max_inputs: u32,
    pub max_outputs: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub txid: Hash64,
    pub index: u32,
    pub sequence: u64,
    pub owner: Hash64,
    pub amount: u64,
    /// Only a resolved, spendable ordinary UTXO may set this flag.
    pub unencumbered: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    pub owner: Hash64,
    pub amount: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub operation: Operation,
    /// Digest of the entire recovery payload, excluding this fee witness.
    pub payload: Hash64,
    pub nonce: u64,
    pub expires_daa: u64,
    pub fee_limit: u64,
    pub inputs: &'a [Input],
    pub outputs: &'a [Output],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    IneligiblePolicy,
    OperationNotAllowed,
    WrongNonce,
    Expired,
    Capacity,
    InvalidInput,
    DuplicateInput,
    InvalidChange,
    AmountOverflow,
    InvalidFee,
    InvalidKeys,
    InvalidSignature,
}

impl Context {
    pub fn digest(&self, request: &Request<'_>, accepting_daa: u64) -> Result<Hash64, Rejection> {
        self.checked_fee(request, accepting_daa).map(|(digest, _)| digest)
    }

    /// Verify the SLH-only payer signature and return the exact native fee.
    /// The old ML public key only opens the registered key-pair commitment.
    pub fn verify(&self, request: &Request<'_>, accepting_daa: u64, keys: &[u8], signature: &[u8]) -> Result<u64, Rejection> {
        let (digest, fee) = self.checked_fee(request, accepting_daa)?;
        if !self.account.matches_keys(keys) {
            return Err(Rejection::InvalidKeys);
        }
        let slh_key = &keys[keys.len() - slh::PK_LEN..];
        if slh_key.iter().all(|&byte| byte == 0) {
            return Err(Rejection::InvalidKeys);
        }
        if !crate::verify(SignaturePolicy::SlhDsaShake256s, slh_key, signature, digest.as_byte_slice(), DOMAIN) {
            return Err(Rejection::InvalidSignature);
        }
        Ok(fee)
    }

    fn checked_fee(&self, request: &Request<'_>, accepting_daa: u64) -> Result<(Hash64, u64), Rejection> {
        if self.account != self.pre_enrolled {
            return Err(Rejection::IneligiblePolicy);
        }
        if request.operation != self.allowed {
            return Err(Rejection::OperationNotAllowed);
        }
        if request.nonce != self.next_nonce || self.next_nonce == u64::MAX {
            return Err(Rejection::WrongNonce);
        }
        if accepting_daa > request.expires_daa {
            return Err(Rejection::Expired);
        }
        if request.inputs.is_empty()
            || request.inputs.len() > self.max_inputs as usize
            || request.outputs.len() > self.max_outputs as usize
        {
            return Err(Rejection::Capacity);
        }
        if request.fee_limit == 0 || request.fee_limit > self.max_fee {
            return Err(Rejection::InvalidFee);
        }

        // Fixed-width fields and counted rows in transaction order. Bind the
        // absolute expiry, not a tip-dependent estimate of remaining time.
        let mut body = Vec::new();
        for hash in [self.network, self.genesis, self.plan, self.account.owner, self.account.key_commitment, request.payload] {
            body.extend_from_slice(hash.as_byte_slice());
        }
        body.push(u8::from(self.account.require_both_for_spend));
        body.extend_from_slice(match request.operation {
            Operation::AuthRecover => b"AUTH_RECOVER".as_slice(),
            Operation::CryptoRecoveryActivate => b"CRYPTO_RECOVERY_ACTIVATE".as_slice(),
        });
        for value in
            [self.crypto_generation, self.account.generation, self.max_fee, request.fee_limit, request.nonce, request.expires_daa]
        {
            body.extend_from_slice(&value.to_be_bytes());
        }
        for count in [self.max_inputs, self.max_outputs, request.inputs.len() as u32, request.outputs.len() as u32] {
            body.extend_from_slice(&count.to_be_bytes());
        }
        let mut seen = BTreeSet::new();
        let mut spent = 0u64;
        for input in request.inputs {
            if !input.unencumbered || input.owner != self.account.owner || input.amount == 0 {
                return Err(Rejection::InvalidInput);
            }
            if !seen.insert((input.txid, input.index)) {
                return Err(Rejection::DuplicateInput);
            }
            spent = spent.checked_add(input.amount).ok_or(Rejection::AmountOverflow)?;
            body.extend_from_slice(input.txid.as_byte_slice());
            body.extend_from_slice(&input.index.to_be_bytes());
            body.extend_from_slice(&input.sequence.to_be_bytes());
            body.extend_from_slice(input.owner.as_byte_slice());
            body.extend_from_slice(&input.amount.to_be_bytes());
        }
        let mut change = 0u64;
        for output in request.outputs {
            if output.owner != self.account.owner || output.amount == 0 {
                return Err(Rejection::InvalidChange);
            }
            change = change.checked_add(output.amount).ok_or(Rejection::AmountOverflow)?;
            body.extend_from_slice(output.owner.as_byte_slice());
            body.extend_from_slice(&output.amount.to_be_bytes());
        }
        let fee = spent.checked_sub(change).filter(|&n| n > 0 && n <= request.fee_limit).ok_or(Rejection::InvalidFee)?;
        body.extend_from_slice(&fee.to_be_bytes());
        Ok((blake2b_512_keyed(DOMAIN, &body), fee))
    }
}

#[cfg(test)]
mod tests;
