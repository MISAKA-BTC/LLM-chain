//! RFC 0015/0019. An external request names one indivisible reservation.
//! A carrier, transport, execution alias or relayer is never part of its ID.
use crate::Hash64;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Request {
    pub network: Hash64,
    pub genesis: Hash64,
    pub owner: Hash64,
    pub asset: Hash64,
    pub amount: u128,
    pub destination: Hash64,
    pub nonce: u64,
    /// Canonical outpoint or distinct native reservation, shared by all aliases.
    pub source: Hash64,
    /// Includes service and policy version.
    pub policy: Hash64,
}

impl Request {
    pub fn id(&self) -> std::io::Result<Hash64> {
        if self.amount == 0
            || [self.network, self.genesis, self.owner, self.asset, self.destination, self.source, self.policy]
                .contains(&Hash64::default())
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut hash = blake2b_simd::Params::new().hash_length(64).to_state();
        hash.update(b"MISAKA/market/external/request/v2").update(&borsh::to_vec(self)?);
        Ok(Hash64::from_bytes(*hash.finalize().as_array()))
    }
}

pub use crate::market_external_v1::Prefix;
use crate::tx::{TransactionOutpoint, VerifiableTransaction};
use std::io::{self, ErrorKind::InvalidInput};
pub const LOCK_TAG: &[u8; 8] = b"MXLOCK02";
pub const LOCK_LEN: usize = 480;

fn digest(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    let mut hash = blake2b_simd::Params::new().hash_length(64).to_state();
    hash.update(domain).update(&borsh::to_vec(value).expect("fixed-size market identifiers"));
    Hash64::from_bytes(*hash.finalize().as_array())
}

impl Request {
    pub fn source_id(outpoint: &crate::tx::TransactionOutpoint) -> Hash64 {
        digest(b"MISAKA/market/external/source/v1", &(outpoint.transaction_id, outpoint.index))
    }
    pub fn payload(&self) -> std::io::Result<Vec<u8>> {
        self.id()?;
        if self.amount > u128::from(crate::constants::MAX_SOMPI) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut bytes = LOCK_TAG.to_vec();
        BorshSerialize::serialize(self, &mut bytes)?;
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PayoutPolicy {
    pub network: Hash64,
    pub genesis: Hash64,
    pub tx_profile: Hash64,
    pub activation_daa: u64,
    pub service: Hash64,
    pub asset: Hash64,
    pub destination: Hash64,
    pub escrow: Hash64,
    pub owner: Hash64,
    pub max_amount: u64,
    pub max_lock_fee: u64,
    pub max_payout_fee: u64,
    pub max_pending: u32,
    pub max_rows: u32,
    pub max_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct LockRow {
    pub request: Request,
    pub source_tx: Hash64,
    pub source_index: u32,
    pub fee_tx: Hash64,
    pub fee_index: u32,
    pub fee: u64,
    pub paid: Option<Payment>,
    pub intent_tx: Hash64,
    pub block: Hash64,
    pub daa: u64,
}

impl PayoutPolicy {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/market/external/policy/v2", self)
    }
    pub fn profile_id(&self) -> Hash64 {
        digest(b"MISAKA/market/external/profile/v2", &(self.tx_profile, self.id()))
    }
    pub fn valid(&self) -> bool {
        let ids = [self.network, self.genesis, self.tx_profile, self.service, self.asset, self.destination, self.escrow, self.owner];
        ids.iter().enumerate().all(|(i, id)| *id != Hash64::default() && !ids[..i].contains(id))
            && (1..u64::MAX).contains(&self.activation_daa)
            && (1..=crate::constants::MAX_SOMPI).contains(&self.max_amount)
            && self.max_pending > 0 && self.max_pending <= self.max_rows
            && (1..=crate::constants::MAX_SOMPI).contains(&self.max_lock_fee)
            && (1..=crate::constants::MAX_SOMPI).contains(&self.max_payout_fee)
            // Reserve the largest paid row plus source, nonce and escrow indexes.
            && self.max_bytes >= 768 + u64::from(self.max_rows) * 2048
    }
    pub fn escrow_script(&self) -> crate::tx::ScriptPublicKey {
        crate::mldsa87_primitives::p2pkh_mldsa87_spk(&self.escrow.as_bytes())
    }
    pub fn matches(&self, req: &Request) -> bool {
        self.valid()
            && req.id().is_ok()
            && req.policy == self.id()
            && req.owner == self.owner
            && req.network == self.network
            && req.genesis == self.genesis
            && req.asset == self.asset
            && req.destination == self.destination
            && req.amount <= u128::from(self.max_amount)
    }
    // Shared with AUTH_LIMITS before any UTXO lookup. Neither shape
    // check verifies the policy, funding, selected prefix or signature.
    pub(crate) fn lock_shape(raw: &crate::tx::Transaction) -> io::Result<Request> {
        if raw.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || raw.payload.len() != LOCK_LEN
            || !raw.payload.starts_with(LOCK_TAG)
            || raw.inputs.len() != 2
            || raw.inputs[0].previous_outpoint == raw.inputs[1].previous_outpoint
            || !(1..=2).contains(&raw.outputs.len())
        {
            return Err(InvalidInput.into());
        }
        let req: Request = borsh::from_slice(&raw.payload[LOCK_TAG.len()..])?;
        if req.source != Request::source_id(&raw.inputs[0].previous_outpoint)
            || req.amount != u128::from(raw.outputs[0].value)
        {
            return Err(InvalidInput.into());
        }
        req.id()?;
        Ok(req)
    }

    /// Structural inspection only. Never use the unsigned result for admission.
    pub fn inspect(&self, tx: &impl crate::tx::VerifiableTransaction) -> std::io::Result<Request> {
        let raw = tx.tx();
        let req = Self::lock_shape(raw)?;
        let source = tx.utxo(0).ok_or(InvalidInput)?;
        let fee = tx.utxo(1).ok_or(InvalidInput)?;
        if !self.matches(&req)
            || crate::mldsa87_primitives::p2pkh_mldsa87_payload(&source.script_public_key) != Some(req.owner)
            || fee.script_public_key != source.script_public_key
            || fee.amount == 0
            || fee.amount.saturating_sub(raw.outputs.get(1).map_or(0, |c| c.value)) > self.max_lock_fee
            || u128::from(source.amount) != req.amount
            || raw.outputs[0].value != source.amount
            || raw.outputs[0].script_public_key != self.escrow_script()
            || raw
                .outputs
                .get(1)
                .is_some_and(|c| c.script_public_key != source.script_public_key || c.value == 0 || c.value >= fee.amount)
        {
            return Err(InvalidInput.into());
        }
        Ok(req)
    }
    pub fn open(&self, tx: &impl crate::tx::VerifiableTransaction) -> std::io::Result<Request> {
        let request = self.inspect(tx)?;
        for index in 0..2 {
            if crate::mldsa87_primitives::authenticated_payer_key_at(tx, index).map(|pair| pair.0) != Some(request.owner) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(request)
    }
}

pub const PAY_TAG: &[u8; 8] = b"MXPAY002";
pub const PAY_LEN: usize = 328;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Payout {
    pub policy: Hash64,
    pub request: Hash64,
    pub source: Hash64,
    pub prefix: Prefix,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Payment {
    pub tx: Hash64,
    pub block: Hash64,
    pub daa: u64,
    pub fee_tx: Hash64,
    pub fee_index: u32,
    pub prefix: Prefix,
    pub fee: u64,
}
impl Payout {
    pub fn payload(&self) -> io::Result<Vec<u8>> {
        if [self.policy, self.request, self.source, self.prefix.block, self.prefix.root].contains(&Hash64::default()) {
            return Err(InvalidInput.into());
        }
        let mut bytes = PAY_TAG.to_vec();
        BorshSerialize::serialize(self, &mut bytes)?;
        Ok(bytes)
    }
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let pay: Self = borsh::from_slice(bytes.strip_prefix(PAY_TAG).ok_or(InvalidInput)?)?;
        pay.payload()?;
        Ok(pay)
    }
}
impl PayoutPolicy {
    pub(crate) fn payout_shape(raw: &crate::tx::Transaction) -> io::Result<Payout> {
        if raw.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || raw.payload.len() != PAY_LEN
            || raw.inputs.len() != 2
            || !(1..=2).contains(&raw.outputs.len())
            || raw.inputs[0].previous_outpoint.index != 0
            || raw.inputs[0].previous_outpoint == raw.inputs[1].previous_outpoint
        {
            return Err(InvalidInput.into());
        }
        Payout::parse(&raw.payload)
    }

    pub fn inspect_payout(&self, tx: &impl VerifiableTransaction, row: &LockRow) -> io::Result<Payout> {
        let raw = tx.tx();
        let pay = Self::payout_shape(raw)?;
        if !self.matches(&row.request)
            || row.paid.is_some()
            || row.daa < self.activation_daa
            || pay.policy != self.id()
            || pay.request != row.request.id()?
            || pay.source != row.request.source
            || raw.inputs[0].previous_outpoint != TransactionOutpoint::new(row.intent_tx, 0)
            || [TransactionOutpoint::new(row.source_tx, row.source_index), TransactionOutpoint::new(row.fee_tx, row.fee_index)]
                .contains(&raw.inputs[1].previous_outpoint)
        {
            return Err(InvalidInput.into());
        }
        let locked = tx.utxo(0).ok_or(InvalidInput)?;
        let fee = tx.utxo(1).ok_or(InvalidInput)?;
        let change = raw.outputs.get(1);
        if locked.is_coinbase
            || locked.block_daa_score != row.daa
            || locked.script_public_key != self.escrow_script()
            || fee.script_public_key != locked.script_public_key
            || u128::from(locked.amount) != row.request.amount
            || raw.outputs[0].value != locked.amount
            || raw.outputs[0].script_public_key != crate::mldsa87_primitives::p2pkh_mldsa87_spk(&self.destination.as_bytes())
            || change.is_some_and(|c| c.value == 0 || c.script_public_key != fee.script_public_key)
            || !(1..=self.max_payout_fee).contains(&fee.amount.saturating_sub(change.map_or(0, |c| c.value)))
        {
            return Err(InvalidInput.into());
        }
        Ok(pay)
    }
    pub fn open_payout(&self, tx: &impl VerifiableTransaction, row: &LockRow) -> io::Result<Payout> {
        let pay = self.inspect_payout(tx, row)?;
        for i in 0..2 {
            if crate::mldsa87_primitives::authenticated_payer_key_at(tx, i).map(|pair| pair.0) != Some(self.escrow) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(pay)
    }
}
#[cfg(test)]
mod tests;
