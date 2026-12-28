//! Local bootstrap policy. No entry in RELEASES is synthesized from the
//! inventory, peers, management votes or a supplied profile.
use super::{Gc2Profile, Hash64, Params, invalid, unavailable};
use kaspa_consensus_core::{
    palw_gc2::court_v3::notice::VerifiedNotice,
    pq_accounts::trust_anchor::{DAY_MS, Decision, ManifestV1, Release},
};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const RELEASES: &[Release] = &[];
const CUSTODY: &[u8] = b"gc2/t13/trust/custody/v1";
const OBSERVED: &[u8] = b"gc2/t13/trust/utc/v1";
const HEAD: &[u8] = b"gc2/t13/trust/head/v1";

fn release(params: &Params) -> Option<Release> {
    RELEASES.iter().find(|r| r.network == params.net && r.genesis == params.genesis.hash).copied()
}

/// The separately pinned operator inventory names an immutable Borsh
/// file and an existing local evidence directory, outside the chain DB.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    pub(super) manifest: PathBuf,
    operator_digest: Hash64,
    pub(super) evidence: PathBuf,
}

fn read(path: &Path) -> io::Result<ManifestV1> {
    if !path.is_absolute() || !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("expected a regular absolute bootstrap manifest"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(2049).read_to_end(&mut bytes)?;
    ManifestV1::decode(&bytes)
}

#[derive(Debug)]
struct Clock {
    high_water: u64,
    last_check: Instant,
    authenticated: Option<u64>,
}

#[derive(Debug)]
pub(super) struct Guard {
    pub(super) manifest: ManifestV1,
    release: Release,
    operator: Hash64,
    source: PathBuf,
    evidence: PathBuf,
    clock: Mutex<Clock>,
    held: AtomicBool,
}

pub(super) fn check_input(
    params: &Params,
    input: Option<&Input>,
    profile: Gc2Profile,
    post_activation: bool,
) -> io::Result<Option<Arc<Guard>>> {
    let Some(release) = release(params) else {
        return if input.is_none() { Ok(None) } else { Err(invalid("no approved bootstrap contract for this network")) };
    };
    let input = input.ok_or_else(|| unavailable("missing independently pinned bootstrap manifest"))?;
    if !post_activation || release.params != params.consensus_params_id() || profile.manifest().genesis != release.genesis {
        return Err(invalid("bootstrap checkpoint requires its exact staged profile"));
    }
    let manifest = read(&input.manifest)?;
    manifest.check_pins(release, input.operator_digest)?;
    let evidence = input.evidence.canonicalize()?;
    if evidence != input.evidence || !evidence.is_dir() || input.manifest.starts_with(&evidence) {
        return Err(invalid("independent local bootstrap custody directory required"));
    }
    let now = super::freshness::now_ms()?;
    let guard = Guard {
        manifest,
        release,
        operator: input.operator_digest,
        source: input.manifest.clone(),
        evidence,
        clock: Mutex::new(Clock { high_water: now, last_check: Instant::now(), authenticated: None }),
        held: AtomicBool::new(false),
    };
    // The entire directory is reserved for unresolved evidence. Unknown
    // files, incomplete writes and unreadable records never clear a stop.
    if fs::read_dir(&guard.evidence)?.next().is_some() {
        guard.held.store(true, Ordering::Release);
    }
    Ok(Some(Arc::new(guard)))
}

impl Guard {
    fn stop(&self, reason: &str, evidence: &[u8]) -> io::Result<()> {
        self.held.store(true, Ordering::Release);
        let path = self.evidence.join(reason);
        let mut file = match File::options().create_new(true).write(true).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::symlink_metadata(&path)?.is_file()
                    && fs::metadata(&path)?.len() == evidence.len() as u64
                    && fs::read(path)? == evidence
                {
                    return Ok(());
                }
                return Err(invalid("conflicting safety record; retain both originals"));
            }
            Err(e) => return Err(e),
        };
        file.write_all(evidence)?;
        file.sync_all()?;
        File::open(&self.evidence)?.sync_all()
    }

    fn ready(&self, bootstrap: bool, original_end: u64, observed: Option<u64>) -> io::Result<()> {
        if self.held.load(Ordering::Acquire) {
            return Err(unavailable("local bootstrap protection stop"));
        }
        let mut clock = self.clock.lock().map_err(|_| unavailable("bootstrap clock unavailable"))?;
        if clock.last_check.elapsed() >= Duration::from_millis(DAY_MS) {
            match read(&self.source) {
                Ok(row) if row == self.manifest => clock.last_check = Instant::now(),
                Ok(row) if row.generation == self.manifest.generation => {
                    self.stop("conflicting-manifest", &borsh::to_vec(&row)?)?;
                    return Err(unavailable("conflicting local bootstrap manifest"));
                }
                _ if bootstrap => return Err(unavailable("recheck the bootstrap distribution before adoption")),
                _ => (), // Never invalidate continuously checked ledger history on expiry.
            }
        }
        if bootstrap {
            let now = super::freshness::now_ms()?;
            if now < clock.high_water || now < self.manifest.issued_ms || now >= self.manifest.expires_ms || now >= original_end {
                return Err(unavailable("bootstrap clock regressed or release expired"));
            }
            if let Some(ms) = observed.or(clock.authenticated) {
                self.manifest.bootstrap_until(ms, now, clock.high_water, original_end)?;
                clock.authenticated = Some(ms);
            }
            clock.high_water = now;
        }
        Ok(())
    }
}

fn guard(params: &Params) -> io::Result<Option<&'static Guard>> {
    let Some(release) = release(params) else { return Ok(None) };
    let guard = super::VERIFIED
        .get()
        .and_then(|proof| proof.anchor.as_deref())
        .ok_or_else(|| unavailable("bootstrap release has no checked operator pin"))?;
    if guard.release != release || release.params != params.consensus_params_id() || guard.operator != release.digest {
        return Err(unavailable("bootstrap release changed"));
    }
    Ok(Some(guard))
}

pub(crate) fn candidate(params: &Params) -> io::Result<Option<ManifestV1>> {
    Ok(guard(params)?.map(|g| g.manifest))
}

pub(crate) fn ready(params: &Params, bootstrap: bool) -> io::Result<bool> {
    let Some(guard) = guard(params)? else { return Ok(false) };
    let window = super::VERIFIED.get().and_then(|p| p.window.as_ref()).ok_or_else(|| unavailable("missing bootstrap window"))?;
    guard.ready(bootstrap, window.bounds().1, None)?;
    Ok(true)
}

pub(super) fn checked_time(params: &Params, ms: u64) -> io::Result<()> {
    let Some(guard) = guard(params)? else { return Ok(()) };
    let window = super::VERIFIED.get().and_then(|p| p.window.as_ref()).ok_or_else(|| unavailable("missing bootstrap window"))?;
    guard.ready(true, window.bounds().1, Some(ms))
}

fn key(generation: u64) -> Vec<u8> {
    [b"gc2/t13/trust/manifest/v1/".as_slice(), &generation.to_le_bytes()].concat()
}

/// These properties are committed in the existing VERIFIED management
/// batch, together with the physical DB owner. Never switch a side file.
pub(crate) fn stage(
    params: &Params,
    props: &mut HashMap<Vec<u8>, Vec<u8>>,
    reopening: bool,
    mut ancestry: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    let Some(guard) = guard(params)? else {
        if props.contains_key(HEAD) {
            return Err(unavailable("restore the original pinned release"));
        }
        return Ok(());
    };
    let m = guard.manifest;
    let prior = props.get(HEAD).map(|bytes| ManifestV1::decode(bytes)).transpose()?;
    let custody = guard.evidence.as_os_str().as_encoded_bytes();
    if let Some(old) = prior {
        if props.get(CUSTODY).map(Vec::as_slice) != Some(custody) {
            return Err(unavailable("bootstrap evidence location changed"));
        }
        let high_water = props
            .get(OBSERVED)
            .and_then(|v| v.as_slice().try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or_else(|| unavailable("missing bootstrap clock record"))?;
        if super::freshness::now_ms()? < high_water {
            return Err(unavailable("bootstrap UTC moved backwards across restart"));
        }
        if props.get(&key(old.generation)) != props.get(HEAD) {
            return Err(invalid("missing retained bootstrap original"));
        }
        if old.generation == m.generation && old != m {
            guard.stop("conflicting-generation", &borsh::to_vec(&old)?)?;
            return Err(invalid("same generation has two pinned originals"));
        }
    }
    let decision = m.transition(prior.as_ref())?;
    if reopening && decision != Decision::Resume {
        return Err(unavailable("bootstrap record does not match the restored owner"));
    }
    if decision == Decision::Update
        && let Some(old) = prior
        && !ancestry(old.block, m.block)?
    {
        return Err(unavailable("cannot demonstrate protected continuity; retrieve archival history"));
    }
    if reopening {
        let header = props
            .get(b"gc2/t13/trust/protected/v1".as_slice())
            .and_then(|v| v.as_slice().try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or_else(|| unavailable("missing authenticated bootstrap clock on reopen"))?;
        checked_time(params, header)?;
    } else {
        guard.ready(true, u64::MAX, None)?;
        let clock = guard.clock.lock().map_err(|_| unavailable("missing bootstrap clock"))?;
        let Some(authenticated) = clock.authenticated else {
            return Err(unavailable("missing verified protected header timestamp"));
        };
        props.insert(CUSTODY.to_vec(), custody.to_vec());
        props.insert(OBSERVED.to_vec(), clock.high_water.to_le_bytes().to_vec());
        props.insert(b"gc2/t13/trust/protected/v1".to_vec(), authenticated.to_le_bytes().to_vec());
        let raw = borsh::to_vec(&m)?;
        if props.get(&key(m.generation)).is_some_and(|old| *old != raw) {
            return Err(invalid("existing bootstrap generation would be overwritten"));
        }
        props.insert(key(m.generation), raw.clone());
        props.insert(HEAD.to_vec(), raw);
    }
    Ok(())
}

/// Only a locally authenticated notice reaches this boundary. A peer
/// error cannot acquire a stop capability. Preserve every distinct cause.
pub fn stop_notice(params: &Params, notice: &VerifiedNotice<'_>, obligations: Hash64, paid: Hash64) -> io::Result<()> {
    let guard = guard(params)?.ok_or_else(|| unavailable("no adopted release for Court notice"))?;
    let profile = params.isolated_gc2_profile().ok_or_else(|| invalid("no matching GC2 profile"))?;
    if notice.genesis() != params.genesis.hash
        || notice.network() != profile.manifest().network
        || notice.profile() != profile.id()
        || notice.checkpoint() != guard.release.digest
    {
        return Err(invalid("notice outside independently fixed bootstrap scope"));
    }
    guard.held.store(true, Ordering::Release);
    let evidence =
        borsh::to_vec(&(guard.manifest, notice.cause_id(), notice.branch(), notice.position(), obligations, paid, notice.source()))?;
    guard.stop(&format!("notice-{}", notice.cause_id()), &evidence)
}
