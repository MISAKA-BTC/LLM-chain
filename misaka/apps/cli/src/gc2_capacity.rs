//! Offline, explicit prospective capacity preparation. No keys, RPC, clock,
//! funds or active configuration are changed by these commands.
use crate::{CliError, CliResult, exit, node::Ctx};
use clap::Subcommand;
use kaspa_consensus_core::{
    Hash64,
    network::NetworkId,
    palw_gc2::{
        capacity_v1::{CapacityAnchorV1, IsolatedCapacityV1, MAX_BYTES, SCHEDULE_RULES_VERSION, VERSION},
        public_activation::PublicServiceRulesV1,
        shared_court_schedule,
    },
    palw_state_v2::gc2_dealer_funding::FundingPolicy,
    palw_tb1::winner_clock::Policy,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Subcommand, Debug)]
pub(crate) enum Gc2CapacityCmd {
    /// Prepare a new binary descriptor and funding policy from explicit public inputs.
    Prepare {
        #[arg(long)]
        input: PathBuf,
        /// Original canonical FundingPolicy binary, bound by the base manifest.
        #[arg(long)]
        funding_policy: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        funding_out: PathBuf,
    },
    /// Decode the complete capacity contract without enabling it.
    Inspect {
        #[arg(long)]
        input: PathBuf,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnchorInput {
    block: Hash64,
    daa_score: u64,
    blue_score: u64,
    palw_state: Hash64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapacityInput {
    activation_daa: u64,
    adoption_anchor: AnchorInput,
    first_assignment: Hash64,
    predecessor_assignment: Hash64,
    predecessor_generation: u64,
    court: Policy,
    retained_bytes: u64,
    period: u8,
    width: u64,
}
fn error(why: impl std::fmt::Display) -> CliError {
    CliError::new(exit::CONFIG, why.to_string())
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    let file = File::open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() {
        return Err(error("capacity input must be a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > limit {
        return Err(error("capacity input exceeds its bound"));
    }
    Ok(bytes)
}
fn write_new(path: &Path, bytes: &[u8]) -> CliResult {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(error)?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(error)?;
    Ok(())
}
fn sha256(bytes: &[u8]) -> String {
    faster_hex::hex_string(&Sha256::digest(bytes))
}

pub(crate) fn run(ctx: &Ctx, command: Gc2CapacityCmd) -> CliResult {
    match command {
        Gc2CapacityCmd::Inspect { input } => {
            let raw = read(&input, MAX_BYTES)?;
            let capacity = IsolatedCapacityV1::from_bytes(&raw).map_err(error)?;
            let mut view = capacity.view().map_err(error)?;
            view["sha256"] = sha256(&raw).into();
            view["activated"] = false.into();
            println!("{}", view);
        }
        Gc2CapacityCmd::Prepare { input, funding_policy, out, funding_out } => {
            let network = NetworkId::from_str(&ctx.network).map_err(error)?;
            let (base, _) = crate::wallet::chain_params(ctx, network)?;
            let profile =
                base.isolated_gc2_profile().ok_or_else(|| error("capacity preparation needs the exact installed P2 context"))?;
            if profile.capacity().is_some() || !base.is_paid_devnet() {
                return Err(error("capacity preparation requires the unchanged isolated predecessor"));
            }
            let source = read(&input, 64 << 10)?;
            let spec: CapacityInput = serde_json::from_slice(&source).map_err(error)?;
            let policy_source = read(&funding_policy, 4096)?;
            let mut policy: FundingPolicy = borsh::from_slice(&policy_source).map_err(error)?;
            if policy.id().map_err(error)? != profile.manifest().dealer.capacity_policy {
                return Err(error("funding source differs from the base manifest"));
            }
            let mut shared = shared_court_schedule::supply_for_params_at(&base, spec.adoption_anchor.daa_score);
            shared.retained_bytes = spec.retained_bytes;
            policy.shared = shared;
            let capacity = IsolatedCapacityV1 {
                version: VERSION,
                network: profile.manifest().network,
                genesis: profile.manifest().genesis,
                base_profile_id: profile.id(),
                activation_daa: spec.activation_daa,
                adoption_anchor: CapacityAnchorV1 {
                    block: spec.adoption_anchor.block,
                    daa_score: spec.adoption_anchor.daa_score,
                    blue_score: spec.adoption_anchor.blue_score,
                    palw_state: spec.adoption_anchor.palw_state,
                },
                prior_params_id: base.consensus_params_id(),
                prior_schedule_id: base.consensus_schedule_id(),
                rules: PublicServiceRulesV1 {
                    version: VERSION,
                    first_assignment: spec.first_assignment,
                    predecessor_assignment: spec.predecessor_assignment,
                    predecessor_generation: spec.predecessor_generation,
                    default_rules_version: SCHEDULE_RULES_VERSION,
                    court: spec.court,
                    shared,
                },
                period: spec.period,
                width: spec.width,
                funding_policy_id: policy.id().map_err(error)?,
            };
            policy.original_service_quote().map_err(error)?;
            capacity.validate_against_params(&base).map_err(error)?;
            let mut candidate = base.clone();
            candidate.install_gc2_capacity(capacity).map_err(error)?;
            candidate.validate_palw_v2().map_err(error)?;
            let raw = capacity.to_bytes().map_err(error)?;
            let policy_raw = borsh::to_vec(&policy).map_err(error)?;
            if out == funding_out || out.exists() || funding_out.exists() {
                return Err(error("capacity and funding outputs must be distinct new files"));
            }
            write_new(&funding_out, &policy_raw)?;
            write_new(&out, &raw)?;
            let mut view = capacity.view().map_err(error)?;
            view["sha256"] = sha256(&raw).into();
            view["fundingPolicySha256"] = sha256(&policy_raw).into();
            view["inputSha256"] = sha256(&source).into();
            view["originalFundingPolicySha256"] = sha256(&policy_source).into();
            view["candidateParamsId"] = candidate.consensus_params_id().to_string().into();
            view["candidateScheduleId"] = candidate.consensus_schedule_id().to_string().into();
            view["nativeAdoptionParentChecked"] = false.into();
            view["activated"] = false.into();
            view["nextCheck"] = "The ordinary accepting fold must verify the exact parent, unsigned ROLE selection and all existing reservations; finite-work quotes must pass before signing.".into();
            println!("{}", view);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capacity_input_does_not_accept_implicit_limits_or_unknown_fields() {
        assert!(serde_json::from_value::<CapacityInput>(serde_json::json!({})).is_err());
        assert!(
            serde_json::from_value::<AnchorInput>(serde_json::json!({
                "block":Hash64::from_u64_word(1),"daa_score":2,"blue_score":3,
                "palw_state":Hash64::from_u64_word(4),"ignore_existing_reservations":true
            }))
            .is_err()
        );
    }
}
