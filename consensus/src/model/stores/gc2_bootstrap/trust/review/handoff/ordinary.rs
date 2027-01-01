//! Local management evidence for never-recovered issuers. Nothing here
//! enters a portable generation, a manifest digest or consensus state.
//! Once a recovery is committed its own handoff receipt binds both sides.
use super::*;
use std::fs::File;

const PREFIX: &[u8] = b"gc2/t13/trust/issuer-identity/v1/";
pub(super) const STAGING: &str = "issuer-v1.staging";
type Physical = (u64, u64);
type Binding = (Hash64, [Physical; 3], Option<Physical>);

fn key(head: ManifestV1) -> Vec<u8> {
    [PREFIX, &head.generation.to_le_bytes()].concat()
}

// On the bound edition every ordinary management generation, up to
// the first independently recovered issuer, has exactly one physical
// binding. A predecessor fixes the same directory and marker and the
// previous owner, even if the current owner is still awaiting its rename.
fn check_bound_history(props: &Properties, mut head: ManifestV1) -> io::Result<()> {
    if trust::custody_entry(props)?.0 == trust::CUSTODY {
        return Ok(());
    }
    let mut remaining = props.keys().filter(|key| key.starts_with(PREFIX)).count();
    let mut required: Option<[Physical; 3]> = None;
    loop {
        let raw = props.get(&key(head)).ok_or_else(|| invalid("missing local custody generation"))?;
        let (digest, physical, predecessor): Binding = borsh::from_slice(raw)?;
        if digest != head.digest()?
            || required.is_some_and(|identity| identity != physical)
            || predecessor == Some(physical[1])
            || physical[1] == physical[2]
        {
            return Err(invalid("discontinuous local custody bindings"));
        }
        remaining = remaining.checked_sub(1).ok_or_else(|| invalid("invalid local custody inventory"))?;
        if head.previous == Hash64::default() {
            if predecessor.is_some() || remaining != 0 {
                return Err(invalid("unrelated local custody generation"));
            }
            return Ok(());
        }
        let previous = predecessor.ok_or_else(|| invalid("missing local custody predecessor"))?;
        required = Some([physical[0], previous, physical[2]]);
        let generation = head.generation.checked_sub(1).ok_or_else(|| invalid("invalid local predecessor generation"))?;
        let raw = props.get(&trust::key(generation)).ok_or_else(|| invalid("missing local custody manifest"))?;
        let prior = ManifestV1::decode(raw)?;
        if head.transition(Some(&prior))? != Decision::Update {
            return Err(invalid("different local custody predecessor"));
        }
        head = prior;
    }
}

impl Guard {
    // An inactive candidate can inspect a *complete* prepared original
    // while awaiting the management check. Never treat it as an issuer.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn is_unpublished_successor(&self, path: &Path) -> io::Result<bool> {
        if path != self.evidence.join(STAGING)
            || self.archived.is_some()
            || !self.history.is_empty()
            || self.corrected.is_some()
            || self.is_held()
            || self.published.load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if fs::symlink_metadata(path)?.nlink() != 1 {
                return Ok(false);
            }
        }
        let prior = read(&self.evidence.join(companion::OWNER))?;
        Ok(self.manifest.transition(Some(&prior))? == Decision::Update && read(path)? == self.manifest)
    }

    fn pending_identity(&self) -> io::Result<[Physical; 3]> {
        let staged = self.evidence.join(STAGING);
        if !self.is_unpublished_successor(&staged)? {
            return Err(invalid("invalid pending local issuer"));
        }
        if self.pending_issuer.get().is_none() {
            let _ = self.pending_issuer.set(File::open(&staged)?);
        }
        let file = self.pending_issuer.get().ok_or_else(|| invalid("missing local successor identity"))?;
        trust::mounted::same(file, &staged)?;
        let observed = identity_with_issuer(&self.evidence, &staged)?;
        trust::mounted::same(file, &staged)?;
        Ok(observed)
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn verify_local_issuer(
        &self,
        props: &Properties,
        head: ManifestV1,
    ) -> io::Result<()> {
        // The first stopped directory moved into its approved archive.
        // Later receipts identify subsequent owners separately and must
        // never be substituted for this original chain.
        let (guard, head) = match self.history.first().or(self.archived.as_ref()) {
            Some(first) => (first.old.as_ref(), first.old.manifest),
            None => (self, head),
        };
        check_bound_history(props, head)?;
        guard.verify_ordinary_head(props, head)
    }

    fn verify_ordinary_head(&self, props: &Properties, head: ManifestV1) -> io::Result<()> {
        let Some(raw) = props.get(&key(head)) else {
            // Older management images never stored this local row. They
            // retain their original reader until an ordinary fresh update.
            if props.keys().any(|k| k.starts_with(PREFIX)) {
                return Err(invalid("missing physical issuer binding for the management head"));
            }
            return Ok(());
        };
        let (digest, expected, predecessor): Binding = borsh::from_slice(raw)?;
        if digest != head.digest()? {
            return Err(invalid("physical issuer belongs to another management head"));
        }
        self.check_directory()?;
        let live = identity(&self.evidence)?;
        let issued = read(&self.evidence.join(companion::OWNER))?;
        if issued == head {
            if live != expected {
                return Err(invalid("physical local issuer changed since management commit"));
            }
        } else if head != self.manifest
            || predecessor != Some(live[1])
            || head.transition(Some(&issued))? != Decision::Update
            || self.pending_identity()? != expected
        {
            return Err(invalid("local successor differs from the committed original"));
        }
        self.check_directory()
    }

    // Do not write an incident in a different directory, even when the
    // replacement has the expected path and byte-identical files.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn recorded_directory(
        &self,
        props: &Properties,
        head: ManifestV1,
    ) -> io::Result<bool> {
        self.check_directory()?;
        let Some(raw) = props.get(&key(head)) else { return Ok(false) };
        let (digest, expected, _): Binding = borsh::from_slice(raw)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let original = self.evidence_owner.metadata()?;
            return Ok(head.digest()? == digest && expected[0] == (original.dev(), original.ino()));
        }
        #[cfg(not(unix))]
        {
            let _ = (digest, expected);
            Ok(false)
        }
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn stage_local_issuer(
        &self,
        props: &mut Properties,
        decision: Decision,
    ) -> io::Result<()> {
        if self.archived.is_some() || !self.history.is_empty() || decision == Decision::Resume {
            return Ok(());
        }
        let marker_path = self.evidence.join(HEALTHY);
        let marker = File::open(&marker_path)?;
        marker.try_lock().map_err(io::Error::from)?;
        trust::mounted::same(&marker, &marker_path)?;
        if self.is_held() || !self.inspect_marker_files(false, true)? {
            return Err(invalid("unavailable local issuer before management commit"));
        }
        let live_path = self.evidence.join(companion::OWNER);
        let original = File::open(&live_path)?;
        original.try_lock_shared().map_err(io::Error::from)?;
        trust::mounted::same(&original, &live_path)?;
        let live = identity(&self.evidence)?;
        let (selected, previous) = if decision == Decision::Update {
            let staged = self.evidence.join(STAGING);
            // Do not complete, truncate or replace a partial staging file.
            let file = match File::options().write(true).create_new(true).open(&staged) {
                Ok(mut file) => {
                    file.write_all(&borsh::to_vec(&self.manifest)?)?;
                    file
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && self.is_unpublished_successor(&staged)? => File::open(&staged)?,
                Err(e) => return Err(e),
            };
            file.sync_all()?;
            File::open(&self.evidence)?.sync_all()?;
            let pending = self.pending_identity()?;
            trust::mounted::same(&file, &staged)?;
            (pending, Some(live[1]))
        } else {
            (live, None)
        };
        let owner = self.check_known_issuer()?.ok_or_else(|| invalid("missing prepared local issuer"))?;
        let transition = if previous.is_some() { Decision::Update } else { Decision::Resume };
        if self.manifest.transition(Some(&owner))? != transition || !self.same_marker(&marker_path)? || self.is_held() {
            return Err(invalid("issuer changed while recording its physical identity"));
        }
        trust::mounted::same(&marker, &marker_path)?;
        trust::mounted::same(&original, &live_path)?;
        let name = key(self.manifest);
        if props.contains_key(&name) {
            return Err(invalid("existing local issuer evidence may not be overwritten"));
        }
        props.insert(name, borsh::to_vec(&(self.manifest.digest()?, selected, previous))?);
        check_bound_history(props, self.manifest)
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn install_local_successor(&self, previous: &File) -> io::Result<File> {
        let staged = self.evidence.join(STAGING);
        let live = self.evidence.join(companion::OWNER);
        let file = File::open(&staged)?;
        file.try_lock().map_err(io::Error::from)?;
        trust::mounted::same(&file, &staged)?;
        self.pending_identity()?;
        let owner = self.check_known_issuer()?.ok_or_else(|| invalid("missing original local predecessor"))?;
        if self.manifest.transition(Some(&owner))? != Decision::Update || self.is_held() {
            return Err(invalid("local issuer is not a direct active successor"));
        }
        trust::mounted::same(previous, &live)?;
        trust::mounted::same(&file, &staged)?;
        fs::rename(&staged, &live)?;
        // The cold publisher syncs the rename even when resumed after a crash.
        trust::mounted::same(&file, &live)?;
        Ok(file)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::trust::tests::local;

    fn first(active: &Path) -> (ManifestV1, Properties) {
        fs::create_dir(active).unwrap();
        let guard = local(active);
        let mut props = Properties::from([
            (trust::BOUND_CUSTODY.to_vec(), guard.evidence.as_os_str().as_encoded_bytes().to_vec()),
            (trust::key(guard.manifest.generation), borsh::to_vec(&guard.manifest).unwrap()),
        ]);
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        guard.stage_local_issuer(&mut props, Decision::First).unwrap();
        guard.verify_local_issuer(&props, guard.manifest).unwrap();
        guard.publish_checked_companion(|| Ok(())).unwrap();
        (guard.manifest, props)
    }

    fn next(active: &Path, old: ManifestV1) -> Guard {
        let mut guard = local(active);
        guard.manifest.previous = old.digest().unwrap();
        guard.manifest.generation += 1;
        guard.operator = guard.manifest.digest().unwrap();
        guard.release.digest = guard.operator;
        guard
    }

    #[test]
    fn loss_of_all_bound_issuer_rows_cannot_select_the_legacy_reader() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        let (head, mut props) = first(&active);
        let guard = local(&active);
        guard.verify_local_issuer(&props, head).unwrap();
        props.remove(&key(head));
        assert!(guard.verify_local_issuer(&props, head).is_err());
        let path = props.remove(trust::BOUND_CUSTODY).unwrap();
        assert!(trust::custody_entry(&props).is_err());
        assert!(guard.verify_local_issuer(&props, head).is_err());
        props.insert(trust::CUSTODY.to_vec(), path.clone());
        assert_eq!(trust::custody_entry(&props).unwrap().0, trust::CUSTODY);
        guard.verify_local_issuer(&props, head).unwrap();
        props.insert(trust::BOUND_CUSTODY.to_vec(), path);
        assert!(trust::custody_entry(&props).is_err());
        assert!(guard.verify_local_issuer(&props, head).is_err());
        assert!(guard.permit().is_err());
    }

    #[test]
    fn bound_issuer_history_requires_every_direct_original_after_the_stopped_directory_moves() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        let (prior, mut props) = first(&active);
        let guard = next(&active, prior);
        let head = guard.manifest;
        assert!(guard.healthy(true).unwrap());
        guard.stage_local_issuer(&mut props, Decision::Update).unwrap();
        props.insert(trust::key(head.generation), borsh::to_vec(&head).unwrap());
        guard.publish_checked_companion(|| Ok(())).unwrap();
        guard.stop("stopped-for-fixture", b"original").unwrap();
        drop(guard);
        let moved = dir.path().join("original");
        fs::rename(&active, &moved).unwrap();
        let archived = next(&moved, prior);
        archived.held.store(true, std::sync::atomic::Ordering::Release);
        archived.verify_local_issuer(&props, head).unwrap();
        for missing in [key(prior), key(head), trust::key(prior.generation)] {
            let mut changed = props.clone();
            changed.remove(&missing);
            assert!(archived.verify_local_issuer(&changed, head).is_err());
        }
        let (digest, ids, parent): Binding = borsh::from_slice(&props[&key(prior)]).unwrap();
        for index in 0..3 {
            let mut changed = props.clone();
            let mut swapped = ids;
            swapped[index].1 ^= 1;
            changed.insert(key(prior), borsh::to_vec(&(digest, swapped, parent)).unwrap());
            assert!(archived.verify_local_issuer(&changed, head).is_err());
        }
        let extra = [PREFIX, b"extra"].concat();
        props.insert(extra, Vec::new());
        assert!(archived.verify_local_issuer(&props, head).is_err());
        assert!(archived.permit().is_err());
    }

    #[test]
    fn local_management_detects_a_copied_issuer_or_marker_before_the_first_scan() {
        for name in [companion::OWNER, HEALTHY] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let active = dir.path().join("active");
            let (head, props) = first(&active);
            let displaced = dir.path().join("displaced");
            fs::rename(active.join(name), &displaced).unwrap();
            fs::copy(&displaced, active.join(name)).unwrap();
            let reopened = local(&active);
            assert!(reopened.healthy(true).unwrap());
            assert!(reopened.verify_local_issuer(&props, head).is_err());
            assert!(reopened.recorded_directory(&props, head).unwrap());
            assert!(reopened.permit().is_err());
            fs::rename(displaced, active.join(name)).unwrap();
            let restored = local(&active);
            restored.verify_local_issuer(&props, head).unwrap();
            let mut legacy = Properties::from([(trust::CUSTODY.to_vec(), restored.evidence.as_os_str().as_encoded_bytes().to_vec())]);
            let original = legacy.clone();
            restored.verify_local_issuer(&legacy, head).unwrap();
            restored.stage_local_issuer(&mut legacy, Decision::Resume).unwrap();
            assert_eq!(legacy, original);
        }
    }

    #[test]
    fn a_foreign_custody_copy_cannot_be_used_to_write_a_local_incident() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        let (head, props) = first(&active);
        let saved = dir.path().join("saved");
        fs::rename(&active, &saved).unwrap();
        fs::create_dir(&active).unwrap();
        for name in [HEALTHY, companion::OWNER] {
            fs::copy(saved.join(name), active.join(name)).unwrap();
        }
        let wrong = local(&active);
        assert!(!wrong.recorded_directory(&props, head).unwrap());
        assert!(wrong.verify_local_issuer(&props, head).is_err());
        assert_eq!(fs::read_dir(&active).unwrap().count(), 2);
    }

    #[test]
    fn switch_and_interrupted_retirement_require_the_same_prepared_issuer_until_publication() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        let (prior, mut props) = first(&active);
        let guard = next(&active, prior);
        assert!(guard.healthy(true).unwrap());
        guard.confirm_switch_custody().unwrap();
        guard.stage_local_issuer(&mut props, Decision::Update).unwrap();
        let raw = borsh::to_vec(&guard.manifest).unwrap();
        props.insert(trust::key(guard.manifest.generation), raw.clone());
        props.insert(HEAD.to_vec(), raw.clone());
        let staged = active.join(STAGING);
        let saved = dir.path().join("saved");
        guard.confirm_switch_custody().unwrap();
        fs::rename(&staged, &saved).unwrap();
        assert!(guard.confirm_switch_custody().is_err());
        fs::write(&staged, &raw).unwrap();
        assert!(guard.confirm_switch_custody().is_err());
        let copied = next(&active, prior);
        assert!(copied.healthy(true).unwrap());
        assert!(copied.confirm_retiring_issuer(&props).is_err());
        assert!(copied.permit().is_err());
        fs::rename(&saved, &staged).unwrap();
        let reopened = next(&active, prior);
        assert!(reopened.healthy(true).unwrap());
        reopened.confirm_retiring_issuer(&props).unwrap();
        assert!(reopened.permit().is_err());
        fs::rename(active.join(HEALTHY), &saved).unwrap();
        assert!(reopened.confirm_retiring_issuer(&props).is_err());
        fs::rename(&saved, active.join(HEALTHY)).unwrap();
        reopened.confirm_retiring_issuer(&props).unwrap();
        reopened.publish_writer(|| Err(io::ErrorKind::StorageFull.into())).unwrap_err();
        assert!(!staged.exists());
        assert!(reopened.permit().is_err());
        reopened.confirm_switch_custody().unwrap();
        reopened.publish_writer(|| Ok(())).unwrap();
        drop(reopened.permit().unwrap());
    }

    #[test]
    fn a_lost_committed_successor_stays_stopped_after_restoration_on_either_side_of_the_seal() {
        for phase in ["seal", "publish", "busy"] {
            for copied in [false, true] {
                let dir = kaspa_database::utils::get_kaspa_tempdir();
                let active = dir.path().join("active");
                let (head, mut props) = first(&active);
                let next_owner = next(&active, head);
                assert!(next_owner.healthy(true).unwrap());
                next_owner.stage_local_issuer(&mut props, Decision::Update).unwrap();
                let expected = next_owner.manifest;
                let raw = borsh::to_vec(&expected).unwrap();
                props.insert(trust::key(expected.generation), raw.clone());
                props.insert(HEAD.to_vec(), raw.clone());
                drop(next_owner);

                let reopened = next(&active, head);
                assert!(reopened.healthy(true).unwrap());
                reopened.confirm_retiring_issuer(&props).unwrap();
                if phase != "seal" {
                    reopened.seal_publication().unwrap();
                }
                let reader = (phase == "busy").then(|| {
                    let file = File::open(active.join(HEALTHY)).unwrap();
                    file.try_lock_shared().unwrap();
                    file
                });
                let staged = active.join(STAGING);
                let saved = dir.path().join("saved");
                fs::rename(&staged, &saved).unwrap();
                if copied {
                    fs::copy(&saved, &staged).unwrap();
                }
                let result = if phase == "seal" {
                    reopened.seal_publication()
                } else {
                    reopened.publish_writer(|| panic!("missing prepared issuer reached selected history"))
                };
                assert!(result.is_err() && reopened.is_held());
                assert_eq!(read(&active.join(companion::OWNER)).unwrap(), head);
                assert_eq!(staged.exists(), copied);
                assert!(active.join("stopped-v1").is_file());
                assert_eq!(fs::read(active.join("lost-custody-v1")).unwrap(), raw);
                drop(reader);
                fs::rename(saved, staged).unwrap();
                assert!(reopened.permit().is_err());
                drop(reopened);
                let restarted = next(&active, head);
                assert!(!restarted.healthy(true).unwrap());
                assert!(restarted.permit().is_err());
            }
        }
    }

    #[test]
    fn only_the_recorded_pending_issuer_can_finish_an_ordinary_cold_restart() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        let (head, mut props) = first(&active);
        let guard = next(&active, head);
        assert!(guard.healthy(true).unwrap());
        guard.verify_local_issuer(&props, head).unwrap();
        let first_row = props[&key(head)].clone();
        guard.stage_local_issuer(&mut props, Decision::Update).unwrap();
        assert_eq!(props[&key(head)], first_row);
        let pending = active.join(STAGING);
        let original = File::open(&pending).unwrap();
        let owner = active.join(companion::OWNER);
        assert_eq!(read(&owner).unwrap(), head);
        assert!(guard.permit().is_err());
        drop(guard);

        for name in [STAGING, companion::OWNER, HEALTHY] {
            let displaced = dir.path().join("displaced");
            fs::rename(active.join(name), &displaced).unwrap();
            fs::copy(&displaced, active.join(name)).unwrap();
            let copied = next(&active, head);
            assert!(copied.healthy(true).unwrap());
            assert!(copied.verify_local_issuer(&props, copied.manifest).is_err());
            assert!(copied.permit().is_err());
            fs::rename(displaced, active.join(name)).unwrap();
        }
        let reopened = next(&active, head);
        assert!(reopened.healthy(true).unwrap());
        reopened.verify_local_issuer(&props, reopened.manifest).unwrap();
        reopened.check_committed_issuer().unwrap();
        reopened.seal_publication().unwrap();
        reopened.publish_checked_companion(|| Ok(())).unwrap();
        assert!(!pending.exists());
        trust::mounted::same(&original, &owner).unwrap();
        reopened.verify_local_issuer(&props, reopened.manifest).unwrap();
        drop(reopened.permit().unwrap());
        drop(reopened);
        let displaced = dir.path().join("committed");
        fs::rename(&owner, &displaced).unwrap();
        fs::copy(&displaced, &owner).unwrap();
        let copied = next(&active, head);
        assert!(copied.verify_local_issuer(&props, copied.manifest).is_err());
    }
}
