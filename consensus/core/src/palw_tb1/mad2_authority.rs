//! Isolated MODEL_ADMISSION role assignment. Genesis commits the policy and
//! ordered dedicated keys before the network domain exists. Enrollment binds
//! that assignment to the running chain and the first accepting block.
use super::bootstrap::Tb1BootstrapPlan;
use crate::{Hash64, block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::collections::BTreeSet;

pub const TAG: &[u8; 8] = b"MAD2AU01";
const KEY_BYTES: usize = crate::palw_tb1::panel_reply_carrier::PANEL_REPLY_KEY_BYTES;

pub fn assignment_digest(payload: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/private/MAD2/assignment/v1").chain_update(payload).finalize().into())
}

pub fn assignment_terms(
    policy: Hash64,
    version: u64,
    epoch: u64,
    f: u32,
    keys: &[MLDSA87VerificationKey],
) -> Result<Vec<u8>, &'static str> {
    if f == 0 || (f as usize).checked_mul(3).and_then(|v| v.checked_add(1)) != Some(keys.len()) {
        return Err("invalid MAD2 roster");
    }
    let mut payload = Vec::new();
    payload.extend_from_slice(policy.as_byte_slice());
    payload.extend_from_slice(&version.to_be_bytes());
    payload.extend_from_slice(&epoch.to_be_bytes());
    payload.extend_from_slice(&f.to_be_bytes());
    let mut seen = BTreeSet::new();
    for key in keys {
        if !seen.insert(key.as_slice()) {
            return Err("duplicate MAD2 key");
        }
        payload.extend_from_slice(key.as_slice());
    }
    Ok(payload)
}

pub fn enrollment_payload(plan: &Tb1BootstrapPlan, terms: &[u8]) -> Result<Vec<u8>, &'static str> {
    if plan.isolation != assignment_digest(terms) {
        return Err("MAD2 assignment differs from bootstrap plan");
    }
    let mut payload = TAG.to_vec();
    borsh::BorshSerialize::serialize(plan, &mut payload).map_err(|_| "MAD2 bootstrap plan encoding")?;
    payload.extend_from_slice(terms);
    Ok(payload)
}

pub fn roster_marker<'a>(network: [u8; 64], epoch: u64, f: u32, keys: impl IntoIterator<Item = &'a [u8]>) -> [u8; 64] {
    let mut h = Sha3_512::new()
        .chain_update(b"MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1")
        .chain_update(network)
        .chain_update(epoch.to_be_bytes())
        .chain_update(f.to_be_bytes());
    for key in keys {
        h.update(key);
    }
    h.finalize().into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct AdmissionAuthorityReceipt {
    pub block: Hash64,
    pub marker: [u8; 64],
    pub policy: Hash64,
    pub version: u64,
}

impl AdmissionAuthorityReceipt {
    pub fn from_candidate(block: &Block, plan_id: Hash64, network: [u8; 64], marker: [u8; 64]) -> Option<Self> {
        let (expected, policy, version) = assigned_enrollment(&block.transactions, plan_id, network)?;
        (expected == marker).then_some(Self { block: block.hash(), marker, policy, version })
    }
}

pub fn assigned_enrollment(txs: &[Transaction], plan_id: Hash64, network: [u8; 64]) -> Option<([u8; 64], Hash64, u64)> {
    let mut carriers = txs.iter().filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG));
    let payload = &carriers.next()?.payload;
    if carriers.next().is_some() {
        return None;
    }
    assigned_payload(payload, plan_id, network)
}

/// Verify the same plan and ordered assignment before an operator funds enrollment.
pub fn assigned_payload(payload: &[u8], plan_id: Hash64, network: [u8; 64]) -> Option<([u8; 64], Hash64, u64)> {
    let mut terms = payload.strip_prefix(TAG)?;
    let plan: Tb1BootstrapPlan = borsh::BorshDeserialize::deserialize(&mut terms).ok()?;
    if plan.id() != plan_id || plan.isolation != assignment_digest(terms) {
        return None;
    }
    let (policy, tail) = terms.split_first_chunk()?;
    let (version, tail) = tail.split_first_chunk()?;
    let (epoch, tail) = tail.split_first_chunk()?;
    let (f, keys) = tail.split_first_chunk()?;
    let f = u32::from_be_bytes(*f);
    let rows = keys.chunks_exact(KEY_BYTES);
    if f == 0
        || !rows.remainder().is_empty()
        || (f as usize).checked_mul(3)?.checked_add(1)? != rows.len()
        || rows.clone().collect::<BTreeSet<_>>().len() != rows.len()
    {
        return None;
    }
    Some((roster_marker(network, u64::from_be_bytes(*epoch), f, rows), Hash64::from_bytes(*policy), u64::from_be_bytes(*version)))
}
