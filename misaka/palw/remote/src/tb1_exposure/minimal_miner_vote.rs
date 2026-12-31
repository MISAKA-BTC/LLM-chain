//! Original owner accounting uses independently executed numerical facts.
use super::{
    common_keys::read_operator_seed,
    exec_input::registered_audit::replay_minimal_original_facts,
    gc2_panel_vote::worker_configuration_id,
    minimal_review_vote::{MinimalWorkerScopeV1, lock, optional_file},
    stable_import_epoch,
    successor_dealer::common::retain_once,
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    palw_fast_worker_v1::minimal_review::{OwnerScopeV1, owner_scope},
    palw_minimal_review_v1::{
        self as review,
        miner::{self, MinimalMinerAdmissionV1, MinimalMinerWorkV1},
    },
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{
    io,
    path::{Path, PathBuf},
};
pub mod successors;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MinimalMinerSettingsV2 {
    pub version: u16,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub owner: Hash64,
    pub leases: Vec<Hash64>,
    pub owner_seed: PathBuf,
    pub model: PathBuf,
}
#[derive(Clone, Debug)]
pub struct SignedMinerAdmissionV1 {
    pub claim: Hash64,
    pub offer: Hash64,
    pub payload: Vec<u8>,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn hash(b: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())
}
fn selected(native: &dyn ConsensusApi, tip: Hash64, epoch: u64, claim: Hash64) -> io::Result<Option<OwnerScopeV1>> {
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    let mut called = false;
    let mut value = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called || state.last_point().is_none_or(|point| point.block != tip) {
            return Err(invalid("owner source callback repeated or changed selected state"));
        }
        called = true;
        if state.minimal_review_miner_statement(claim)?.is_none() {
            value = owner_scope(state, claim)?;
        }
        Ok(())
    })?;
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(value)
}
fn statement(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    s: &OwnerScopeV1,
    facts: &CanonicalExecutionFactsV1,
) -> io::Result<MinimalMinerWorkV1> {
    let mut row = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        let checked = state.verify_retained_canonical_job_work(s.claim, facts)?;
        let source = checked.source();
        if source.registration_id != s.registration_id
            || source.claim != s.claim
            || source.network != s.network
            || source.profile != s.profile
        {
            return Err(invalid("owner accounting lost the actual immutable job"));
        }
        let value = MinimalMinerWorkV1 {
            version: review::VERSION,
            network: source.network,
            profile: source.profile,
            registration_id: source.registration_id,
            claim: source.claim,
            work_key: source.work_key,
            execution_contract: source.execution_contract,
            model: source.model,
            four_roots: source.four_roots,
            result_commitment: source.claim,
            miner_operator: s.miner_operator,
            work: checked.binding(),
        };
        value.check_node_work(&checked)?;
        row = Some(value);
        Ok(())
    })?;
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    row.ok_or(io::ErrorKind::WouldBlock.into())
}
pub use super::replay_slots::InstalledOwner;
fn replay(
    native: &dyn ConsensusApi,
    tip: Hash64,
    s: &OwnerScopeV1,
    model: PathBuf,
    authority: &MinimalWorkerScopeV1,
) -> io::Result<Option<CanonicalExecutionFactsV1>> {
    use super::replay_slots::{Cache, Next, Task};
    static CACHE: Cache<Option<CanonicalExecutionFactsV1>> = Cache::new();
    let key = (authority.binding, authority.worker_configuration, authority.import_epoch);
    let permit = match CACHE.poll(key, Task::Owner, |v| v.clone())? {
        Next::Ready(result) => return Ok(result),
        Next::Busy => return Ok(None),
        Next::Start(permit) => permit,
    };
    let Some(work) = native.palw_minimal_original_replay_work_v1(tip, s.claim)? else { return Ok(None) };
    if work.owner != s.owner
        || work.offer != s.offer
        || work.lease != s.lease
        || work.miner_operator != s.miner_operator
        || work.original_block != s.original_block
        || work.context.registration_id != s.registration_id
        || work.claim != s.claim
    {
        return Err(invalid("owner replay source changed"));
    }
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, authority.import_epoch)?;
    CACHE.launch(permit, key, "palw-owner-ccu-replay", move || replay_minimal_original_facts(&model, &work))?;
    Ok(None)
}
pub fn poll_local_miner_admission(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    claim: Hash64,
    root: &Path,
    authorize: &mut dyn FnMut(&MinimalWorkerScopeV1) -> io::Result<()>,
) -> io::Result<Option<SignedMinerAdmissionV1>> {
    let Some(profile) = params.palw_fast_final600 else { return Ok(None) };
    let Some(raw) = optional_file(&root.join("minimal-miner-worker.json"), 8192)? else { return Ok(None) };
    let cfg: MinimalMinerSettingsV2 = serde_json::from_slice(&raw)?;
    if cfg.version != 2
        || cfg.genesis != params.genesis.hash
        || cfg.profile != profile.id()
        || cfg.leases.is_empty()
        || cfg.leases.len() > 64
        || cfg.leases.iter().enumerate().any(|(i, id)| *id == Hash64::default() || cfg.leases[..i].contains(id))
    {
        return Err(invalid("owner accounting worker requires exact finite original leases"));
    }
    let epoch = stable_import_epoch(native).map_err(io::Error::other)?;
    let Some(scope) = selected(native, tip, epoch, claim)? else { return Ok(None) };
    if scope.profile != cfg.profile || kaspa_hashes::blake2b_512_address_payload(&scope.owner) != cfg.owner {
        return Ok(None);
    }
    let admitted_daa = native.get_header(tip).map_err(io::Error::other)?.daa_score.max(native.get_virtual_daa_score());
    // The sidecar expands only an exact lease lineage. Keep the old raw config
    // identity so every signature still consumes its original resident budget.
    let successor_permission = if cfg.leases.contains(&scope.lease) {
        None
    } else {
        let Some(permission) = successors::read(root, params, &cfg, &raw, &scope, admitted_daa)? else { return Ok(None) };
        if !permission.permits(native, tip, epoch, &scope)? {
            return Ok(None);
        }
        Some(permission)
    };
    let seed_path = root.join(&cfg.owner_seed);
    let directory = seed_path.parent().ok_or_else(|| invalid("owner seed lacks original journal directory"))?;
    let duty = hash(&borsh::to_vec(&(
        b"MISAKA/minimal-owner-duty/v2".as_slice(),
        cfg.genesis,
        cfg.profile,
        scope.registration_id,
        scope.owner,
    ))?);
    let name = format!("minimal-owner-{duty}");
    let _lock = lock(directory, &name)?;
    let maximum =
        profile.meter.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "owner canonical meter unavailable"))?.max_facts_bytes
            as usize
            + review::MAX_APPROVAL_BYTES
            + 12;
    let authority = MinimalWorkerScopeV1 {
        worker_configuration: worker_configuration_id(&raw),
        duty,
        binding: hash(&borsh::to_vec(&scope)?),
        worker_key: scope.owner,
        admitted_daa,
        tip,
        import_epoch: epoch,
        signed_bytes: maximum as u64,
    };
    authorize(&authority)?;
    if let Some(permission) = &successor_permission {
        permission.pin(directory)?;
    }
    let recheck = || -> io::Result<()> {
        if selected(native, tip, epoch, claim)?.as_ref() != Some(&scope) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(permission) = &successor_permission {
            if !permission.permits(native, tip, epoch, &scope)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(())
    };
    if let Some(payload) = optional_file(&directory.join(format!("{name}.admission")), maximum)? {
        let row = MinimalMinerAdmissionV1::decode(&payload, profile.meter.unwrap().max_facts_bytes)?;
        let expected = statement(native, tip, epoch, &scope, &row.facts)?;
        if miner::verify_miner_work(&row.signed_statement, &scope.owner)? != expected
            || optional_file(&directory.join(format!("{name}.intent")), review::MAX_APPROVAL_BYTES)?.as_deref()
                != Some(miner::miner_work_message(&expected).as_slice())
        {
            return Err(invalid("SigningStateUncertain: saved owner accounting differs from exact native job"));
        }
        recheck()?;
        return Ok(Some(SignedMinerAdmissionV1 { claim, offer: scope.offer, payload }));
    }
    let Some(facts) = replay(native, tip, &scope, root.join(&cfg.model), &authority)? else { return Ok(None) };
    recheck()?;
    let row = statement(native, tip, epoch, &scope, &facts)?;
    let message = miner::miner_work_message(&row);
    retain_once(directory, &format!("{name}.intent"), &message)?;
    let key = ml_dsa_87::generate_key_pair(read_operator_seed(&seed_path)?);
    if key.verification_key.as_slice() != scope.owner {
        return Err(invalid("owner signer differs from original registered job key"));
    }
    recheck()?;
    authorize(&authority)?;
    let signature = ml_dsa_87::sign(&key.signing_key, &message, miner::MINER_WORK_DOMAIN, [0; 32])
        .map_err(|_| invalid("owner accounting signing failed"))?;
    let signed_statement = [message.as_slice(), signature.as_slice()].concat();
    if miner::verify_miner_work(&signed_statement, &scope.owner)? != row {
        return Err(invalid("owner signature changed accounting statement"));
    }
    let payload = MinimalMinerAdmissionV1 { facts, signed_statement }.encode()?;
    if payload.len() > maximum {
        return Err(invalid("owner facts payload exceeds original finite bound"));
    }
    retain_once(directory, &format!("{name}.admission"), &payload)?;
    recheck()?;
    Ok(Some(SignedMinerAdmissionV1 { claim, offer: scope.offer, payload }))
}
