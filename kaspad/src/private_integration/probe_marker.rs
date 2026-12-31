//! One first-addition metadata transition, after the actual native DB owner
//! authenticated the configured adoption parent (or the adopted descriptor).
//! The receipt records local configuration intent, never consensus authority.
use super::{PRIVATE_PROBE_MARKER_V1, native_startup_v1::NativeStartupWitnessV1, private_probe_manifest};
use crate::{args::Args, palw_host_ledger::PalwHostFlockV1};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, gc2_input::sha256_reader, params::Params},
    palw_state_v2::PalwChainStateV2,
};
use kaspa_hashes::Hash;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const INTENT_FILE: &str = "rfc12-private-probe-minimal-transition-v1.json";
const LOCK_FILE: &str = "rfc12-private-probe-minimal-transition-v1.lock";
const MAX_MARKER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INTENT_BYTES: u64 = 4 * MAX_MARKER_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransitionPinsV1 {
    activation: Hash64,
    genesis: Hash64,
    prior_params: Hash,
    prior_schedule: Hash,
    prior_identity: Hash,
    next_params: Hash,
    next_schedule: Hash,
    next_identity: Hash,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransitionIntentV1 {
    version: u8,
    pins: TransitionPinsV1,
    prior_marker: String,
    prior_marker_sha256: String,
    next_marker: String,
    next_marker_sha256: String,
}

#[derive(Clone)]
struct ManifestPair {
    pins: TransitionPinsV1,
    prior: Value,
    next: Value,
}

struct FilePlan {
    directory: PathBuf,
    manifests: ManifestPair,
    intent: TransitionIntentV1,
    observed_intent: Option<Vec<u8>>,
}

/// Its private fields cannot be constructed from a caller-supplied JSON root
/// or an unvalidated descriptor. Only the checked startup witness makes it.
pub(super) struct MarkerTransitionPlanV1(FilePlan);

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn directory(args: &Args) -> Result<&Path, String> {
    args.appdir.as_deref().map(Path::new).ok_or_else(|| "missing private app directory".into())
}

fn digest(bytes: &[u8]) -> Result<String, String> {
    sha256_reader(bytes).map_err(|e| format!("cannot hash private marker metadata: {e}"))
}

fn read_optional(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot inspect {}: {e}", path.display())),
    };
    if !metadata.is_file() || metadata.len() > limit {
        return Err(format!("{} is not a bounded regular metadata file", path.display()));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} grew beyond its metadata bound", path.display()));
    }
    Ok(Some(bytes))
}

fn manifest(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("invalid private probe marker: {e}"))
}

fn manifests(config: &Config) -> Result<Option<ManifestPair>, String> {
    let Some(prior_params) = config.params.validated_isolated_minimal_predecessor_v1()? else { return Ok(None) };
    let activation = config
        .params
        .isolated_gc2_profile()
        .and_then(|p| p.minimal_activation())
        .ok_or("validated MinimalGC2 predecessor lost its descriptor")?;
    // Clone all Config inputs used by the existing manifest factory. Only the
    // three exact additions identified and validated in Params are removed.
    let mut prior_config = config.clone();
    prior_config.params = prior_params;
    let pins = TransitionPinsV1 {
        activation: activation.id().map_err(|e| e.to_string())?,
        genesis: config.params.genesis.hash,
        prior_params: prior_config.params.consensus_params_id(),
        prior_schedule: prior_config.params.consensus_schedule_id(),
        prior_identity: prior_config.params.consensus_identity_id(),
        next_params: config.params.consensus_params_id(),
        next_schedule: config.params.consensus_schedule_id(),
        next_identity: config.params.consensus_identity_id(),
    };
    if pins.prior_params == pins.next_params || pins.prior_identity != pins.next_identity {
        return Err("MinimalGC2 marker transition does not preserve its exact prior identity".into());
    }
    Ok(Some(ManifestPair { pins, prior: private_probe_manifest(&prior_config), next: private_probe_manifest(config) }))
}

fn check_intent(intent: &TransitionIntentV1, expected: &ManifestPair) -> Result<(), String> {
    if intent.version != 1
        || intent.pins != expected.pins
        || intent.prior_marker.len() as u64 > MAX_MARKER_BYTES
        || intent.next_marker.len() as u64 > MAX_MARKER_BYTES
        || digest(intent.prior_marker.as_bytes())? != intent.prior_marker_sha256
        || digest(intent.next_marker.as_bytes())? != intent.next_marker_sha256
        || manifest(intent.prior_marker.as_bytes())? != expected.prior
        || manifest(intent.next_marker.as_bytes())? != expected.next
    {
        return Err("private marker transition intent differs from its exact validated predecessor and successor".into());
    }
    Ok(())
}

fn inspect_files(directory: &Path, expected: &ManifestPair) -> Result<FilePlan, String> {
    let marker = read_optional(&directory.join(PRIVATE_PROBE_MARKER_V1), MAX_MARKER_BYTES)?;
    let observed_intent = read_optional(&directory.join(INTENT_FILE), MAX_INTENT_BYTES)?;
    let intent = if let Some(raw) = &observed_intent {
        let intent: TransitionIntentV1 =
            serde_json::from_slice(raw).map_err(|e| format!("invalid immutable private marker transition intent: {e}"))?;
        check_intent(&intent, expected)?;
        if marker.as_ref().is_some_and(|bytes| {
            bytes.as_slice() != intent.prior_marker.as_bytes() && bytes.as_slice() != intent.next_marker.as_bytes()
        }) {
            return Err("private probe marker is neither exact endpoint of its immutable transition intent".into());
        }
        intent
    } else {
        let bytes = marker.as_deref().ok_or("MinimalGC2 marker transition requires its existing exact predecessor marker")?;
        if manifest(bytes)? != expected.prior {
            return Err("private probe DB fingerprint/policy differs from the fully validated MinimalGC2 predecessor".into());
        }
        let prior_marker = String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?;
        let next_marker = serde_json::to_string_pretty(&expected.next).map_err(|e| e.to_string())?;
        let intent = TransitionIntentV1 {
            version: 1,
            pins: expected.pins.clone(),
            prior_marker_sha256: digest(prior_marker.as_bytes())?,
            next_marker_sha256: digest(next_marker.as_bytes())?,
            prior_marker,
            next_marker,
        };
        check_intent(&intent, expected)?;
        intent
    };
    Ok(FilePlan { directory: directory.to_path_buf(), manifests: expected.clone(), intent, observed_intent })
}

/// Before DB opening, permit only the exact full predecessor manifest or the
/// same transition's exact crash-recovery endpoints. This is read-only: a
/// configured but wrong adoption anchor cannot durably pin this directory.
pub(super) fn preflight_minimal_transition_v1(args: &Args, config: &Config) -> Result<bool, String> {
    let directory = directory(args)?;
    let Some(expected) = manifests(config)? else {
        if read_optional(&directory.join(INTENT_FILE), MAX_INTENT_BYTES)?.is_some() {
            return Err("a recorded MinimalGC2 marker transition cannot restart under its old configuration".into());
        }
        return Ok(false);
    };
    inspect_files(directory, &expected)?;
    Ok(true)
}

/// Invoked only inside the startup owner's checked native-state callback. The
/// surrounding reader authenticates this state's real retained post-root and
/// the cold-start owner authenticates the adopted descriptor's ancestry.
pub(super) fn validate_minimal_native_state_v1(params: &Params, state: &PalwChainStateV2) -> io::Result<()> {
    let Some(profile) = params.isolated_gc2_profile() else { return Ok(()) };
    let Some(value) = profile.minimal_activation() else { return Ok(()) };
    params
        .validated_isolated_minimal_predecessor_v1()
        .map_err(invalid)?
        .ok_or_else(|| invalid("native MinimalGC2 startup lost its validated predecessor"))?;
    state.check_gc2_protocol_profile(Some(profile))?;
    match state.gc2_minimal_activation()? {
        None => value.check_adoption_parent(state),
        Some(actual) if actual == value => Ok(()),
        Some(_) => Err(invalid("native startup changed the configured MinimalGC2 adoption")),
    }
}

/// Pure preparation after the one opaque, actual-native startup witness. The
/// process clock can validate its independent bounds before either commit.
pub(super) fn prepare_minimal_marker_transition_v1(
    args: &Args,
    config: &Config,
    witness: &NativeStartupWitnessV1,
) -> Result<Option<MarkerTransitionPlanV1>, String> {
    let directory = directory(args)?;
    let Some(expected) = manifests(config)? else {
        if read_optional(&directory.join(INTENT_FILE), MAX_INTENT_BYTES)?.is_some() {
            return Err("a recorded MinimalGC2 transition cannot be rolled back by startup".into());
        }
        return Ok(None);
    };
    if witness.genesis() != expected.pins.genesis
        || witness.consensus_params() != expected.pins.next_params
        || witness.consensus_schedule() != expected.pins.next_schedule
        || witness.minimal_activation_id() != Some(expected.pins.activation)
    {
        return Err("private marker transition is not the actual validated native startup configuration".into());
    }
    inspect_files(directory, &expected).map(|plan| Some(MarkerTransitionPlanV1(plan)))
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    File::open(directory).and_then(|file| file.sync_all()).map_err(|e| format!("cannot sync private marker directory: {e}"))
}

fn transition_lock(directory: &Path) -> Result<PalwHostFlockV1, String> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(directory.join(LOCK_FILE)).map_err(|e| format!("cannot open private marker transition lock: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("private marker transition lock is not a regular file".into());
    }
    PalwHostFlockV1::acquire(file).map_err(|e| format!("cannot lock private marker transition: {e}"))
}

fn retain_intent(directory: &Path, intent: &TransitionIntentV1) -> Result<(), String> {
    let path = directory.join(INTENT_FILE);
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    let raw = serde_json::to_vec_pretty(intent).map_err(|e| e.to_string())?;
    temporary
        .write_all(&raw)
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|e| format!("cannot sync private marker transition intent: {e}"))?;
    // A receipt is immutable. Another cooperating writer uses the same stable
    // lock; a non-cooperating writer can never be silently overwritten here.
    temporary
        .persist_noclobber(&path)
        .map_err(|e| format!("cannot exclusively retain private marker transition intent: {}", e.error))?;
    sync_directory(directory)
}

fn commit_file_plan(plan: FilePlan) -> Result<(), String> {
    let _lock = transition_lock(&plan.directory)?;
    let current = inspect_files(&plan.directory, &plan.manifests)?;
    if current.intent != plan.intent || (plan.observed_intent.is_some() && current.observed_intent != plan.observed_intent) {
        return Err("private marker metadata changed after actual native startup validation".into());
    }
    if current.observed_intent.is_none() {
        retain_intent(&plan.directory, &plan.intent)?;
    }
    // Recheck after publishing the immutable intent, before replacing the
    // current marker. Only the two exact endpoints (or the recoverable missing
    // current marker) are valid. Keep unrelated files entirely outside this.
    let ready = inspect_files(&plan.directory, &plan.manifests)?;
    if ready.intent != plan.intent || ready.observed_intent.is_none() {
        return Err("private marker intent changed before atomic replacement".into());
    }
    let marker = plan.directory.join(PRIVATE_PROBE_MARKER_V1);
    if read_optional(&marker, MAX_MARKER_BYTES)?.as_deref() == Some(plan.intent.next_marker.as_bytes()) {
        // A previous process may have renamed the marker and died before the
        // directory sync. Finish that durability step on an exact retry too.
        return sync_directory(&plan.directory);
    }
    let mut temporary = tempfile::NamedTempFile::new_in(&plan.directory).map_err(|e| e.to_string())?;
    temporary
        .write_all(plan.intent.next_marker.as_bytes())
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|e| format!("cannot sync next private probe marker: {e}"))?;
    temporary.persist(&marker).map_err(|e| format!("cannot atomically replace private probe marker: {}", e.error))?;
    sync_directory(&plan.directory)
}

/// Called before any worker starts, only after both native and local clock
/// read-only validations succeeded. An intent alone never reports adoption.
pub(super) fn commit_minimal_marker_transition_v1(plan: MarkerTransitionPlanV1) -> Result<(), String> {
    commit_file_plan(plan.0)
}

#[cfg(test)]
mod tests;
