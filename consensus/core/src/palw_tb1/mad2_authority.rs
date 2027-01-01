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
    let terms = enrolled_terms(payload, plan_id)?;
    decode_terms(terms, network)
}

pub fn enrolled_terms(payload: &[u8], plan_id: Hash64) -> Option<&[u8]> {
    committed_terms(payload.strip_prefix(TAG)?, plan_id)
}

// A direct Genesis pins the assignment alone. The fixed-width predecessor
// area after isolation is reserved zero, so it cannot confer a Holder key or
// a calendar. Historical plans still commit every byte via Tb1BootstrapPlan::id.
// Use this same opening for CLI review, template selection and funded admission.
fn committed_terms(body: &[u8], plan_id: Hash64) -> Option<&[u8]> {
    let mut terms = body;
    let plan: Tb1BootstrapPlan = borsh::BorshDeserialize::deserialize(&mut terms).ok()?;
    if plan.isolation != assignment_digest(terms) {
        return None;
    }
    if plan.isolation == plan_id {
        let end = body.len().checked_sub(terms.len())?;
        if body.get(plan.isolation.as_byte_slice().len()..end)?.iter().any(|&byte| byte != 0) {
            return None;
        }
    } else if plan.id() != plan_id {
        return None;
    }
    Some(terms)
}

pub(super) fn decode_terms(terms: &[u8], network: [u8; 64]) -> Option<([u8; 64], Hash64, u64)> {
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


/// Bond owners authorize the exact dedicated ballot key, slot, term and exposure.
/// The assignment itself is selected by the genesis plan.
#[derive(Clone)]
pub struct FundedRoster {
    pub(crate) seats: Vec<(Hash64, crate::palw_state_v2::PalwBondKeyV2)>,
    pub(crate) release_daa: u64,
    pub(crate) generation: (u64, Hash64, Hash64, u64),
    pub(crate) opening: Vec<u8>,
    pub(crate) exposure: u64,
    pub(crate) authority: AdmissionAuthorityReceipt,
}

pub const BOND_CONSENT_TAG: &[u8; 8] = b"MAD2BD01";
pub const BOND_CONSENT_DOMAIN: &[u8] = b"MISAKA/model-service-bond/consent/v1";

/// Digest signed by the native bond owner before submitting MAD2BD01.
pub fn bond_consent_message(
    profile: super::mad2_profile::ModelGovernanceProfile, network: [u8; 64], marker: [u8; 64],
    slot: u64, bond: &crate::palw_state_v2::PalwBondKeyV2,
    ballot_key: &[u8], stop_key: &[u8], resume_key: &[u8],
) -> Option<[u8; 64]> {
    if [ballot_key, stop_key, resume_key].iter().any(|key| key.len() != KEY_BYTES) { return None; }
    Some(Sha3_512::new().chain_update(BOND_CONSENT_DOMAIN).chain_update(network)
            .chain_update(profile.admission_plan.as_bytes()).chain_update(marker)
            .chain_update(slot.to_be_bytes()).chain_update(ballot_key).chain_update(stop_key).chain_update(resume_key)
            .chain_update(borsh::to_vec(bond).ok()?).chain_update(profile.service_bond_sompi.to_be_bytes())
            .chain_update(profile.service_until_exclusive.to_be_bytes()).chain_update(profile.evidence_window_daa.to_be_bytes())
            .finalize().into())
}

/// Outpoints that must be read from the candidate's funding view. Framing only;
/// funded_roster separately authenticates the slot, owner signatures and ordered role keys.
pub fn consent_outpoints(payload: &[u8]) -> Option<Vec<crate::tx::TransactionOutpoint>> {
    use borsh::BorshDeserialize;
    use crate::palw_state_v2::PalwBondKeyV2;
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
    let mut bytes = payload.strip_prefix(BOND_CONSENT_TAG)?;
    let mut bonds = Vec::new();
    while !bytes.is_empty() {
        bonds.push(PalwBondKeyV2::deserialize(&mut bytes).ok()?.0);
        bytes = bytes.get(2 * KEY_BYTES + MLDSA87Signature::len()..)?;
    }
    (!bonds.is_empty()).then_some(bonds)
}

pub fn funded_roster(
    txs: &[Transaction], profile: super::mad2_profile::ModelGovernanceProfile, network: [u8; 64],
    authority: AdmissionAuthorityReceipt, state: &crate::palw_state_v2::PalwChainStateV2, daa: u64,
    unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> Option<FundedRoster> {
    if authority.policy != profile.policy_id || daa >= profile.service_until_exclusive { return None; }
    let input = committed_terms(super::mad2_admission::carrier(txs, TAG)?, profile.admission_plan)?;
    if decode_terms(input, network)? != (authority.marker, authority.policy, authority.version) { return None; }
    fund_terms(input, txs, profile, network, authority, state, unspent)
}

pub(super) fn fund_terms(
    input: &[u8], txs: &[Transaction], profile: super::mad2_profile::ModelGovernanceProfile, network: [u8; 64],
    authority: AdmissionAuthorityReceipt, state: &crate::palw_state_v2::PalwChainStateV2,
    mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> Option<FundedRoster> {
    use borsh::BorshDeserialize;
    use crate::palw_state_v2::PalwBondKeyV2;
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
    if decode_terms(input, network)? != (authority.marker, authority.policy, authority.version) { return None; }
    let mut consent = super::mad2_admission::carrier(txs, BOND_CONSENT_TAG)?;
    let keys = input.get(64 + 8 + 8 + 4..)?.chunks_exact(KEY_BYTES);
    let count = keys.len();
    let mut safety = Vec::with_capacity(count);
    let mut resumes = Vec::with_capacity(count);
    let mut role_keys: BTreeSet<&[u8]> = keys.clone().collect();
    let mut seats = Vec::with_capacity(count);
    let mut owners = BTreeSet::new();
    for (slot, ballot_key) in keys.enumerate() {
        let bond = PalwBondKeyV2::deserialize(&mut consent).ok()?;
        let (stop_key, tail) = consent.split_at_checked(KEY_BYTES)?;
        let (resume_key, tail) = tail.split_at_checked(KEY_BYTES)?;
        consent = tail;
        if !role_keys.insert(stop_key) || !role_keys.insert(resume_key) { return None; }
        safety.push(stop_key);
        resumes.push(resume_key);
        let backing = state.bond(&bond)?;
        if txs.iter().flat_map(|tx| &tx.inputs).any(|input| input.previous_outpoint == bond.0)
            || backing.pubkey.as_slice() == ballot_key || !owners.insert(backing.operator_id)
            || state.bond_freeze_of_v1(&bond).is_some()
            || unspent(&bond.0).is_none_or(|value| value < backing.collateral) { return None; }
        let message = bond_consent_message(profile, network, authority.marker, slot as u64,
            &bond, ballot_key, stop_key, resume_key)?;
        let (signature, tail) = consent.split_first_chunk()?;
        let key = MLDSA87VerificationKey::new(backing.pubkey.as_slice().try_into().ok()?);
        misaka_pq_auth::ml87::verify(&key, &message, BOND_CONSENT_DOMAIN, &MLDSA87Signature::new(*signature)).ok()?;
        consent = tail;
        seats.push((backing.operator_id, bond));
    }
    let epoch = u64::from_be_bytes(input.get(72..80)?.try_into().ok()?);
    let faults = u32::from_be_bytes(input.get(80..84)?.try_into().ok()?);
    if super::mad2_admission::control::assignment(epoch, faults, safety)? != profile.safety_assignment
        || super::mad2_admission::control::assignment(epoch, faults, resumes)? != profile.resume_assignment
        || seats.iter().any(|(_, bond)| state.bond(bond).is_none_or(|b| role_keys.contains(b.pubkey.as_slice())))
    { return None; }
    consent.is_empty().then_some(FundedRoster { seats, authority, exposure: profile.service_bond_sompi,
        generation: (epoch, profile.safety_assignment, profile.resume_assignment, profile.service_until_exclusive),
        opening: [input, super::mad2_admission::carrier(txs, BOND_CONSENT_TAG)?].concat(),
        release_daa: profile.service_until_exclusive.checked_add(profile.evidence_window_daa)? })
}

/// Elapsed native clock since an authenticated activity observation. DNS replay
/// applies its historical leak threshold; model governance uses the age only.
pub(crate) fn silence_daa(now: u64, last: u64) -> u64 { now.saturating_sub(last) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mad2_direct_assignment_opens_only_with_reserved_zero_predecessor() {
        let keys: [_; 4] = std::array::from_fn(|i| MLDSA87VerificationKey::new([i as u8 + 1; KEY_BYTES]));
        let policy = Hash64::from_u64_word(47);
        let terms = assignment_terms(policy, 1, 1, 1, &keys).unwrap();
        let id = assignment_digest(&terms);
        let mut plan = Tb1BootstrapPlan {
            isolation: id, holder_keys: [[0; KEY_BYTES]; 4], exchange_blue: 0, complaint_blue: 0, reveal_blue: 0,
            consistent_blue: 0, ready_blue: 0, rounds: [[0; 3]; 2],
        };
        let payload = enrollment_payload(&plan, &terms).unwrap();
        let domain = [8; 64];
        let expected = (roster_marker(domain, 1, 1, keys.iter().map(|key| key.as_slice())), policy, 1);
        assert_ne!(id, plan.id());
        assert_eq!(assigned_payload(&payload, id, domain), Some(expected));
        assert_eq!(assigned_payload(&payload, plan.id(), domain), Some(expected));
        assert!(assigned_payload(&payload, policy, domain).is_none());
        let end = payload.len() - terms.len();
        let mut bad = payload.clone();
        for i in [0, TAG.len(), TAG.len() + 64, end - 1, end, payload.len() - 1] {
            bad[i] ^= 1;
            assert!(assigned_payload(&bad, id, domain).is_none());
            bad[i] ^= 1;
        }
        assert!(assigned_payload(&payload[..end - 1], id, domain).is_none());
        plan.rounds[0][0] = 1;
        plan.holder_keys[1][0] = 2;
        let legacy = enrollment_payload(&plan, &terms).unwrap();
        assert_eq!(assigned_payload(&legacy, plan.id(), domain), Some(expected));
        assert!(assigned_payload(&legacy, id, domain).is_none());
        assert!(assigned_payload(&payload, plan.id(), domain).is_none());
    }
}
