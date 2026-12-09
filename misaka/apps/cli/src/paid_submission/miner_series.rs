//! One miner's finite authorizations. Other participants follow selected state independently.
use super::{assignment::Assignment, MinerInputs, PaidCheckpointPin, error, mine_authorized_assignment, signing_journal};
use crate::{CliResult, node::Ctx};
use kaspa_consensus_core::Hash64;
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const MAX_ASSIGNMENTS: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    genesis: Hash64,
    assignments: Vec<Job>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    assignment: Assignment,
    request: PathBuf,
    mine_request: PathBuf,
    panel_signers: Option<PathBuf>,
    #[serde(default)]
    shared_exec: bool,
    producer_rpc: Option<String>,
    panel_archive_provider: Option<std::net::SocketAddr>,
}

impl Series {
    fn validate(&self, isolated_devnet: bool) -> CliResult {
        if self.assignments.is_empty() || self.assignments.len() > MAX_ASSIGNMENTS {
            return Err(error("miner series requires one to 4096 finite assignments"));
        }
        let mut seen = HashSet::new();
        for job in &self.assignments {
            if let Some(endpoint) = &job.producer_rpc {
                if !job.shared_exec || endpoint.trim().is_empty() {
                    return Err(error("a producer RPC requires shared EXEC and a nonempty endpoint"));
                }
                if isolated_devnet && !crate::node::paid_devnet_rpc_is_loopback(endpoint) {
                    return Err(error("isolated paid Devnet requires a numeric loopback producer RPC"));
                }
            }
            if let Some(endpoint) = job.panel_archive_provider
                && (endpoint.port() == 0 || (isolated_devnet && !endpoint.ip().is_loopback()))
            {
                return Err(error("isolated PANEL archive upload requires numeric loopback and a nonzero port"));
            }
            if !seen.insert(job.assignment) {
                return Err(error("miner series repeats an assignment"));
            }
        }
        Ok(())
    }
}

#[path = "series_award_receipts.rs"]
mod award_receipts;

pub(crate) async fn run(
    ctx: &Ctx, manifest: &Path, outbox: &Path, inspect_authority: bool, inspect_rewards: bool,
    checkpoint: Option<PaidCheckpointPin>,
) -> CliResult {
    let bytes = misaka_cli::paid_hex64::read(manifest, 4 << 20).map_err(error)?;
    let series: Series = serde_json::from_slice(&bytes).map_err(error)?;
    series.validate(ctx.paid_devnet.is_some())?;
    let base = manifest.parent().unwrap_or(Path::new("."));
    if inspect_rewards {
        let checkpoint = checkpoint.ok_or_else(|| error("reward review requires an authorized checkpoint"))?;
        return award_receipts::inspect(ctx, &series, outbox, checkpoint).await;
    }
    let root = outbox.canonicalize().map_err(error)?;
    let mut pending = Vec::new();
    for job in series.assignments {
        let miner = base.join(job.mine_request);
        let signers = job.panel_signers.map(|path| base.join(path));
        let mut inputs = MinerInputs::load(&base.join(job.request), &miner, signers.as_deref())?;
        if job.shared_exec && signers.is_some() {
            return Err(error("PANEL payee directions for a shared EXEC belong to the producer"));
        }
        inputs.route = match job.producer_rpc {
            Some(endpoint) => super::ExecDraftRoute::Producer(endpoint),
            None if job.shared_exec => super::ExecDraftRoute::ConnectedNode,
            None => super::ExecDraftRoute::Individual,
        };
        pending.push((job.assignment, miner, inputs, job.panel_archive_provider));
    }
    // Reserve all named fee inputs as one finite authority before any job can
    // sign. A duplicate in a later job must fail before the first job starts.
    let mut all_sources = HashSet::new();
    for (_, _, inputs, _) in &pending {
        let owner = inputs.intent.inspect_funding(&mut all_sources).map_err(error)?;
        for signer in inputs.signers.iter().flatten() { signer.inspect_funding(&mut all_sources)?; }
        inputs.miner.inspect_funding(owner, &mut all_sources).map_err(error)?;
        super::checked_miner_job(&inputs.intent, &inputs.miner)?;
    }
    if inspect_authority {
        let mut jobs = Vec::new();
        for (assignment, _, inputs, _) in &pending {
            let mut spent = HashSet::new();
            let owner = inputs.intent.inspect_funding(&mut spent).map_err(error)?;
            for signer in inputs.signers.iter().flatten() { signer.inspect_funding(&mut spent)?; }
            let opening = super::checked_miner_job(&inputs.intent, &inputs.miner)?;
            let producer = inputs.miner.inspect_funding(owner, &mut spent).map_err(error)?;
            let mut points: Vec<_> = spent.into_iter().collect();
            points.sort_by_key(|p| (p.transaction_id, p.index));
            #[cfg(feature = "paid-devnet")]
            let eligible_replay_actors = ctx.paid_devnet.as_ref().map(|params| -> Result<Vec<Hash64>, crate::CliError> {
                if params.genesis.hash != series.genesis { return Err(error("miner series differs from the configured genesis")); }
                let manifest = params.paid_devnet_manifest().ok_or_else(|| error("missing paid genesis manifest"))?;
                Ok(manifest.panel().candidates.into_iter().map(|(actor, _)| actor)
                    .filter(|actor| *actor != owner && *actor != producer).collect())
            }).transpose()?;
            #[cfg(not(feature = "paid-devnet"))]
            let eligible_replay_actors: Option<Vec<Hash64>> = None;
            let job = serde_json::json!({"assignment":assignment,"slot":inputs.miner.slot(),"fundingInputs":points,
                "jobOpening":opening,"executorActor":owner,"producerActor":producer,"eligibleReplayActors":eligible_replay_actors});
            jobs.push(job);
        }
        println!("{}", serde_json::json!({"genesis":series.genesis,"authorizedJobs":pending.len(),"jobs":jobs}));
        return Ok(());
    }
    let lease = fs::File::open(&root).map_err(error)?;
    misaka_palw_remote::monetary_material::try_exclusive_lease(&lease)
        .map_err(|why| error(format!("another miner series owns this outbox: {why}")))?;
    let manifest_digest = signing_journal::digest(&bytes)?;
    let bindings = pending.iter().map(|(assignment, miner, inputs, provider)| {
        Ok(serde_json::json!({
            "assignment": assignment, "minerPath": miner, "provider": provider,
            "registration": signing_journal::digest(&inputs.registration_bytes)?,
            "miner": signing_journal::digest(&inputs.miner_bytes)?,
            "signers": inputs.signer_bytes.as_ref().map(signing_journal::digest).transpose()?
        }))
    }).collect::<Result<Vec<_>, crate::CliError>>()?;
    signing_journal::retain(&root.join("miner-series-authority.json"),
        &serde_json::json!({"version":1, "genesis":series.genesis,
            "manifest":manifest_digest, "jobs":bindings, "cwd":std::env::current_dir().map_err(error)?}), 1 << 20)?;
    let mut resolved = HashSet::new();
    for (assignment, miner, inputs, provider) in pending {
        let dir = root.join(assignment.directory_name());
        fs::create_dir_all(&dir).map_err(error)?;
        fs::File::open(&root).and_then(|parent| parent.sync_all()).map_err(error)?;
        let output = dir.join("original.json");
        let failure_path = dir.join("expired.json");
        let expected_failure = serde_json::json!({"version":1, "genesis":series.genesis,
            "manifest":manifest_digest, "assignment":assignment, "outcome":"window_expired",
            "countsAsMissingCycle":true});
        if let Some(saved) = signing_journal::read::<serde_json::Value>(&failure_path, 4096)? {
            if saved != expected_failure { return Err(error("expired miner authority changed")); }
            println!("{}", saved);
            continue;
        }
        let result = mine_authorized_assignment(
            ctx,
            assignment,
            &miner,
            &dir.join("registration.json"),
            &output,
            inputs,
            Some((series.genesis, &mut resolved, checkpoint)),
        )
        .await;
        if let Err(e) = result {
            if e.code == crate::exit::PAID_WINDOW_EXPIRED {
                signing_journal::retain(&failure_path, &expected_failure, 4096)?;
                continue;
            }
            return Err(e);
        }
        if let Some(provider) = provider {
            super::panel_archive::upload(ctx, provider, &miner, &output, checkpoint).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_enforces_the_configured_daa_and_retains_hash_only_cli_input() {
        let hash = Hash64::default();
        let legacy: PaidCheckpointPin = hash.to_string().parse().unwrap();
        let studio: PaidCheckpointPin = format!("34:{hash}").parse().unwrap();
        assert_eq!(legacy.hash, studio.hash);
        assert!(legacy.check_daa(35).is_ok());
        assert!(studio.check_daa(34).is_ok());
        assert!(studio.check_daa(35).is_err());
        assert!(format!("bad:{hash}").parse::<PaidCheckpointPin>().is_err());
    }

    #[test]
    fn separate_producer_is_an_explicit_shared_exec_transport() {
        let id = Hash64::default();
        let valid = |shared, endpoint, isolated| {
            let job = serde_json::json!({"assignment":id,"request":"request","mine_request":"mine","shared_exec":shared,"producer_rpc":endpoint});
            serde_json::from_value::<Series>(serde_json::json!({"genesis":id,"assignments":[job]})).unwrap().validate(isolated).is_ok()
        };
        assert!(valid(true, "127.0.0.1:38130", true));
        assert!(!valid(false, "127.0.0.1:38130", true));
        assert!(!valid(true, " ", false));
        assert!(valid(true, "[::1]:38130", true));
        assert!(!valid(true, "localhost:38130", true));
        assert!(!valid(true, "192.0.2.1:38130", true));
        assert!(!valid(true, "127.0.0.1:0", true));
        assert!(valid(true, "192.0.2.1:38130", false));
    }

    #[test]
    fn series_rejects_repeated_assignment_even_with_another_request() {
        let id = Hash64::default();
        let parse = |jobs| serde_json::from_value::<Series>(serde_json::json!({"genesis":id,"assignments":jobs})).unwrap();
        let job = |assignment, request| serde_json::json!({"assignment":assignment,"request":request,"mine_request":"mine.json"});
        assert!(parse(vec![]).validate(false).is_err());
        assert!(parse(vec![job(id, "a"), job(id, "b")]).validate(false).is_err());
        assert!(parse(vec![job(id, "a"), job(Hash64::from_u64_word(1), "b")]).validate(false).is_ok());
    }
}
