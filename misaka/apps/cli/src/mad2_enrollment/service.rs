//! Prepare the separately authorized committee bond consents for a funded enrollment.
use super::reviewed_enrollment_profile;
use crate::paid_hex64::{randomness, read, seed};
use kaspa_consensus_core::{
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::{mad2_admission::control, mad2_authority, mad2_profile::ModelGovernanceProfile, mad2_quorum::Witness},
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, error::Error, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    network: String,
    plan_id: kaspa_consensus_core::Hash64,
    mad2_enrollment_payload_hex: String,
    service_seats: Vec<Seat>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Seat {
    bond: TransactionOutpoint,
    stop_key_hex: String,
    resume_key_hex: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedConsent {
    slot: u32,
    message: kaspa_consensus_core::Hash64,
    signature_hex: String,
}

fn hex(encoded: &str) -> Result<Vec<u8>> {
    if !encoded.len().is_multiple_of(2) {
        return Err("odd MAD2 field length".into());
    }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes)?;
    Ok(bytes)
}

struct Member {
    bond: PalwBondKeyV2,
    stop: Vec<u8>,
    resume: Vec<u8>,
    message: [u8; 64],
}

fn members(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    manifest: &Path,
) -> Result<(ModelGovernanceProfile, Vec<u8>, Vec<Member>)> {
    let profile = reviewed_enrollment_profile(params, state, daa)?.ok_or("funded MAD2 profile is inactive")?;
    if daa >= profile.service_until_exclusive || state.mad2_admission_authority().is_some() {
        return Err("committee already enrolled or service term expired".into());
    }
    let manifest: Manifest = serde_json::from_slice(&read(manifest, 1 << 20)?)?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
    if manifest.network != params.net.to_string() || manifest.plan_id != profile.admission_plan {
        return Err("selected network or committee plan differs from manifest".into());
    }
    let enrollment = hex(&manifest.mad2_enrollment_payload_hex)?;
    let (marker, policy, _) =
        mad2_authority::assigned_payload(&enrollment, profile.admission_plan, network).ok_or("invalid committee enrollment")?;
    let terms = mad2_authority::enrolled_terms(&enrollment, profile.admission_plan).ok_or("missing ordered assignment")?;
    let roster = Witness::decode(terms.get(72..).ok_or("short assignment")?).ok_or("invalid roster")?;
    let ballot_keys = roster.keys.chunks_exact(MLDSA87VerificationKey::len());
    if policy != profile.policy_id || ballot_keys.len() != manifest.service_seats.len() || !roster.quorum.is_empty() {
        return Err("committee policy or seat count differs from profile".into());
    }
    let first = params.palw_mad2_first.is_some_and(|stage| daa >= stage.activation_daa);
    if first && ballot_keys.len() != 4 {
        return Err("first enrollment requires four committee seats".into());
    }
    let mut seats = Vec::with_capacity(ballot_keys.len());
    let mut owners = HashSet::new();
    let mut role_keys: HashSet<Vec<u8>> = ballot_keys.clone().map(<[u8]>::to_vec).collect();
    for (slot, (key, row)) in ballot_keys.zip(manifest.service_seats).enumerate() {
        let bond = PalwBondKeyV2(row.bond);
        let backing = state.bond(&bond).ok_or("committee bond missing")?;
        let stop = hex(&row.stop_key_hex)?;
        let resume = hex(&row.resume_key_hex)?;
        if !role_keys.insert(stop.clone()) || !role_keys.insert(resume.clone()) || !owners.insert(backing.operator_id) {
            return Err("committee roles or bond operators repeat".into());
        }
        if first {
            use kaspa_consensus_core::{
                palw_mode_v2::PalwConsensusMode,
                palw_state_v2::{palw_bond_headroom_v1, palw_bond_may_take_work_v2},
            };
            let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                return Err("missing PALW committee bond policy".into());
            };
            if !palw_bond_may_take_work_v2(backing, bundle.state.min_collateral_sompi())
                || palw_bond_headroom_v1(state, &bundle.state, &bond, daa, None) < u128::from(profile.service_bond_sompi)
            {
                return Err("insufficient committee service bond capacity".into());
            }
        }
        let message = mad2_authority::bond_consent_message(profile, network, marker, slot as u64, &bond, key, &stop, &resume)
            .ok_or("invalid service role key length")?;
        seats.push(Member { bond, stop, resume, message });
    }
    if control::assignment(roster.epoch, roster.f, seats.iter().map(|s| s.stop.as_slice())) != Some(profile.safety_assignment)
        || control::assignment(roster.epoch, roster.f, seats.iter().map(|s| s.resume.as_slice())) != Some(profile.resume_assignment)
        || seats.iter().any(|s| state.bond(&s.bond).is_none_or(|b| role_keys.contains(b.pubkey.as_slice())))
    {
        return Err("service keys differ from dedicated profile assignments".into());
    }
    Ok((profile, enrollment, seats))
}

/// Keep the checked message and its signer together while the caller reserves
/// the exact operation. No nonce or signature is generated during preparation.
pub struct PreparedConsent {
    slot: u32,
    message: kaspa_consensus_core::Hash64,
    key: ml_dsa_87::MLDSA87KeyPair,
}

impl PreparedConsent {
    pub fn sign(&self) -> Result<SignedConsent> {
        let signature =
            ml_dsa_87::sign(&self.key.signing_key, &self.message.as_bytes(), mad2_authority::BOND_CONSENT_DOMAIN, randomness()?)
                .map_err(|_| "service consent signature failed")?;
        Ok(SignedConsent { slot: self.slot, message: self.message, signature_hex: faster_hex::hex_string(signature.as_slice()) })
    }

    pub fn verify(&self, saved: &SignedConsent) -> Result<()> {
        if saved.slot != self.slot || saved.message != self.message {
            return Err("retained consent differs from reviewed slot or message".into());
        }
        let bytes = hex(&saved.signature_hex)?.try_into().map_err(|_| "invalid consent signature length")?;
        ml_dsa_87::verify(
            &self.key.verification_key,
            &self.message.as_bytes(),
            mad2_authority::BOND_CONSENT_DOMAIN,
            &MLDSA87Signature::new(bytes),
        )
        .map_err(|_| "retained service consent signature is invalid")?;
        Ok(())
    }
}

pub fn prepare_consent(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    manifest: &Path,
    slot: u32,
    approved_message: kaspa_consensus_core::Hash64,
    owner: &Path,
) -> Result<PreparedConsent> {
    let (_, _, seats) = members(params, state, daa, manifest)?;
    let row = seats.get(slot as usize).ok_or("seat outside roster")?;
    if approved_message.as_bytes() != row.message {
        return Err("reviewed bond consent differs".into());
    }
    let key = ml_dsa_87::generate_key_pair(seed(owner)?);
    if state.bond(&row.bond).ok_or("missing reviewed bond")?.pubkey.as_slice() != key.verification_key.as_slice() {
        return Err("service bond owner key differs".into());
    }
    Ok(PreparedConsent { slot, message: approved_message, key })
}

pub fn sign(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    manifest: &Path,
    slot: u32,
    approved_message: kaspa_consensus_core::Hash64,
    owner: &Path,
) -> Result<SignedConsent> {
    prepare_consent(params, state, daa, manifest, slot, approved_message, owner)?.sign()
}

pub fn review(params: &Params, state: &PalwChainStateV2, daa: u64, manifest: &Path) -> Result<serde_json::Value> {
    let (p, _, seats) = members(params, state, daa, manifest)?;
    let rows: Vec<_> = seats
        .iter()
        .enumerate()
        .map(|(slot, seat)| {
            serde_json::json!({
                "slot":slot, "bond":seat.bond.0, "message":kaspa_consensus_core::Hash64::from_bytes(seat.message)
            })
        })
        .collect();
    Ok(serde_json::json!({"serviceBondSompi":p.service_bond_sompi,"serviceUntilExclusive":p.service_until_exclusive,
        "evidenceWindowDaa":p.evidence_window_daa,"admissionPlan":p.admission_plan,"seats":rows}))
}

/// Consume one independently verified owner signature per slot in its fixed order.
pub fn payload(params: &Params, state: &PalwChainStateV2, daa: u64, manifest: &Path, signatures: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let (_, enrollment, seats) = members(params, state, daa, manifest)?;
    let mut rows: Vec<SignedConsent> = serde_json::from_slice(&read(signatures, 2 << 20)?)?;
    if rows.len() != seats.len() {
        return Err("missing committee bond consent".into());
    }
    rows.sort_by_key(|s| s.slot);
    let mut payload = mad2_authority::BOND_CONSENT_TAG.to_vec();
    for (slot, (row, member)) in rows.into_iter().zip(seats).enumerate() {
        if row.slot as usize != slot || row.message.as_bytes() != member.message {
            return Err("committee bond consent differs from slot, term or keys".into());
        }
        let key = &state.bond(&member.bond).ok_or("missing service bond")?.pubkey;
        let vk = MLDSA87VerificationKey::new(key.as_slice().try_into()?);
        let sig = MLDSA87Signature::new(hex(&row.signature_hex)?.try_into().map_err(|_| "invalid consent signature length")?);
        ml_dsa_87::verify(&vk, &member.message, mad2_authority::BOND_CONSENT_DOMAIN, &sig)
            .map_err(|_| "invalid service bond owner signature")?;
        borsh::to_writer(&mut payload, &member.bond)?;
        payload.extend(member.stop);
        payload.extend(member.resume);
        payload.extend_from_slice(sig.as_slice());
    }
    Ok((enrollment, payload))
}

#[cfg(test)]
mod retained_tests {
    use super::*;

    #[test]
    fn stored_owner_consent_must_authenticate_the_same_seat_message_and_signer() {
        let make = |n: u8| PreparedConsent {
            slot: 2,
            message: kaspa_consensus_core::Hash64::from_u64_word(12),
            key: ml_dsa_87::generate_key_pair([n; 32]),
        };
        let owner = make(1);
        let saved = serde_json::to_vec(&owner.sign().unwrap()).unwrap();
        let mut restored: SignedConsent = serde_json::from_slice(&saved).unwrap();
        owner.verify(&restored).unwrap();
        assert!(make(2).verify(&restored).is_err());
        restored.slot = 3;
        assert!(owner.verify(&restored).is_err());
        restored.slot = 2;
        restored.message = kaspa_consensus_core::Hash64::from_u64_word(13);
        assert!(owner.verify(&restored).is_err());
        restored.message = owner.message;
        let mut bytes = hex(&restored.signature_hex).unwrap();
        bytes[0] ^= 1;
        restored.signature_hex = faster_hex::hex_string(&bytes);
        assert!(owner.verify(&restored).is_err());
    }
}
