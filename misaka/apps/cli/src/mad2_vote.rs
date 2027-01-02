//! Individual journaled votes and funded publication of an independently collected model quorum.
use crate::paid_hex64::{FreshCandidate, Funding, check_fee_inputs, fund, parse_fresh_candidate, randomness, read};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        mad2_admission::{AdmissionProposal, registration},
        mad2_quorum::Witness,
    },
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use misaka_palw_remote::tb1_exposure::mad2_ballot::{AdmissionRoster, AdmissionSignature, OpenProposal, Vote};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    network: String,
    mad2_terms_hex: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    anchor: Hash64,
    expected_commitment: Hash64,
    candidate: PathBuf,
    yes: bool,
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Sign { slot: u32, directory: PathBuf },
    Assemble { votes: Vec<SignedVote>, funding: Funding },
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SignedVote {
    slot: u32,
    signature_hex: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisteredCandidate {
    network: String,
    class_id: Hash64,
    inventory_root: Option<Hash64>,
    tokenizer_id: Option<Hash64>,
    descriptor: Hash64,
    program_disclosure_hex: String,
}

enum Candidate {
    Registered(RegisteredCandidate),
    Fresh(Box<FreshCandidate>),
}

impl Candidate {
    fn parse(bytes: &[u8], network: &str) -> Result<Self, Box<dyn std::error::Error>> {
        if let Some(value) = parse_fresh_candidate(bytes)? {
            if value.network != network {
                return Err("ballot candidate network mismatch".into());
            }
            return Ok(Self::Fresh(Box::new(value)));
        }
        let value: RegisteredCandidate = serde_json::from_slice(bytes)?;
        if value.network != network {
            return Err("ballot candidate network mismatch".into());
        }
        Ok(Self::Registered(value))
    }

    fn check_opening(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        daa: u64,
        proposal: &AdmissionProposal,
        anchor: Hash64,
        yes: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let registered = state.registered_hex64_opening_matches(proposal.model, anchor);
        if yes && state.common_model_stopped(proposal.model) {
            return Err("selected model is stopped; this YES cannot install an approval".into());
        }
        match self {
            Self::Registered(candidate) => {
                if proposal.model != candidate.class_id
                    || candidate.inventory_root.is_some_and(|root| root != proposal.artifact_root)
                    || proposal.descriptor != candidate.descriptor
                {
                    return Err("pending vote differs from the chosen candidate".into());
                }
                if !registration::registered_hex64_active(params, daa) || !registered {
                    return Err("selected anchor has no active registered HEX64 opening".into());
                }
                let disclosure = decode(&candidate.program_disclosure_hex)?;
                crate::paid_hex64::check_candidate_disclosure(proposal, state, &disclosure, params, daa, candidate.tokenizer_id)?;
                if yes {
                    state
                        .check_registered_hex64_market(proposal.model)
                        .map_err(|e| format!("selected market cannot accept this registered HEX64 approval: {e:?}"))?;
                }
            }
            Self::Fresh(candidate) => {
                // The pending row binds the selected anchor, generation and original deadline.
                // Absence of a HEX64 marker alone cannot authenticate a fresh registration.
                if registered || !params.palw_common_admission_active_at(daa) || !params.palw_current_protocol_active_at(daa) {
                    return Err("selected anchor is not an active fresh TIR opening".into());
                }
                if params.public_model_profile_at(daa).is_some()
                    && (state.model_governance_profile_at(params, daa).is_none() || state.frozen_admission_authority(anchor).is_none())
                {
                    return Err("missing selected governance profile or frozen TIR opening authority".into());
                }
                if candidate.class_id != proposal.model
                    || candidate.inventory_root != proposal.artifact_root
                    || candidate.descriptor != proposal.descriptor
                    || candidate.readout != proposal.readout
                {
                    return Err("pending vote differs from the fresh TIR candidate or readout".into());
                }
                if state.class(&proposal.model).is_some()
                    || state.tir_class_v1(&proposal.model).is_some()
                    || state.moe3_market(proposal.model).is_some()
                    || state.model_market(&proposal.model).is_some()
                    || state.moe3_legacy_market_pending(proposal.model)
                {
                    return Err("fresh TIR candidate already has a registration or market".into());
                }
                let disclosure = decode(&candidate.registration_disclosure_hex)?;
                crate::paid_hex64::check_fresh_candidate_disclosure(
                    proposal,
                    state,
                    &disclosure,
                    params,
                    daa,
                    candidate.tokenizer_id,
                    yes,
                )?;
            }
        }
        Ok(())
    }
}

/// Use the same native input types as ordinary vote signing and quorum assembly.
pub fn inspect_candidate(bytes: &[u8], network: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Candidate::Registered(value) = Candidate::parse(bytes, network)?
        && decode(&value.program_disclosure_hex)?.is_empty()
    {
        return Err("empty MAD2 candidate disclosure".into());
    }
    Ok(())
}

fn roster_witness(terms: &[u8]) -> Result<Witness<'_>, Box<dyn std::error::Error>> {
    let witness = Witness::decode(terms.get(72..).ok_or("short MAD2 assignment")?).ok_or("invalid MAD2 roster")?;
    if !witness.quorum.is_empty() {
        return Err("MAD2 roster contains trailing vote bytes".into());
    }
    Ok(witness)
}

fn manifest_terms(bytes: &[u8], network: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let manifest: Manifest = serde_json::from_slice(bytes)?;
    if manifest.network != network {
        return Err("ballot manifest network mismatch".into());
    }
    let terms = decode(&manifest.mad2_terms_hex)?;
    roster_witness(&terms)?;
    Ok(terms)
}

pub fn inspect_manifest(bytes: &[u8], network: &str) -> Result<(), Box<dyn std::error::Error>> {
    manifest_terms(bytes, network).map(|_| ())
}

impl SignedVote {
    fn signature(&self) -> Result<MLDSA87Signature, Box<dyn std::error::Error>> {
        let bytes = decode(&self.signature_hex)?;
        Ok(MLDSA87Signature::new(bytes.try_into().map_err(|_| "invalid MAD2 signature length")?))
    }
}

pub fn inspect_vote(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    serde_json::from_slice::<SignedVote>(bytes)?.signature().map(|_| ())
}

/// Authenticate the collected signatures against the submitted roster and ballot.
/// The ordinary worker separately verifies both against the current selected parent.
pub fn inspect_quorum(bytes: &[u8], network: &str, manifest: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let request: Request = serde_json::from_slice(bytes)?;
    let Operation::Assemble { mut votes, funding } = request.operation else {
        return Err("expected collected quorum votes".into());
    };
    inspect_candidate(&read(&request.candidate, 1 << 20)?, network)?;
    let terms = manifest_terms(manifest, network)?;
    let roster = roster_witness(&terms)?;
    check_collected_votes(&mut votes, &roster, request.expected_commitment, request.anchor, request.yes)?;
    funding.inspect_payer(&mut std::collections::HashSet::new())?;
    Ok(())
}

fn check_collected_votes(
    votes: &mut [SignedVote],
    roster: &Witness<'_>,
    commitment: Hash64,
    anchor: Hash64,
    yes: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{mad2_admission, mad2_quorum};
    let key_bytes = MLDSA87VerificationKey::len();
    votes.sort_by_key(|vote| vote.slot);
    let signatures = votes.iter().map(SignedVote::signature).collect::<Result<Vec<_>, _>>()?;
    let ballot = mad2_admission::ballot(commitment.as_bytes(), anchor, yes);
    mad2_quorum::verify_ordered_signatures(
        roster.keys.len() / key_bytes,
        |slot| roster.keys.get(slot.checked_mul(key_bytes)?..)?.first_chunk(),
        votes.iter().zip(&signatures).map(|(vote, sig)| (vote.slot, sig.as_slice())),
        ballot,
        mad2_admission::SIGN_DOMAIN,
        mad2_admission::QUORUM_DOMAIN,
    )
    .ok_or("invalid collected MAD2 quorum for the supplied roster and ballot")?;
    Ok(())
}

fn decode(encoded: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if !encoded.len().is_multiple_of(2) {
        return Err("odd hexadecimal field length".into());
    }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes)?;
    Ok(bytes)
}

pub fn prepare(
    params: &Params,
    state: &PalwChainStateV2,
    manifest: &Path,
    request: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let request: Request = serde_json::from_slice(&read(request, 128 << 10)?)?;
    prepare_request(params, state, state.last_point().ok_or("missing selected parent")?.daa_score, manifest, request)
}

/// Package existing member signatures without opening any member signing key.
pub fn prepare_quorum_packet(
    params: &Params,
    state: &PalwChainStateV2,
    intake_daa: u64,
    manifest: &Path,
    request: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let request: Request = serde_json::from_slice(&read(request, 128 << 10)?)?;
    if !matches!(&request.operation, Operation::Assemble { .. }) {
        return Err("quorum publication requires previously signed votes".into());
    }
    let mut report = prepare_request(params, state, intake_daa, manifest, request)?;
    let tx = report.as_object_mut().and_then(|fields| fields.remove("transaction")).ok_or("missing funded quorum")?;
    report["transactions"] = serde_json::json!([tx]);
    report["point"] = report["selectedParent"].clone();
    Ok(report)
}

pub fn sign(
    params: &Params,
    state: &PalwChainStateV2,
    intake_daa: u64,
    manifest: &Path,
    candidate: PathBuf,
    anchor: Hash64,
    expected_commitment: Hash64,
    yes: bool,
    slot: u32,
    directory: PathBuf,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_request(
        params,
        state,
        intake_daa,
        manifest,
        Request { anchor, expected_commitment, candidate, yes, operation: Operation::Sign { slot, directory } },
    )
}

fn prepare_request(
    params: &Params,
    state: &PalwChainStateV2,
    intake_daa: u64,
    manifest: &Path,
    request: Request,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let manifest: Manifest = serde_json::from_slice(&read(manifest, 256 << 10)?)?;
    if manifest.network != params.net.to_string() {
        return Err("ballot manifest network mismatch".into());
    }
    let candidate = Candidate::parse(&read(&request.candidate, 1 << 20)?, &manifest.network)?;
    let point = state.last_point().ok_or("missing selected parent")?;
    let proposal = state.common_admission_pending(request.anchor, intake_daa).ok_or("no pending proposal at anchor")?;
    if request.yes {
        state.preflight_model_addition(params, proposal.model, intake_daa)?;
    }
    candidate.check_opening(params, state, intake_daa, &proposal, request.anchor, request.yes)?;
    // Assignment terms begin with policy and version, then the canonical epoch, f and ordered keys.
    let terms = decode(&manifest.mad2_terms_hex)?;
    let witness = roster_witness(&terms)?;
    if terms[..64] != proposal.policy.as_bytes() || terms[64..72] != proposal.policy_version.to_be_bytes() {
        return Err("manifest differs from the proposal policy or contains trailing vote bytes".into());
    }
    let keys: Vec<[u8; 2592]> =
        witness.keys.chunks_exact(MLDSA87VerificationKey::len()).map(<[u8; 2592]>::try_from).collect::<Result<_, _>>()?;
    let public: Vec<_> = keys.iter().copied().map(MLDSA87VerificationKey::new).collect();
    let roster = AdmissionRoster {
        chain_id: &manifest.network,
        genesis: params.genesis.hash,
        epoch: witness.epoch,
        keys: &public,
        fault_budget: witness.f,
    };
    let ballot = OpenProposal::read_common_carriage(&roster, state, request.anchor)?;
    if ballot.proposal_commitment() != request.expected_commitment {
        return Err("pending vote differs from the reviewed proposal commitment".into());
    }
    let vote = if request.yes { Vote::Yes } else { Vote::No };
    match request.operation {
        Operation::Sign { slot, directory } => {
            let key = misaka_palw_remote::tb1_exposure::holder_key::load_signing_seat(&directory, &keys, slot as usize)?;
            let signature = ballot.sign_common_carriage(state, &directory, slot, &key, vote, randomness()?)?;
            Ok(serde_json::to_value(SignedVote { slot, signature_hex: faster_hex::hex_string(signature.as_slice()) })?)
        }
        Operation::Assemble { mut votes, funding } => {
            check_fee_inputs(state, std::slice::from_ref(&funding))?;
            votes.sort_by_key(|row| row.slot);
            let signatures = votes.iter().map(SignedVote::signature).collect::<Result<Vec<_>, _>>()?;
            let rows = votes
                .iter()
                .zip(&signatures)
                .map(|(row, signature)| AdmissionSignature { slot: row.slot, signature })
                .collect::<Vec<_>>();
            let payload = ballot.assigned_quorum_payload(vote, &rows)?;
            let tx = fund(&Config::new(params.clone()), funding, payload)?;
            let native = kaspa_consensus_core::tx::Transaction::try_from(tx.clone())?;
            let id = native.id();
            let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                manifest.network.as_bytes(),
                Some(params.genesis.hash),
            );
            let (marker, update) = state
                .common_admission_update(&[native], network.as_bytes(), intake_daa, params, |_, _| false)
                .ok_or("funded MAD2 quorum rejected at the selected parent")?;
            let kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::CommonDecision(decision) = update else {
                return Err("funded MAD2 quorum did not produce a pending model decision".into());
            };
            if decision.anchor != request.anchor || decision.proposal != proposal || decision.yes != request.yes {
                return Err("funded MAD2 decision differs from the reviewed ballot".into());
            }
            Ok(
                serde_json::json!({"transactionId":id,"anchor":request.anchor,"commitment":request.expected_commitment,"yes":request.yes,"selectedParent":point.block,"reviewDaa":intake_daa,"decisionMarker":Hash64::from_bytes(marker),"deadlineExclusive":proposal.deadline_exclusive,"transaction":tx}),
            )
        }
    }
}

#[cfg(test)]
mod inspection_tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::mad2_admission;
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn registered_candidate_cannot_mask_a_second_or_malformed_disclosure() {
        let network = "testnet-12";
        let mut value = serde_json::json!({
            "network":network, "classId":Hash64::from_u64_word(1),
            "descriptor":Hash64::from_u64_word(2), "programDisclosureHex":"ab",
        });
        // Historical voter inputs may omit inventoryRoot and tokenizerId.
        let inspect = |candidate: &serde_json::Value| inspect_candidate(&serde_json::to_vec(candidate).unwrap(), network);
        inspect(&value).unwrap();
        for disclosure in [serde_json::Value::Null, serde_json::json!(""), serde_json::json!("4d414432434430313d")] {
            value["registrationDisclosureHex"] = disclosure;
            assert!(inspect(&value).is_err());
        }
        value.as_object_mut().unwrap().remove("programDisclosureHex");
        assert!(inspect(&value).is_err());
    }

    #[test]
    fn collected_votes_bind_the_common_ballot_original_roster_and_distinct_seats() {
        let anchor = Hash64::from_u64_word(5);
        let commitment = Hash64::from_u64_word(7);
        let ballot = mad2_admission::ballot(commitment.as_bytes(), anchor, true);
        let mut keys = Vec::new();
        let mut votes = Vec::new();
        for slot in 0..4u8 {
            let pair = ml_dsa_87::generate_key_pair([slot; 32]);
            keys.extend_from_slice(pair.verification_key.as_slice());
            if slot < 3 {
                let signature = ml_dsa_87::sign(&pair.signing_key, &ballot, mad2_admission::SIGN_DOMAIN, [1; 32]).unwrap();
                votes.push(SignedVote { slot: u32::from(slot), signature_hex: faster_hex::hex_string(signature.as_slice()) });
            }
        }
        let roster = Witness { epoch: 8, f: 1, keys: &keys, quorum: &[] };
        votes.reverse();
        check_collected_votes(&mut votes, &roster, commitment, anchor, true).unwrap();
        assert!(check_collected_votes(&mut votes, &roster, commitment, anchor, false).is_err());
        assert!(check_collected_votes(&mut votes, &roster, commitment, Hash64::from_u64_word(6), true).is_err());
        assert!(check_collected_votes(&mut votes, &roster, Hash64::from_u64_word(8), anchor, true).is_err());
        assert!(check_collected_votes(&mut votes[..2], &roster, commitment, anchor, true).is_err());
        votes[1].slot = votes[0].slot;
        assert!(check_collected_votes(&mut votes, &roster, commitment, anchor, true).is_err());
    }
}
