//! Authenticated common Panel enrollment. Operator identity and known control
//! links are signed; this does not prove the absence of undisclosed collusion.
use super::{digest, invalid};
use crate::{
    Hash64,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_state_v2::{PALW_MAX_CAPABLE_CLASSES, PalwBondKeyV2, palw_operator_id_v2},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const TAG: &[u8; 8] = b"MNROPR02";
pub const OPERATOR_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/operator-consent/v2";
pub const BOND_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/operator-bond-consent/v2";
/// One fixed native rule: authenticated operator/Bond/keys and monotonically
/// retained declared control and Job-owner relations at the frozen parent.
pub fn boundary_policy_id() -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/operator-boundary/v2", &())
}
/// An existing Bond capability has this same finite model bound. No deployment
/// participant, money or history limit is selected by this wire bound.
pub const MAX_PAYLOAD_BYTES: usize = 8
    + 2
    + 64 * 7
    + 8 * 2
    + 68
    + 2 * MLDSA87_PUBKEY_LEN
    + 4
    + PALW_MAX_CAPABLE_CLASSES * 64 * 3
    + 1
    + 8 * 4
    + 1
    + 2 * MLDSA87_SIGNATURE_LEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalOperatorAbilityV1 {
    pub model: Hash64,
    pub execution_rule: Hash64,
    pub ability_commitment: Hash64,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalOperatorRegistrationV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub review_policy: Hash64,
    pub source_parent: Hash64,
    pub previous: Hash64,
    pub generation: u64,
    pub effective_from_daa: u64,
    pub operator_pubkey: [u8; MLDSA87_PUBKEY_LEN],
    pub operator_id: Hash64,
    pub bond: PalwBondKeyV2,
    pub worker_key: [u8; MLDSA87_PUBKEY_LEN],
    pub control_group: Hash64,
    pub abilities: Vec<MinimalOperatorAbilityV1>,
    pub role_mask: u8,
    pub liability_sompi: [u64; 2],
    pub fee_cap_sompi: [u64; 2],
    pub active: bool,
}
impl MinimalOperatorRegistrationV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 2
            || [
                self.network,
                self.profile,
                self.review_policy,
                self.source_parent,
                self.operator_id,
                self.control_group,
                self.bond.0.transaction_id,
            ]
            .contains(&Hash64::default())
            || self.operator_pubkey == [0; MLDSA87_PUBKEY_LEN]
            || self.worker_key == [0; MLDSA87_PUBKEY_LEN]
            || palw_operator_id_v2(&self.operator_pubkey) != self.operator_id
            || self.generation == 0
            || (self.generation == 1) != (self.previous == Hash64::default())
            || self.effective_from_daa == u64::MAX
            || self.role_mask != 3
            || self.abilities.len() > PALW_MAX_CAPABLE_CLASSES
            || self.active && self.abilities.is_empty()
            || self.liability_sompi.contains(&0)
            || self.fee_cap_sompi.contains(&0)
            || self.abilities.iter().any(|a| [a.model, a.execution_rule, a.ability_commitment].contains(&Hash64::default()))
            || self.abilities.windows(2).any(|w| w[0].model >= w[1].model)
        {
            return Err(invalid("invalid signed common Panel operator registration"));
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/operator-registration/v2", self)
    }
    pub fn message(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut message = TAG.to_vec();
        message.extend(borsh::to_vec(self)?);
        if message.len().checked_add(2 * MLDSA87_SIGNATURE_LEN).is_none_or(|n| n > MAX_PAYLOAD_BYTES) {
            return Err(invalid("operator registration exceeds bounded carrier"));
        }
        Ok(message)
    }
    pub fn encode(
        &self,
        operator_signature: &[u8; MLDSA87_SIGNATURE_LEN],
        bond_signature: &[u8; MLDSA87_SIGNATURE_LEN],
    ) -> io::Result<Vec<u8>> {
        let mut payload = self.message()?;
        payload.extend_from_slice(operator_signature);
        payload.extend_from_slice(bond_signature);
        Ok(payload)
    }
}

pub fn decode(payload: &[u8]) -> io::Result<MinimalOperatorRegistrationV1> {
    let signed_len = payload
        .len()
        .checked_sub(2 * MLDSA87_SIGNATURE_LEN)
        .filter(|n| *n > TAG.len())
        .ok_or_else(|| invalid("short operator registration signatures"))?;
    if payload.len() > MAX_PAYLOAD_BYTES || !payload.starts_with(TAG) {
        return Err(invalid("unknown or oversized operator registration carrier"));
    }
    let body: MinimalOperatorRegistrationV1 = borsh::from_slice(&payload[TAG.len()..signed_len])?;
    body.validate()?;
    if body.message()?.as_slice() != &payload[..signed_len] {
        return Err(invalid("noncanonical operator registration"));
    }
    Ok(body)
}

/// The caller must authenticate `bond_key` through the existing native Bond.
/// Keeping the two domains distinct prevents either consent being substituted.
pub fn verify(payload: &[u8], bond_key: &[u8; MLDSA87_PUBKEY_LEN]) -> io::Result<MinimalOperatorRegistrationV1> {
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
    let body = decode(payload)?;
    let split = payload.len() - 2 * MLDSA87_SIGNATURE_LEN;
    for (i, key, domain) in [(0, body.operator_pubkey, OPERATOR_DOMAIN), (1, *bond_key, BOND_DOMAIN)] {
        let signature: &[u8; MLDSA87_SIGNATURE_LEN] = payload
            [split + i * MLDSA87_SIGNATURE_LEN..split + (i + 1) * MLDSA87_SIGNATURE_LEN]
            .try_into()
            .map_err(|_| invalid("invalid operator signature frame"))?;
        if !crate::palw_tb1::signatures::verify(&MLDSA87VerificationKey::new(key), signature, &payload[..split], domain) {
            return Err(invalid("operator本人 or native Bond consent signature mismatch"));
        }
    }
    Ok(body)
}

crate::palw_native_resource_v1::native_struct!(MinimalOperatorAbilityV1;model,execution_rule,ability_commitment);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalOperatorAbilityV1;Hash64,Hash64,Hash64);
crate::palw_native_resource_v1::native_struct!(MinimalOperatorRegistrationV1;version,network,profile,review_policy,source_parent,previous,generation,
    effective_from_daa,operator_pubkey,operator_id,bond,worker_key,control_group,abilities,role_mask,liability_sompi,fee_cap_sompi,active);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalOperatorRegistrationV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,u64,u64,
    [u8;MLDSA87_PUBKEY_LEN],Hash64,PalwBondKeyV2,[u8;MLDSA87_PUBKEY_LEN],Hash64,Vec<MinimalOperatorAbilityV1>,u8,[u64;2],[u64;2],bool);

#[cfg(test)]
mod tests;
