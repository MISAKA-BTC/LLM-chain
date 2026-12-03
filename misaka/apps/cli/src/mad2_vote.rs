//! Individual journaled votes and funded publication of an independently collected model quorum.
use crate::paid_hex64::{Funding, check_fee_inputs, fund, randomness, read};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{mad2_admission::registration, mad2_quorum::Witness},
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
struct Candidate {
    network: String,
    class_id: Hash64,
    inventory_root: Option<Hash64>,
    tokenizer_id: Option<Hash64>,
    descriptor: Hash64,
    program_disclosure_hex: String,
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
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, manifest: &Path, request: &Path,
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
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, manifest: &Path, candidate: PathBuf,
    anchor: Hash64, expected_commitment: Hash64, yes: bool, slot: u32, directory: PathBuf,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_request(params, state, intake_daa, manifest, Request {
        anchor, expected_commitment, candidate, yes, operation: Operation::Sign { slot, directory },
    })
}

fn prepare_request(
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, manifest: &Path, request: Request,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let manifest: Manifest = serde_json::from_slice(&read(manifest, 256 << 10)?)?;
    let candidate: Candidate = serde_json::from_slice(&read(&request.candidate, 1 << 20)?)?;
    let point = state.last_point().ok_or("missing selected parent")?;
    let proposal = state.common_admission_pending(request.anchor, intake_daa).ok_or("no pending proposal at anchor")?;
    if manifest.network != params.net.to_string()
        || candidate.network != manifest.network
        || proposal.model != candidate.class_id
        || candidate.inventory_root.is_some_and(|root| root != proposal.artifact_root)
        || proposal.descriptor != candidate.descriptor
    {
        return Err("pending vote differs from the chosen network, candidate or proposal commitment".into());
    }
    if !registration::registered_hex64_active(params, intake_daa)
        || !state.registered_hex64_opening_matches(proposal.model, request.anchor)
    {
        return Err("selected anchor has no active registered HEX64 opening".into());
    }
    let disclosure = decode(&candidate.program_disclosure_hex)?;
    crate::paid_hex64::check_candidate_disclosure(&proposal, state, &disclosure, params, intake_daa, candidate.tokenizer_id)?;
    if request.yes {
        // A vote can close a proposal while a stop prevents the native fold from installing the approval.
        if state.common_model_stopped(proposal.model) {
            return Err("selected model is stopped; this YES cannot install the paid HEX64 approval".into());
        }
        state.check_registered_hex64_market(proposal.model)
            .map_err(|e| format!("selected market cannot accept this registered HEX64 approval: {e:?}"))?;
    }
    // Assignment terms begin with policy and version, then the canonical epoch, f and ordered keys.
    let terms = decode(&manifest.mad2_terms_hex)?;
    let witness = Witness::decode(terms.get(72..).ok_or("short MAD2 assignment")?).ok_or("invalid MAD2 roster")?;
    if terms[..64] != proposal.policy.as_bytes()
        || terms[64..72] != proposal.policy_version.to_be_bytes()
        || !witness.quorum.is_empty()
    {
        return Err("manifest differs from the proposal policy or contains trailing vote bytes".into());
    }
    let keys: Vec<[u8; 2592]> = witness.keys.chunks_exact(MLDSA87VerificationKey::len())
        .map(<[u8; 2592]>::try_from)
        .collect::<Result<_, _>>()?;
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
            let mut signatures = Vec::with_capacity(votes.len());
            for row in &votes {
                let bytes = decode(&row.signature_hex)?;
                signatures.push(MLDSA87Signature::new(bytes.try_into().map_err(|_| "invalid MAD2 signature length")?));
            }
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
                manifest.network.as_bytes(), Some(params.genesis.hash),
            );
            let (marker, update) = state.common_admission_update(
                &[native], network.as_bytes(), intake_daa, params, |_, _| false,
            ).ok_or("funded MAD2 quorum rejected at the selected parent")?;
            let kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::CommonDecision(decision) = update else {
                return Err("funded MAD2 quorum did not produce a pending model decision".into());
            };
            if decision.anchor != request.anchor || decision.proposal != proposal || decision.yes != request.yes {
                return Err("funded MAD2 decision differs from the reviewed ballot".into());
            }
            Ok(serde_json::json!({"transactionId":id,"anchor":request.anchor,"commitment":request.expected_commitment,"yes":request.yes,"selectedParent":point.block,"reviewDaa":intake_daa,"decisionMarker":Hash64::from_bytes(marker),"deadlineExclusive":proposal.deadline_exclusive,"transaction":tx}))
        }
    }
}
