//! Authenticated deterministic-carrier contract. This validator is not a PoW
//! exemption: the native header/body lane must consume its CheckedPermit before
//! that lane can be enabled. No existing header algorithm calls it yet.
use super::{ConsensusTimeMs, FastFinalProfileV1};
use crate::{Hash64, palw_tb1::stage_capacity::Resources};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

pub const SIGNATURE_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/deterministic-carrier/signature/v1";
pub const SLOT_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum CarrierPurposeV1 {
    Control,
    Exec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum PriorFundingV1 {
    ExistingBondBudget,
    CertifiedWorkCredit,
}

/// Consensus-owned opening of a previously accepted permit allocation.
/// Implementations of PriorPermitSource must resolve this at the selected
/// anchor and must not source it from the payload currently being checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriorAllocationV1 {
    pub profile: Hash64,
    pub policy: Hash64,
    pub authority: Hash64,
    pub selected_anchor: Hash64,
    pub owner_key_commitment: Hash64,
    pub global_slot: u64,
    pub purpose: CarrierPurposeV1,
    pub funding_kind: PriorFundingV1,
    pub funding_reservation: Hash64,
    pub fee_sompi: u64,
    pub resources: Resources,
    pub max_wire_bytes: u64,
    pub lifetime_slots: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct DeterministicCarrierPermitV1 {
    pub version: u16,
    pub profile: Hash64,
    pub authority: Hash64,
    pub selected_anchor: Hash64,
    pub global_slot: u64,
    pub purpose: CarrierPurposeV1,
    pub funding_reservation: Hash64,
    pub fee_sompi: u64,
    pub payload_commitment: Hash64,
}

impl DeterministicCarrierPermitV1 {
    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/FastFinal600/deterministic-carrier/permit/v1")
                .chain_update(borsh::to_vec(self).expect("fixed carrier permit"))
                .finalize()
                .into(),
        )
    }

    /// The global slot has one key across owners and purposes. Changing an
    /// authority, purpose, payload, fee, nonce or signature cannot create a
    /// second right in the same slot. The profile commits the network.
    pub fn spend_key(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/FastFinal600/deterministic-carrier/spend/v1")
                .chain_update(self.profile.as_byte_slice())
                .chain_update(self.global_slot.to_le_bytes())
                .finalize()
                .into(),
        )
    }
}

pub fn owner_key_commitment(key: &[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN]) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(b"MISAKA/PALW/FastFinal600/deterministic-carrier/owner/v1").chain_update(key).finalize().into(),
    )
}

/// All reads use the same selected-parent snapshot, including the spent index.
/// Admission commits the returned spend and budget debit atomically with the
/// normal native state delta; reorg undo never rewinds the signer journal.
pub trait PriorPermitSource {
    fn allocation(&self, authority: Hash64) -> Result<Option<PriorAllocationV1>, &'static str>;
    fn selected_ancestor(&self, prior: Hash64, parent: Hash64) -> Result<bool, &'static str>;
    fn spent(&self, spend_key: Hash64) -> Result<bool, &'static str>;
    fn closed_slot(&self) -> Result<Option<u64>, &'static str>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckedPermit {
    permit: DeterministicCarrierPermitV1,
    resources: Resources,
    wire_bytes: u64,
}

impl CheckedPermit {
    pub fn permit(&self) -> &DeterministicCarrierPermitV1 {
        &self.permit
    }
    pub fn spend_key(&self) -> Hash64 {
        self.permit.spend_key()
    }
    pub fn resources(&self) -> Resources {
        self.resources
    }
    pub fn wire_bytes(&self) -> u64 {
        self.wire_bytes
    }
}

/// Verify exact scope and the ML-DSA-87 signature after the native meter has
/// measured the complete signed payload. Header-only relay is not authorized by
/// this function; it still needs a bounded prior-authority header admission.
#[allow(clippy::too_many_arguments)]
pub fn verify(
    profile: &FastFinalProfileV1,
    accepted_daa: u64,
    parent: Hash64,
    clock: ConsensusTimeMs,
    permit: DeterministicCarrierPermitV1,
    key: &[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
    signature: &[u8; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
    actual_payload: Hash64,
    actual_purpose: CarrierPurposeV1,
    actual_resources: Resources,
    actual_wire_bytes: u64,
    source: &impl PriorPermitSource,
) -> Result<CheckedPermit, &'static str> {
    use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
    profile.validate()?;
    if !profile.active_at(accepted_daa)
        || permit.version != 1
        || permit.profile != profile.id()
        || permit.payload_commitment != actual_payload
        || actual_payload == Hash64::default()
        || permit.purpose != actual_purpose
        || permit.fee_sompi == 0
        || actual_wire_bytes == 0
    {
        return Err("deterministic carrier differs from active signed payload scope");
    }
    let allocation = source.allocation(permit.authority)?.ok_or("no accepted prior carrier allocation")?;
    if allocation.profile != permit.profile
        || allocation.policy != profile.carrier_policy
        || allocation.authority != permit.authority
        || allocation.selected_anchor != permit.selected_anchor
        || allocation.global_slot != permit.global_slot
        || allocation.purpose != permit.purpose
        || allocation.funding_reservation != permit.funding_reservation
        || allocation.fee_sompi != permit.fee_sompi
        || allocation.owner_key_commitment != owner_key_commitment(key)
        || [allocation.authority, allocation.selected_anchor, allocation.funding_reservation].contains(&Hash64::default())
        || allocation.lifetime_slots == 0
        || allocation.max_wire_bytes == 0
        || actual_wire_bytes > allocation.max_wire_bytes
        || allocation.resources.subtract(actual_resources).is_none()
        || (permit.purpose == CarrierPurposeV1::Control && allocation.funding_kind != PriorFundingV1::ExistingBondBudget)
    {
        return Err("carrier authority, fee, purpose or capacity differs from prior reservation");
    }
    let slot = clock.0.checked_sub(profile.origin_ms).ok_or("carrier clock precedes origin")? / SLOT_MS;
    if permit.global_slot > slot
        || slot - permit.global_slot > allocation.lifetime_slots
        || source.closed_slot()?.is_some_and(|closed| permit.global_slot <= closed)
        || !source.selected_ancestor(permit.selected_anchor, parent)?
        || source.spent(permit.spend_key())?
    {
        return Err("carrier permit is future, expired, closed, off-branch or consumed");
    }
    misaka_pq_auth::ml87::verify_portable(
        &MLDSA87VerificationKey::new(*key),
        permit.id().as_byte_slice(),
        SIGNATURE_DOMAIN,
        &MLDSA87Signature::new(*signature),
    )
    .map_err(|_| "invalid ML-DSA-87 deterministic carrier signature")?;
    Ok(CheckedPermit { permit, resources: actual_resources, wire_bytes: actual_wire_bytes })
}

#[cfg(test)]
mod global_slot_tests {
    use super::*;

    #[test]
    fn all_carrier_authorities_and_purposes_compete_for_one_global_slot() {
        let base = DeterministicCarrierPermitV1 {
            version: 1,
            profile: Hash64::from_u64_word(1),
            authority: Hash64::from_u64_word(2),
            selected_anchor: Hash64::from_u64_word(3),
            global_slot: 17,
            purpose: CarrierPurposeV1::Control,
            funding_reservation: Hash64::from_u64_word(4),
            fee_sompi: 1,
            payload_commitment: Hash64::from_u64_word(5),
        };
        let alternate = DeterministicCarrierPermitV1 {
            authority: Hash64::from_u64_word(6),
            selected_anchor: Hash64::from_u64_word(7),
            purpose: CarrierPurposeV1::Exec,
            funding_reservation: Hash64::from_u64_word(8),
            fee_sompi: 2,
            payload_commitment: Hash64::from_u64_word(9),
            ..base
        };
        assert_ne!(base.id(), alternate.id());
        assert_eq!(base.spend_key(), alternate.spend_key());
        let spent = std::collections::BTreeSet::from([base.spend_key()]);
        assert!(spent.contains(&alternate.spend_key()));
        assert!(!spent.contains(&DeterministicCarrierPermitV1 { global_slot: 18, ..base }.spend_key()));
        assert_ne!(base.spend_key(), DeterministicCarrierPermitV1 { profile: Hash64::from_u64_word(10), ..base }.spend_key());
    }
}
