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

/// V1 isolated P2 only. This deterministic reference identifies a local
/// receipt. Anyone can compute it, so it is not proof of provider delivery.
pub fn isolated_receipt_reference(key: Hash64) -> Hash64 {
    let mut hash = blake2b_simd::Params::new().hash_length(64).to_state();
    hash.update(b"MISAKA/market/isolated-receipt/v1").update(key.as_byte_slice());
    Hash64::from_bytes(*hash.finalize().as_array())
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
        hash.update(b"MISAKA/market/external/request/v1").update(&borsh::to_vec(self)?);
        Ok(Hash64::from_bytes(*hash.finalize().as_array()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Prefix {
    pub block: Hash64,
    pub root: Hash64,
}

/// All quantities refer to the same asset, publication and owner. The latest
/// figure is gross. Debits since the checkpoint must not be masked by new
/// provisional credits. Holds exclude this request's own reservation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Funds {
    pub settled: u128,
    pub latest: u128,
    pub debits: u128,
    pub other_reservations: u128,
    pub holds: u128,
}

impl Funds {
    pub fn available(self) -> u128 {
        self.latest.min(self.settled.saturating_sub(self.debits)).saturating_sub(self.other_reservations).saturating_sub(self.holds)
    }
}

/// Produced under the consumer's publication guard after opening both the
/// source and signed lock in the protected prefix and checking latest holds.
#[derive(Debug, Clone, Copy)]
pub struct ProtectedLock {
    pub prefix: Prefix,
    pub request: Request,
    pub funds: Funds,
    pub mature: bool,
    pub court_released: bool,
}

impl ProtectedLock {
    pub fn permits(&self, request: &Request) -> bool {
        self.prefix.block != Hash64::default()
            && self.prefix.root != Hash64::default()
            && request.id().is_ok()
            && self.request == *request
            && self.mature
            && self.court_released
            && self.funds.available() >= request.amount
    }
}

/// Additive POSITION response extension. Absence is the old protocol, never
/// evidence of settlement. Atom fields use decimal strings on all transports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositionSettlement {
    pub profile: Hash64,
    pub safe: Option<PrefixView>,
    pub settled: Option<PrefixView>,
    pub settled_atoms: Option<String>,
    pub external_atoms: String,
    pub status: PositionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefixView {
    pub block: Hash64,
    pub root: Hash64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PositionStatus {
    Pending,
    Provisional,
    Settled,
    SafetyStop,
}

impl PositionSettlement {
    /// Validate the current native POSITION report, without treating it as
    /// authorization to spend. This version projects one confirmed prefix
    /// for both safe and settled. There is no external POSITION redemption
    /// contract, and no proof of intervening debits or holds on this wire.
    pub fn validate_position_v1(&self, latest: PrefixView, balance: u128) -> Result<(), &'static str> {
        let empty = Hash64::default();
        if self.profile == empty || latest.block == empty || latest.root == empty
            || self.safe.is_some_and(|p| p.block == empty || p.root == empty)
        {
            return Err("missing POSITION profile or publication identity");
        }
        if self.external_atoms != "0" {
            return Err("POSITION redemption unavailable under this protocol");
        }
        let amount = self.settled_atoms.as_deref().map(|text| {
            if text.is_empty() || text.len() > 39 || !text.bytes().all(|b| b.is_ascii_digit())
                || (text.len() > 1 && text.starts_with('0'))
            {
                return Err("noncanonical settled POSITION amount");
            }
            text.parse::<u128>().map_err(|_| "settled POSITION amount overflow")
        }).transpose()?;
        let ok = match self.status {
            PositionStatus::SafetyStop => self.safe.is_none() && self.settled.is_none() && amount.is_none(),
            PositionStatus::Pending => self.settled.is_none() && amount.is_none()
                && self.safe.is_none_or(|p| p.block != latest.block),
            PositionStatus::Provisional => self.safe == self.settled
                && self.settled.is_some_and(|p| p.block != latest.block) && amount.is_some(),
            PositionStatus::Settled => self.safe == Some(latest) && self.settled == Some(latest) && amount == Some(balance),
        };
        ok.then_some(()).ok_or("inconsistent POSITION status, prefix or balance")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_requires_matching_prefix_status_and_canonical_atoms() {
        let h = Hash64::from_u64_word;
        let latest = PrefixView { block: h(1), root: h(2) };
        let old = PrefixView { block: h(3), root: h(4) };
        let mut report = PositionSettlement {
            profile: h(5),
            safe: Some(latest),
            settled: Some(latest),
            settled_atoms: Some("9".into()),
            external_atoms: "0".into(),
            status: PositionStatus::Settled,
        };
        assert!(report.validate_position_v1(latest, 9).is_ok());
        assert!(report.validate_position_v1(latest, 8).is_err());
        report.safe = Some(PrefixView { root: old.root, ..latest });
        assert!(report.validate_position_v1(latest, 9).is_err());
        report.status = PositionStatus::Provisional;
        report.settled = Some(old);
        assert!(report.validate_position_v1(latest, 9).is_err());
        report.safe = Some(old);
        // A debit after the prefix may leave less in the current wallet.
        assert!(report.validate_position_v1(latest, 3).is_ok());
        for invalid in ["09", "+9", "", "340282366920938463463374607431768211456"] {
            report.settled_atoms = Some(invalid.into());
            assert!(report.validate_position_v1(latest, 3).is_err());
        }
        report.status = PositionStatus::Pending;
        report.settled_atoms = None;
        assert!(report.validate_position_v1(latest, 3).is_err());
        report.settled = None;
        assert!(report.validate_position_v1(latest, 3).is_ok());
        report.status = PositionStatus::SafetyStop;
        assert!(report.validate_position_v1(latest, 3).is_err());
        report.safe = None;
        assert!(report.validate_position_v1(latest, 3).is_ok());
    }

    #[test]
    fn provisional_recredit_cannot_fund_external_spend() {
        let funds = Funds { settled: 100, latest: 500, debits: 70, other_reservations: 17, holds: 8 };
        assert_eq!(funds.available(), 5);
        assert_eq!(Funds { holds: u128::MAX, ..funds }.available(), 0);
        assert_eq!(Funds { latest: 9, ..funds }.available(), 0);
        assert_eq!(Funds { debits: 100, ..funds }.available(), 0);
    }
}

pub const LOCK_TAG: &[u8; 8] = b"MXLOCK01";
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
pub struct LockPolicy {
    pub network: Hash64,
    pub genesis: Hash64,
    pub tx_profile: Hash64,
    pub activation_daa: u64,
    pub service: Hash64,
    pub asset: Hash64,
    pub destination: Hash64,
    pub escrow: Hash64,
    pub max_amount: u64,
    pub max_pending: u32,
    pub max_rows: u32,
    pub max_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct LockRow {
    pub request: Request,
    pub source_tx: Hash64,
    pub intent_tx: Hash64,
    pub block: Hash64,
    pub daa: u64,
}

impl LockPolicy {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/market/external/policy/v1", self)
    }
    pub fn profile_id(&self) -> Hash64 {
        digest(b"MISAKA/market/external/profile/v1", &(self.tx_profile, self.id()))
    }
    pub fn valid(&self) -> bool {
        let ids = [self.network, self.genesis, self.tx_profile, self.service, self.asset, self.destination, self.escrow];
        ids.iter().enumerate().all(|(i, id)| *id != Hash64::default() && !ids[..i].contains(id))
            && (1..u64::MAX).contains(&self.activation_daa)
            && (1..=crate::constants::MAX_SOMPI).contains(&self.max_amount)
            && self.max_pending > 0 && self.max_pending <= self.max_rows
            // The summary plus one primary row and two indexes per hold.
            && self.max_bytes >= 640 + u64::from(self.max_rows) * 1280
    }
    pub fn escrow_script(&self) -> crate::tx::ScriptPublicKey {
        crate::mldsa87_primitives::p2pkh_mldsa87_spk(&self.escrow.as_bytes())
    }
    pub fn matches(&self, req: &Request) -> bool {
        self.valid()
            && req.id().is_ok()
            && req.policy == self.id()
            && req.owner != self.escrow
            && req.network == self.network
            && req.genesis == self.genesis
            && req.asset == self.asset
            && req.destination == self.destination
            && req.amount <= u128::from(self.max_amount)
    }
    pub(crate) fn lock_shape(raw: &crate::tx::Transaction) -> std::io::Result<Request> {
        use std::io::ErrorKind::InvalidInput;
        if raw.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || raw.payload.len() != LOCK_LEN
            || !raw.payload.starts_with(LOCK_TAG)
            || raw.inputs.len() != 2
            || raw.inputs[0].previous_outpoint == raw.inputs[1].previous_outpoint
            || !(1..=2).contains(&raw.outputs.len())
        {
            return Err(InvalidInput.into());
        }
        borsh::from_slice(&raw.payload[LOCK_TAG.len()..])
    }

    /// Structural inspection only. Never use the unsigned result for admission.
    pub fn inspect(&self, tx: &impl crate::tx::VerifiableTransaction) -> std::io::Result<Request> {
        use std::io::ErrorKind::InvalidInput;
        let raw = tx.tx();
        let req = Self::lock_shape(raw)?;
        let source = tx.utxo(0).ok_or(InvalidInput)?;
        let fee = tx.utxo(1).ok_or(InvalidInput)?;
        if !self.matches(&req)
            || req.source != Request::source_id(&raw.inputs[0].previous_outpoint)
            || crate::mldsa87_primitives::p2pkh_mldsa87_payload(&source.script_public_key) != Some(req.owner)
            || fee.script_public_key != source.script_public_key
            || fee.amount == 0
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

#[cfg(test)]
#[path = "market_external_v1/tests.rs"]
mod lock_tests;
