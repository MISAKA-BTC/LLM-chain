//! A later ordinary adoption does not reissue the recovery receipt. Keep
//! its exact first physical issuer and stopped predecessor, and bind the
//! new physical owner to the uninterrupted manifest chain in the same batch.
use super::*;
use std::fs::File;

pub(super) const CONTINUITY: &[u8] = b"gc2/t13/trust/recovered-successor/v1";
use companion::recovery::RETAINED;

type Physical = (u64, u64);
type Link = (Vec<u8>, Vec<u8>, Hash64, Physical, Physical);

#[cfg(unix)]
fn physical(path: &Path) -> io::Result<Physical> {
    use std::os::unix::fs::MetadataExt;
    let stat = fs::symlink_metadata(path)?;
    if !stat.is_file() {
        return Err(invalid("missing regular recovered issuer"));
    }
    Ok((stat.dev(), stat.ino()))
}
#[cfg(not(unix))]
fn physical(_: &Path) -> io::Result<Physical> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn pending(root: &Path, m: ManifestV1) -> io::Result<PathBuf> {
    Ok(root.join(format!("pending-issuer-{}", m.digest()?)))
}

pub(super) fn head(props: &Properties) -> io::Result<ManifestV1> {
    ManifestV1::decode(props.get(HEAD).ok_or_else(|| invalid("missing recovered head"))?)
}

pub(super) fn verified(props: &Properties) -> io::Result<&[u8]> {
    props
        .get(VERIFIED)
        .map(Vec::as_slice)
        .filter(|v| (73..=200).contains(&v.len()))
        .ok_or_else(|| invalid("missing recovered physical owner"))
}

// Legacy rows begin with the Borsh length of the original owner (73..=200).
// Use a disjoint local tag so truncating the new row cannot remove just the clock.
const TIMED: u8 = 2;

fn decode_link(raw: &[u8]) -> io::Result<(Link, Option<history::Adopted>)> {
    match raw.split_first() {
        Some((&TIMED, rest)) if raw.len() <= 529 => {
            let (clock, link) = borsh::from_slice(rest)?;
            Ok((link, Some(clock)))
        }
        _ if raw.len() <= 512 => Ok((borsh::from_slice(raw)?, None)),
        _ => Err(invalid("oversized recovery continuity record")),
    }
}

fn encode_link(link: Link, clock: Option<history::Adopted>) -> io::Result<Vec<u8>> {
    match clock {
        Some(clock) => borsh::to_vec(&(TIMED, clock, link)),
        None => borsh::to_vec(&link),
    }
}

struct Origin {
    owner: Vec<u8>,
    bindings: Option<(Physical, Physical)>,
    clock: Option<history::Adopted>,
}

fn origin(props: &Properties, target: ManifestV1, current: ManifestV1) -> io::Result<Origin> {
    let owner = verified(props)?;
    match props.get(CONTINUITY) {
        None if current == target => Ok(Origin { owner: owner.to_vec(), bindings: None, clock: Some(history::Adopted::read(props)?) }),
        Some(raw) if current.generation > target.generation => {
            let ((original, active, pin, prior, installed), clock) = decode_link(raw)?;
            if active != owner
                || prior == installed
                || pin != current.digest()?
                || !(73..=200).contains(&original.len())
                || original == active
            {
                return Err(invalid("recovered successor publication differs from the active owner"));
            }
            Ok(Origin { owner: original, bindings: Some((prior, installed)), clock })
        }
        _ => Err(invalid("missing or premature recovered successor binding")),
    }
}

pub(super) fn record(
    before: &Properties,
    after: &mut Properties,
    target: ManifestV1,
    evidence: &Path,
    archive: &Path,
) -> io::Result<()> {
    let prior = head(before)?;
    let next = head(after)?;
    let prior_owner = verified(before)?;
    let next_owner = verified(after)?;
    let Origin { owner: original, bindings: previous, clock } = origin(before, target, prior)?;
    if next.transition(Some(&prior))? != Decision::Update
        || before.get(HANDOFF).is_none()
        || before.get(HANDOFF) != after.get(HANDOFF)
        || before.get(CONTINUITY) != after.get(CONTINUITY)
        || prior_owner == next_owner
        || original == next_owner
        || trust::custody_entry(before)? != trust::custody_entry(after)?
    {
        return Err(invalid("recovered adoption must bind a distinct direct successor"));
    }
    let path = evidence.join(companion::OWNER);
    let id = physical(&path)?;
    if previous.is_some_and(|(_, expected)| id != expected) || read(&path)? != prior {
        return Err(invalid("successor may not replace a different issuer"));
    }
    let staged = pending(archive, next)?;
    staging::prepare_issuer(&staged, next)?;
    let row = encode_link((original, next_owner.to_vec(), next.digest()?, id, physical(&staged)?), clock)?;
    after.insert(CONTINUITY.to_vec(), row);
    Ok(())
}

pub(super) fn retain(evidence: &Path, archive: &Path, target: ManifestV1) -> io::Result<()> {
    let healthy = evidence.join(HEALTHY);
    let marker = File::open(&healthy)?;
    marker.try_lock().map_err(io::Error::from)?;
    trust::mounted::same(&marker, &healthy)?;
    let path = evidence.join(companion::OWNER);
    let owner = File::open(&path)?;
    // A recovered publisher holds a shared issuer lock. The exclusive
    // marker above excludes legacy clients while checking for any owner.
    owner.try_lock().map_err(io::Error::from)?;
    trust::mounted::same(&owner, &path)?;
    if read(&path)? != target {
        return Err(invalid("recovered owner changed before retention"));
    }
    let retained = archive.join(RETAINED);
    // The current issuer is never truncated. A pre-commit interruption
    // leaves an extra name for that same inode, not a new publication.
    match fs::hard_link(&path, &retained) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    trust::mounted::same(&owner, &retained)?;
    owner.sync_all()?;
    File::open(archive)?.sync_all()?;
    trust::mounted::same(&marker, &healthy)?;
    trust::mounted::same(&owner, &path)?;
    trust::mounted::same(&owner, &retained)
}

impl Archive {
    fn issuer_path(&self) -> io::Result<PathBuf> {
        let root = self.old.evidence.parent().ok_or_else(|| invalid("missing archived custody parent"))?;
        Ok(root.join(RETAINED))
    }

    pub(super) fn confirm_issuer(&self) -> io::Result<()> {
        let Some(file) = self.issuer.get() else { return Ok(()) };
        let path = self.issuer_path()?;
        trust::mounted::same(file, &path)?;
        if read(&path)? != self.target {
            return Err(invalid("recovered issuer original changed"));
        }
        trust::mounted::same(file, &path)
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn published_owner(&self, path: &Path) -> io::Result<()> {
        let owner = self.current.get().ok_or_else(|| invalid("missing committed issuer identity"))?;
        trust::mounted::same(owner, path)
    }

    // The normal marker and predecessor are locked by publish_companion.
    // Publish the exact synced file. There is no partly written file under
    // the active directory at either side of the atomic rename.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn install_successor(
        &self,
        path: &Path,
        target: ManifestV1,
    ) -> io::Result<File> {
        let root = self.old.evidence.parent().ok_or_else(|| invalid("missing successor archive"))?;
        let staged = pending(root, target)?;
        self.published_owner(&staged)?;
        let file = File::open(&staged)?;
        file.try_lock().map_err(io::Error::from)?;
        staging::confirm_pending(&file, &staged, target)?;
        if target.transition(Some(&read(path)?))? != Decision::Update {
            return Err(invalid("successor issuer changed during publication"));
        }
        self.published_owner(&staged)?;
        fs::rename(&staged, path)?;
        // The cold publisher syncs the rename even when resumed after a crash.
        self.published_owner(path)?;
        Ok(file)
    }

    pub(super) fn verify_chain(&self, guard: &Guard, props: &Properties, request: &Request) -> io::Result<(Vec<u8>, u64)> {
        trust::check_chain(props, head(props)?)?;
        self.verify_link(guard, props, request)
    }

    pub(super) fn verify_link(&self, guard: &Guard, props: &Properties, request: &Request) -> io::Result<(Vec<u8>, u64)> {
        let current = head(props)?;
        let next = guard.manifest.transition(Some(&current))?;
        let issued = read(&guard.evidence.join(companion::OWNER))?;
        if props.get(&trust::key(self.target.generation)) != Some(&borsh::to_vec(&self.target)?)
            || (issued != current
                && (next != Decision::Resume
                    || issued.generation < self.target.generation
                    || current.transition(Some(&issued))? != Decision::Update))
        {
            return Err(invalid("issuer does not match the recovered history"));
        }
        let Origin { owner: original, bindings, clock } = origin(props, self.target, current)?;
        let live = guard.evidence.join(companion::OWNER);
        let mut selected = live.clone();
        if let Some((prior, installed)) = bindings {
            let root = self.old.evidence.parent().ok_or_else(|| invalid("missing successor archive"))?;
            let next_path = pending(root, current)?;
            if issued == current {
                interrupted::absent(&next_path)?;
            } else {
                if physical(&live)? != prior {
                    return Err(invalid("recovered predecessor identity changed"));
                }
                selected = next_path;
            }
            if physical(&selected)? != installed || read(&selected)? != current {
                return Err(invalid("successor differs from committed physical issuer"));
            }
        }
        if next == Decision::Resume {
            if self.current.get().is_none() {
                let _ = self.current.set(File::open(&selected)?);
            }
            self.published_owner(&selected)?;
        }
        let path = if current == self.target {
            guard.evidence.join(companion::OWNER)
        } else {
            let path = self.issuer_path()?;
            if self.issuer.get().is_none() {
                let _ = self.issuer.set(File::open(&path)?);
            }
            self.confirm_issuer()?;
            if issued == self.target {
                trust::mounted::same(
                    self.issuer.get().ok_or_else(|| invalid("missing original issuer"))?,
                    &guard.evidence.join(companion::OWNER),
                )?;
            }
            path
        };
        if props.get(HANDOFF)
            != Some(&history::bind(
                receipt_with_issuer(request, self.old.manifest, self.target, &original, &self.old.evidence, &guard.evidence, &path)?,
                props,
            )?)
        {
            return Err(invalid("successor lost the original physical recovery receipt"));
        }
        Ok((original, self.bind_adoption(clock, props)?))
    }
}

pub(crate) fn permit_successor(params: &Params, props: &Properties, finishing_retirement: bool) -> io::Result<bool> {
    let Some(guard) = trust::guard(params)? else { return Ok(false) };
    let Some(archive) = &guard.archived else { return Ok(false) };
    if guard.is_held() || guard.manifest.generation <= archive.target.generation {
        return Ok(false);
    }
    let decision = guard.manifest.transition(Some(&head(props)?))?;
    Ok(decision == Decision::Update || finishing_retirement && decision == Decision::Resume && props.contains_key(CONTINUITY))
}

pub(crate) fn record_successor(params: &Params, before: &Properties, after: &mut Properties) -> io::Result<()> {
    let Some(guard) = trust::guard(params)? else { return Ok(()) };
    let Some(archive) = &guard.archived else { return Ok(()) };
    if !permit_successor(params, before, false)? || guard.manifest != head(after)? {
        return Err(invalid("recovery does not grant an ordinary update"));
    }
    guard.verify_handoff(before)?;
    if head(before)? == archive.target {
        let root = archive.old.evidence.parent().ok_or_else(|| invalid("missing recovery archive"))?;
        retain(&guard.evidence, root, archive.target)?;
    }
    let root = archive.old.evidence.parent().ok_or_else(|| invalid("missing successor archive"))?;
    record(before, after, archive.target, &guard.evidence, root)?;
    guard.verify_handoff(after)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::trust::tests::local;

    fn next(m: ManifestV1) -> ManifestV1 {
        ManifestV1 { generation: m.generation + 1, previous: m.digest().unwrap(), ..m }
    }

    fn advance(props: &Properties, m: ManifestV1) -> Properties {
        let mut updated = props.clone();
        updated.insert(HEAD.to_vec(), borsh::to_vec(&m).unwrap());
        updated.insert(trust::key(m.generation), borsh::to_vec(&m).unwrap());
        updated.insert(VERIFIED.to_vec(), vec![m.generation as u8; 80]);
        updated.insert(PROTECTED.to_vec(), 9u64.to_le_bytes().to_vec());
        updated.insert(OBSERVED.to_vec(), (m.issued_ms + m.generation).to_le_bytes().to_vec());
        updated
    }

    #[test]
    fn legacy_successors_never_invent_a_recovery_clock_and_timed_records_reject_truncation() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = next(local(dir.path()).manifest);
        let before = advance(&Properties::new(), target);
        let current = next(target);
        let mut after = advance(&before, current);
        let row: Link =
            (verified(&before).unwrap().to_vec(), verified(&after).unwrap().to_vec(), current.digest().unwrap(), (1, 1), (1, 2));
        let legacy = borsh::to_vec(&row).unwrap();
        after.insert(CONTINUITY.to_vec(), legacy.clone());
        let clock = origin(&after, target, current).unwrap().clock;
        assert!(clock.is_none());
        assert_eq!(encode_link(row.clone(), clock).unwrap(), legacy);

        let saved = origin(&before, target, target).unwrap().clock;
        let timed = encode_link(row, saved).unwrap();
        after.insert(CONTINUITY.to_vec(), timed.clone());
        assert_eq!(origin(&after, target, current).unwrap().clock, saved);
        for length in [0, 1, legacy.len(), timed.len() - 1] {
            after.insert(CONTINUITY.to_vec(), timed[..length].to_vec());
            assert!(origin(&after, target, current).is_err());
        }
    }

    #[test]
    fn later_generations_preserve_the_original_receipt_and_both_issuer_identities() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let evidence = root.join("custody");
        let archive = root.join("archive");
        let original = archive.join("original");
        fs::create_dir_all(&original).unwrap();
        fs::create_dir(&evidence).unwrap();
        let mut old = local(&original);
        old.seal(true).unwrap();
        old.publish_companion().unwrap();
        let first = old.manifest;
        old.stop_conflict(first, ManifestV1 { expires_ms: 19, ..first }).unwrap();
        let corrected = next(first);
        let third = next(corrected);
        let fourth = next(third);
        let mut request = super::super::tests::request(&root, corrected);
        request.adopt = Some(Adoption { record_sha256: request.sha256.clone(), archive: archive.clone() });
        old.source = request.manifest.clone();
        fs::write(&request.record, b"fixture").unwrap();
        fs::write(&request.generation, b"export").unwrap();
        fs::write(&request.manifest, borsh::to_vec(&corrected).unwrap()).unwrap();
        let approved = Approved {
            old: old.release,
            local_handoff: false,
            decoder: None,
            record: Original { sha256: &request.sha256, bytes: 7 },
            corrected: Release { digest: request.operator_digest, ..old.release },
            generation_sha256: &request.generation_sha256,
            original_end_ms: corrected.expires_ms,
            paid_reference: request.paid,
            profile: corrected.roots.policy,
            anchor: corrected.block,
            state: corrected.roots.state,
            certified: corrected.roots.authorization_index,
            liabilities: corrected.roots.liabilities,
            paid: request.paid,
            causes: &[],
        };
        let originals = sources::Sources::capture(&old, &request, &approved).unwrap();
        let mut retained = Archive {
            old: Arc::new(old),
            target: corrected,
            originals,
            payments: Default::default(),
            adoption: Default::default(),
            issuer: Default::default(),
            current: Default::default(),
            original_end_ms: corrected.expires_ms,
        };
        let mut live = local(&evidence);
        let owner = evidence.join(companion::OWNER);
        fs::write(&owner, borsh::to_vec(&corrected).unwrap()).unwrap();
        fs::write(evidence.join(HEALTHY), corrected.genesis.as_byte_slice()).unwrap();
        let mut previous = advance(&advance(&Properties::new(), first), corrected);
        previous.insert(CUSTODY.to_vec(), evidence.as_os_str().as_encoded_bytes().to_vec());
        let record_id = receipt(&request, first, corrected, &previous, &original, &evidence).unwrap();
        previous.insert(HANDOFF.to_vec(), record_id.clone());
        live.manifest = fourth;
        assert!(retained.verify_chain(&live, &previous, &request).is_err());
        let mut jumped = advance(&previous, fourth);
        assert!(record(&previous, &mut jumped, corrected, &evidence, &archive).is_err());
        live.manifest = third;
        retained.verify_chain(&live, &previous, &request).unwrap();
        let signer = File::open(evidence.join(HEALTHY)).unwrap();
        signer.try_lock_shared().unwrap();
        assert!(retain(&evidence, &archive, corrected).is_err());
        drop(signer);
        let recovered = File::open(&owner).unwrap();
        recovered.try_lock_shared().unwrap();
        assert!(retain(&evidence, &archive, corrected).is_err());
        drop(recovered);
        retain(&evidence, &archive, corrected).unwrap();
        retain(&evidence, &archive, corrected).unwrap();
        for candidate in [third, fourth] {
            drop(retained.current.take());
            live.manifest = candidate;
            retained.verify_chain(&live, &previous, &request).unwrap();
            let mut published = advance(&previous, candidate);
            record(&previous, &mut published, corrected, &evidence, &archive).unwrap();
            let (_, first_clock) = decode_link(&published[CONTINUITY]).unwrap();
            assert!(first_clock.is_some());
            assert_eq!(retained.bind_adoption(first_clock, &published).unwrap(), corrected.issued_ms + corrected.generation);
            assert!(retained.bind_adoption(None, &published).is_err());
            assert!(retained.bind_adoption(Some(history::Adopted::read(&published).unwrap()), &published).is_err());
            assert_eq!(published.get(HANDOFF), Some(&record_id));
            // Crash after the batch, before replacing the issuer. The
            // retained issuer must still be this head's direct predecessor.
            retained.verify_chain(&live, &published, &request).unwrap();
            let staged = pending(&archive, candidate).unwrap();
            let displaced = archive.join("displaced");
            fs::rename(&staged, &displaced).unwrap();
            fs::write(&staged, borsh::to_vec(&candidate).unwrap()).unwrap();
            assert!(retained.verify_chain(&live, &published, &request).is_err());
            assert!(retained.install_successor(&owner, candidate).is_err());
            fs::rename(&displaced, &staged).unwrap();
            let prepared = retained.current.get().unwrap();
            staging::confirm_pending(prepared, &staged, candidate).unwrap();
            fs::hard_link(&staged, &displaced).unwrap();
            assert!(staging::confirm_pending(prepared, &staged, candidate).is_err());
            assert!(retained.install_successor(&owner, candidate).is_err());
            fs::remove_file(&displaced).unwrap();
            fs::write(&staged, borsh::to_vec(&corrected).unwrap()).unwrap();
            assert!(staging::confirm_pending(prepared, &staged, candidate).is_err());
            fs::write(&staged, borsh::to_vec(&candidate).unwrap()).unwrap();
            staging::confirm_pending(prepared, &staged, candidate).unwrap();
            drop(retained.install_successor(&owner, candidate).unwrap());
            retained.verify_chain(&live, &published, &request).unwrap();
            for key in [HANDOFF, CONTINUITY, VERIFIED] {
                let mut altered = published.clone();
                altered.insert(key.to_vec(), vec![99; 80]);
                assert!(retained.verify_chain(&live, &altered, &request).is_err());
            }
            let mut missing = published.clone();
            missing.remove(&trust::key(corrected.generation));
            assert!(retained.verify_chain(&live, &missing, &request).is_err());
            previous = published;
        }
        let link = archive.join(RETAINED);
        fs::rename(&link, root.join("saved")).unwrap();
        fs::write(&link, borsh::to_vec(&corrected).unwrap()).unwrap();
        assert!(retained.verify_chain(&live, &previous, &request).is_err());
    }

    #[test]
    fn failed_retention_never_substitutes_an_identical_copy_or_a_stopped_issuer() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let archive = root.join("archive");
        let evidence = root.join("evidence");
        fs::create_dir(&archive).unwrap();
        fs::create_dir(&evidence).unwrap();
        let guard = local(&evidence);
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        let copy = archive.join(RETAINED);
        assert!(retain(&evidence, &archive, guard.manifest).is_err());
        guard.withdraw_companion();
        fs::copy(evidence.join(companion::OWNER), &copy).unwrap();
        assert!(retain(&evidence, &archive, guard.manifest).is_err());
        fs::remove_file(copy).unwrap();
        guard.stop_conflict(guard.manifest, ManifestV1 { expires_ms: 19, ..guard.manifest }).unwrap();
        assert!(retain(&evidence, &archive, guard.manifest).is_err());
    }
}
