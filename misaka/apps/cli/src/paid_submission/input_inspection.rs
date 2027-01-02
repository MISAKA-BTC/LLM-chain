//! Read-only, offline deserialization of ordinary paid inputs before any worker signs.
use super::{capital, error, panel_archive};
use crate::{CliResult, node::Ctx};
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use misaka_cli::{mad2_vote, paid_hex64 as paid, paid_registration::RegistrationIntent};
use misaka_palw_remote::strict_carrier_policy::{Policy, Purpose};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    network: String,
    genesis: Hash64,
    inputs: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    label: String,
    path: PathBuf,
    kind: Kind,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Kind {
    ModelCandidate,
    Proposal,
    BallotManifest,
    SignedVote,
    Quorum,
    CapitalTerms,
    Funding,
    Job { tokenizer: PathBuf, expected_token_ids: Option<Vec<u32>> },
    Registration,
    Miner,
    Panel,
    PanelProvider,
    Source { original: TransactionOutpoint },
}

fn check(input: &Input, network: &str, genesis: Hash64, rosters: &[&Path]) -> Result<(), Box<dyn std::error::Error>> {
    let path = &input.path;
    match &input.kind {
        Kind::ModelCandidate => {
            let bytes = paid::read(path, 1 << 20)?;
            paid::inspect_proposal_candidate(&bytes, network)?;
            mad2_vote::inspect_candidate(&bytes, network)?;
        }
        Kind::Proposal => paid::inspect_proposal_request(&paid::read(path, 64 << 10)?)?,
        Kind::BallotManifest => mad2_vote::inspect_manifest(&paid::read(path, 256 << 10)?, network)?,
        Kind::SignedVote => mad2_vote::inspect_vote(&paid::read(path, 64 << 10)?)?,
        Kind::Quorum => {
            let [roster] = rosters else {
                return Err("quorum inspection requires exactly one ballot manifest in this input plan".into());
            };
            mad2_vote::inspect_quorum(&paid::read(path, 128 << 10)?, network, &paid::read(roster, 256 << 10)?)?;
        }
        Kind::CapitalTerms => capital::inspect_terms(&paid::read(path, 64 << 10)?, network).map_err(|e| e.msg)?,
        Kind::Funding => {
            let fee: paid::Funding = serde_json::from_slice(&paid::read(path, 64 << 10)?)?;
            fee.inspect_payer(&mut std::collections::HashSet::new())?;
        }
        Kind::Job { tokenizer, expected_token_ids } => {
            let opening = paid::JobOpening::from_files(path, tokenizer)?;
            if let Some(tokens) = expected_token_ids
                && !opening.matches_token_ids(tokens)?
            {
                return Err("job token root differs from the configured native job".into());
            }
        }
        Kind::Registration => {
            RegistrationIntent::from_bytes(&paid::read(path, 64 << 10)?)?.job_opening()?;
        }
        Kind::Miner => {
            paid::MinerAuthorization::load(path)?.job_opening()?;
        }
        Kind::Panel => {
            let role = paid::AssignmentClaimAuthorization::load(path)?;
            role.job_opening()?;
            role.inspect_funding()?;
        }
        Kind::PanelProvider => panel_archive::inspect_authority(path, genesis).map_err(|e| e.msg)?,
        Kind::Source { original } => {
            let policy: Policy = serde_json::from_slice(&paid::read(path, 8192)?)?;
            policy.validate(genesis, *original)?;
            if !matches!(policy.purpose, Purpose::SourceRequestsOnly) {
                return Err("source input grants lifecycle spends".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn run(ctx: &Ctx, manifest: &Path) -> CliResult {
    let plan: Manifest = serde_json::from_slice(&paid::read(manifest, 256 << 10).map_err(error)?).map_err(error)?;
    if plan.network != ctx.network || plan.inputs.is_empty() || plan.inputs.len() > 512 {
        return Err(error("invalid input inspection network or count"));
    }
    let mut valid = true;
    let mut labels = std::collections::HashSet::new();
    let mut rows = Vec::new();
    let rosters: Vec<_> =
        plan.inputs.iter().filter(|input| matches!(input.kind, Kind::BallotManifest)).map(|input| input.path.as_path()).collect();
    for input in &plan.inputs {
        if input.label.is_empty() || !labels.insert(&input.label) {
            return Err(error("empty or duplicate inspection label"));
        }
        let result = check(input, &plan.network, plan.genesis, &rosters);
        valid &= result.is_ok();
        rows.push(
            serde_json::json!({"label":input.label,"path":input.path,"ok":result.is_ok(),"error":result.err().map(|e| e.to_string())}),
        );
    }
    println!(
        "{}",
        serde_json::json!({"scope":"offline_paid_inputs","network":plan.network,"genesis":plan.genesis,
        "inputs":rows,"ok":valid,"signaturesCreated":0,"transactionsSubmitted":0})
    );
    if !valid {
        return Err(error("one or more ordinary paid inputs failed offline inspection"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_model_readers_require_the_selected_network_before_signing() {
        let raw = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json"
        ));
        for reader in [paid::inspect_proposal_candidate, mad2_vote::inspect_candidate] {
            reader(raw, "testnet-12").unwrap();
            assert!(reader(raw, "devnet-1").is_err());
            let mut without_network: serde_json::Value = serde_json::from_slice(raw).unwrap();
            without_network.as_object_mut().unwrap().remove("network");
            assert!(reader(&serde_json::to_vec(&without_network).unwrap(), "testnet-12").is_err());
        }
    }
}
