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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisional_recredit_cannot_fund_external_spend() {
        let funds = Funds { settled: 100, latest: 500, debits: 70, other_reservations: 17, holds: 8 };
        assert_eq!(funds.available(), 5);
        assert_eq!(Funds { holds: u128::MAX, ..funds }.available(), 0);
        assert_eq!(Funds { latest: 9, ..funds }.available(), 0);
        assert_eq!(Funds { debits: 100, ..funds }.available(), 0);
    }
}
