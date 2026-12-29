//! Cold-start handoff only. The retained reader can never publish the new
//! issuer. Its replacement must reopen the same VERIFIED database and
//! authenticate the archive and committed handoff before acquiring a lease.
use super::*;
use crate::model::stores::gc2_bootstrap::trust::{self, CUSTODY, Gc2Profile, HEAD, HEALTHY, Input, OBSERVED};
use std::{collections::HashMap, io::Write, sync::Arc};

mod interrupted;

type Properties = HashMap<Vec<u8>, Vec<u8>>;
const HANDOFF: &[u8] = b"gc2/t13/trust/recovery/v1";
const VERIFIED: &[u8] = b"gc2/recovery/verified/v1";
const PROTECTED: &[u8] = b"gc2/t13/trust/protected/v1";

// A separate, explicit pin in the operator inventory. Requesting review
// alone is read-only, even if all independent checks succeed.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Adoption {
    record_sha256: String,
    archive: PathBuf,
}

impl Request {
    pub(crate) fn archive(&self) -> Option<&Path> {
        self.adopt.as_ref().map(|a| a.archive.as_path())
    }

    fn destination(&self, evidence: &Path) -> io::Result<&Path> {
        let adoption = self.adopt.as_ref().ok_or_else(|| invalid("explicit operator recovery pin required"))?;
        let path = &adoption.archive;
        if adoption.record_sha256 != self.sha256
            || self.sha256.len() != 64
            || path == evidence
            || path.parent() != evidence.parent()
            || !fs::symlink_metadata(path)?.is_dir()
            || path.canonicalize()? != *path
        {
            return Err(invalid("recovery needs the exact record and a separate canonical sibling archive"));
        }
        Ok(path)
    }
}

#[derive(Debug)]
pub(in crate::model::stores::gc2_bootstrap::trust) struct Archive {
    old: Arc<Guard>,
    originals: sources::Sources,
    pub(in crate::model::stores::gc2_bootstrap::trust) original_end_ms: u64,
}

impl Archive {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn confirm(&self) -> io::Result<()> {
        let input = self.old.review.as_ref().ok_or_else(|| invalid("missing retained archive"))?;
        self.originals.confirm(&self.old, input, self.old.approval(input)?)
    }
}

pub(in crate::model::stores::gc2_bootstrap::trust) fn archived(
    params: &Params,
    input: &Input,
    profile: Gc2Profile,
    post_activation: bool,
    current: ManifestV1,
) -> io::Result<Option<Archive>> {
    let Some(request) = &input.recovery_review else { return Ok(None) };
    if request.adopt.is_none() {
        return Ok(None);
    }
    let evidence = request.destination(&input.evidence)?.join("original");
    if profile.public_activation_id().is_some()
        || read(&input.evidence.join(companion::OWNER))? != current
        || read(&evidence.join(companion::OWNER))?.digest()? != current.previous
    {
        return Err(invalid("recovery archive or installed issuer mismatch"));
    }
    // The stopped_predecessor branch must consume this input. Never
    // recursively treat a replacement for the archive as another handoff.
    let previous = Input {
        manifest: input.manifest.clone(),
        evidence,
        operator_digest: input.operator_digest,
        recovery_review: Some(request.clone()),
        notice_archive: None,
    };
    if stopped_predecessor(&previous, trust::release(params)?.ok_or_else(|| invalid("missing installed release"))?)?.is_none() {
        return Err(invalid("archive is not the stopped predecessor"));
    }
    let old = trust::check_input(params, Some(&previous), profile, post_activation)?
        .ok_or_else(|| invalid("missing archived recovery guard"))?;
    if old.corrected.is_none() || !old.is_held() {
        return Err(invalid("missing archived stopped custody"));
    }
    let originals = sources::Sources::capture(&old, request, old.approval(request)?)?;
    let original_end_ms = old.approval(request)?.original_end_ms;
    Ok(Some(Archive { old, originals, original_end_ms }))
}

#[cfg(unix)]
fn identity(path: &Path) -> io::Result<[(u64, u64); 3]> {
    use std::os::unix::fs::MetadataExt;
    let marker = if path.join(HEALTHY).try_exists()? { HEALTHY } else { "stopped-v1" };
    let mut result = [(0, 0); 3];
    for (slot, name) in result.iter_mut().zip([path.to_owned(), path.join(companion::OWNER), path.join(marker)]) {
        let stat = fs::symlink_metadata(name)?;
        if stat.is_symlink() {
            return Err(invalid("linked recovery custody"));
        }
        *slot = (stat.dev(), stat.ino());
    }
    Ok(result)
}

#[cfg(not(unix))]
fn identity(_: &Path) -> io::Result<[(u64, u64); 3]> {
    Err(io::ErrorKind::Unsupported.into())
}

fn receipt(input: &Request, from: ManifestV1, to: ManifestV1, props: &Properties, old: &Path, new: &Path) -> io::Result<Vec<u8>> {
    let owner = props.get(VERIFIED).ok_or_else(|| invalid("missing recovery owner"))?;
    let archive = input.archive().ok_or_else(|| invalid("missing operator recovery archive"))?;
    borsh::to_vec(&(
        owner,
        from.digest()?,
        to.digest()?,
        &input.sha256,
        &input.generation_sha256,
        archive.as_os_str().as_encoded_bytes(),
        identity(old)?,
        identity(new)?,
    ))
}

impl Guard {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn verify_handoff(&self, props: &Properties) -> io::Result<()> {
        let Some(archive) = &self.archived else {
            return if props.contains_key(HANDOFF) {
                Err(invalid("restore the explicit recovery record and archive"))
            } else {
                Ok(())
            };
        };
        let old = &archive.old;
        archive.confirm()?;
        let input = old.review.as_ref().ok_or_else(|| invalid("missing archived recovery request"))?;
        let approved = old.approval(input)?;
        if props.get(HANDOFF) != Some(&receipt(input, old.manifest, self.manifest, props, &old.evidence, &self.evidence)?)
            || props.get(HEAD) != Some(&borsh::to_vec(&self.manifest)?)
            || props.get(CUSTODY).map(Vec::as_slice) != Some(self.evidence.as_os_str().as_encoded_bytes())
            || input.destination(&self.evidence)?.join("original") != old.evidence
            || !approved.local_handoff
            || approved.corrected != self.release
            || read(&self.evidence.join(companion::OWNER))? != self.manifest
        {
            return Err(invalid("recovered issuer does not match durable publication"));
        }
        trust::check_chain(props, self.manifest)?;
        let originals = sources::Sources::capture(old, input, approved)?;
        let (target, export) = approved.check(old, input)?;
        if target != self.manifest
            || read(&old.source)? != target
            || !approved.causes.iter().all(|item| item.name.starts_with("conflicting-manifest-"))
        {
            return Err(invalid("archive no longer describes a resolved distribution conflict"));
        }
        payments::independent(approved)?.recompute(old.manifest, target, export.block)?;
        old.with_drained_writers(|| originals.confirm(old, input, approved))
    }
}

fn stage_files(archive: &Path, target: ManifestV1) -> io::Result<PathBuf> {
    if fs::read_dir(archive)?.next().is_some() {
        return Err(invalid("recovery archive already occupied"));
    }
    let path = archive.join("staged");
    fs::create_dir(&path)?;
    for (name, bytes) in [(companion::OWNER, borsh::to_vec(&target)?), (HEALTHY, target.genesis.as_byte_slice().to_vec())] {
        let mut f = fs::File::options().write(true).create_new(true).open(path.join(name))?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::File::open(&path)?.sync_all()?;
    fs::File::open(archive)?.sync_all()?;
    Ok(path)
}

fn install(evidence: &Path, archive: &Path, staged: &Path, moved: bool) -> io::Result<()> {
    let parent = fs::File::open(evidence.parent().ok_or_else(|| invalid("missing custody parent"))?)?;
    let directory = fs::File::open(archive)?;
    let original = archive.join("original");
    if !moved {
        interrupted::absent(&original)?;
        fs::rename(evidence, &original)?;
    }
    if !fs::symlink_metadata(&original)?.is_dir() {
        return Err(invalid("lost stopped predecessor before installing replacement"));
    }
    directory.sync_all()?;
    parent.sync_all()?;
    interrupted::absent(evidence)?;
    fs::rename(staged, evidence)?;
    parent.sync_all()?;
    directory.sync_all()
}

pub(crate) fn recovering(params: &Params) -> io::Result<bool> {
    Ok(trust::guard(params)?.is_some_and(|g| g.archived.is_some() || g.review.as_ref().is_some_and(|r| r.adopt.is_some())))
}

/// Only the factory invokes this after the native cold-open checks and
/// before any worker starts. No filesystem-only retry can authorize release.
pub(crate) fn adopt(
    params: &Params,
    native: &dyn ConsensusApi,
    before: &Properties,
    commit: impl FnOnce(&mut dyn FnMut(&mut Properties) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<bool> {
    let Some(old) = trust::guard(params)? else { return Ok(false) };
    if old.archived.is_some() && !old.is_held() {
        let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        let cut = publication(native)?;
        continuity([old.manifest.block, cut.tip], |a, b| native.palw_gc2_checked_ancestor_v1(a, b))?;
        let mut visited = false;
        native.palw_tb1_read_schedule_state(cut.tip, cut.tip, &mut |state| {
            if visited
                || state.last_point().map(|p| p.block) != Some(cut.tip)
                || state.gc2_consensus_fault_receipt(profile.id())?.is_some()
            {
                return Err(invalid("recovered generation has a pending consensus fault or changed history"));
            }
            visited = true;
            Ok(())
        })?;
        if !visited {
            return Err(invalid("missing recovered selected history"));
        }
        confirm_publication(cut, publication(native)?)?;
    }
    let Some(input) = &old.review else { return Ok(false) };
    if input.adopt.is_none() {
        return Ok(false);
    }
    if old.corrected.is_none() || params.isolated_gc2_profile().is_none_or(|p| p.public_activation_id().is_some()) {
        return Err(invalid("only an installed corrected isolated issuer may adopt"));
    }
    let resuming = old.pending_handoff(before)?;
    let destination = old.interrupted_destination.as_deref().unwrap_or(&old.evidence);
    let archive = input.destination(destination)?;
    let directory = fs::File::open(archive)?;
    let approved = old.approval(input)?;
    if !approved.local_handoff {
        return Err(invalid("independent record approved for review only"));
    }
    let sources = sources::Sources::capture(old, input, approved)?;
    old.replay_selected(params, native, |target, authenticated, cut| {
        trust::mounted::same(&directory, archive)?;
        let window = super::super::super::VERIFIED
            .get()
            .and_then(|v| v.window.as_ref())
            .ok_or_else(|| invalid("missing original recovery window"))?;
        let (origin, end) = window.bounds();
        let now = super::super::super::freshness::now_ms()?;
        if now < origin {
            return Err(invalid("recovery window has not started"));
        }
        old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
        let staged = if resuming { archive.join("staged") } else { stage_files(archive, target)? };
        confirm_publication(cut, publication(native)?)?;

        sources.confirm(old, input, approved)?;
        commit(&mut |props| {
            if resuming {
                if &*props != before
                    || !old.pending_handoff(props)?
                    || props.get(PROTECTED).map(Vec::as_slice) != Some(authenticated.to_le_bytes().as_slice())
                    || props.get(HEAD) != Some(&borsh::to_vec(&target)?)
                    || native.palw_producer_read_generation_v1() != Some(cut.generation)
                {
                    return Err(invalid("interrupted handoff changed during native replay"));
                }
                sources.confirm(old, input, approved)?;
                return Ok(());
            }
            if props.contains_key(HANDOFF)
                || !trust::held_reader(params, props)?
                || props.contains_key(&trust::key(target.generation))
                || target.transition(Some(&old.manifest))? != Decision::Update
            {
                return Err(invalid("recovery requires the unmodified stopped owner"));
            }
            let raw = borsh::to_vec(&target)?;
            let record = receipt(input, old.manifest, target, props, &old.evidence, &staged)?;
            let now = super::super::super::freshness::now_ms()?;
            old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
            sources.confirm(old, input, approved)?;
            if native.palw_producer_read_generation_v1() != Some(cut.generation) {
                return Err(invalid("recovery publication changed before the durable handoff"));
            }
            props.insert(HANDOFF.to_vec(), record);
            props.insert(OBSERVED.to_vec(), now.to_le_bytes().to_vec());
            props.insert(PROTECTED.to_vec(), authenticated.to_le_bytes().to_vec());
            props.insert(trust::key(target.generation), raw.clone());
            props.insert(HEAD.to_vec(), raw);
            trust::check_chain(props, target)
        })?;
        // An interrupted batch or either interrupted rename leaves no
        // publishing process. Never repair missing custody from a side file.
        trust::mounted::same(&directory, archive)?;
        sources.confirm(old, input, approved)?;
        let now = super::super::super::freshness::now_ms()?;
        old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
        confirm_publication(cut, publication(native)?)?;
        install(destination, archive, &staged, old.interrupted_destination.is_some())
    })?;
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::super::tests::local;
    use super::*;

    pub(super) fn request(path: &Path, target: ManifestV1) -> Request {
        Request {
            network: target.network.to_string(),
            operator_digest: target.digest().unwrap(),
            record: path.join("record"),
            generation: path.join("generation"),
            manifest: path.join("manifest"),
            generation_sha256: "bb".repeat(32),
            sha256: "aa".repeat(32),
            paid: Hash64::from_u64_word(51),
            adopt: None,
        }
    }

    #[test]
    fn review_without_matching_explicit_record_and_empty_sibling_cannot_stage() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let guard = local(&root);
        let mut r = request(&root, guard.manifest);
        let evidence = root.join("custody");
        let archive = root.join("archive");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&archive).unwrap();
        assert!(r.destination(&evidence).is_err());
        r.adopt = Some(Adoption { record_sha256: "cc".repeat(32), archive: archive.clone() });
        assert!(r.destination(&evidence).is_err());
        r.adopt.as_mut().unwrap().record_sha256 = r.sha256.clone();
        assert!(r.destination(&archive).is_err());
        assert_eq!(r.destination(&evidence).unwrap(), &archive);
        fs::write(archive.join("original"), b"retained").unwrap();
        assert!(stage_files(&archive, guard.manifest).is_err());
        assert_eq!(fs::read(archive.join("original")).unwrap(), b"retained");
        assert!(!archive.join("staged").exists());
    }

    #[test]
    fn cold_handoff_preserves_the_drained_original_and_binds_both_physical_owners() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let evidence = root.join("custody");
        let archive = root.join("archive");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&archive).unwrap();
        let g = local(&evidence);
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        let prior = g.manifest;
        let conflicting = ManifestV1 { expires_ms: 19, ..prior };
        let cause = format!("conflicting-manifest-{}", conflicting.digest().unwrap());
        g.stop_conflict(prior, conflicting).unwrap();
        let target = ManifestV1 { generation: 2, previous: g.operator, ..prior };
        let mut input = request(&root, target);
        input.adopt = Some(Adoption { record_sha256: input.sha256.clone(), archive: archive.clone() });
        let staged = stage_files(&archive, target).unwrap();
        assert_eq!(read(&evidence.join(companion::OWNER)).unwrap(), prior);
        // The staged files cannot masquerade as a live publication lease.
        fs::File::open(staged.join(companion::OWNER)).unwrap().try_lock_shared().unwrap();
        let mut props = Properties::new();
        assert!(receipt(&input, prior, target, &props, &evidence, &staged).is_err());
        props.insert(VERIFIED.to_vec(), b"physical owner".to_vec());
        let record = receipt(&input, prior, target, &props, &evidence, &staged).unwrap();
        props.insert(HANDOFF.to_vec(), record.clone());
        assert!(g.verify_handoff(&props).is_err());
        g.with_drained_writers(|| install(&evidence, &archive, &staged, false)).unwrap();
        let old = archive.join("original");
        assert_eq!(fs::read(old.join(cause)).unwrap(), borsh::to_vec(&(prior, conflicting)).unwrap());
        assert!(old.join("stopped-v1").is_file());
        assert!(!old.join(HEALTHY).exists());
        assert!(g.permit().is_err());
        assert_eq!(read(&evidence.join(companion::OWNER)).unwrap(), target);
        let reread = |p: &Properties| receipt(&input, prior, target, p, &old, &evidence).unwrap();
        assert_eq!(reread(&props), record);
        let mut other = props.clone();
        other.insert(VERIFIED.to_vec(), b"different owner".to_vec());
        assert_ne!(reread(&other), record);
        let path = evidence.join(companion::OWNER);
        fs::rename(&path, root.join("retired")).unwrap();
        fs::write(path, borsh::to_vec(&target).unwrap()).unwrap();
        assert_ne!(reread(&props), record);
    }
}
