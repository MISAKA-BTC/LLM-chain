//! Pre-commit work is identified by the approved record, the stopped
//! physical owner and the selected DB. Only that unpublished directory can
//! be completed. The committed directory is always checked read-only.
use super::*;
use std::fs::File;

pub(super) fn attempt(request: &Request, from: ManifestV1, to: ManifestV1, props: &Properties, old: &Path) -> io::Result<String> {
    let owner = props.get(VERIFIED).ok_or_else(|| invalid("missing staging owner"))?;
    let bytes = borsh::to_vec(&(
        owner,
        from.digest()?,
        to.digest()?,
        &request.sha256,
        &request.generation_sha256,
        old.as_os_str().as_encoded_bytes(),
        identity(old)?,
    ))?;
    Ok(format!("preparing-{}", sha256_reader(bytes.as_slice())?))
}

#[cfg(unix)]
fn regular(stat: fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err(invalid("recovery stage requires unaliased regular files"));
    }
    Ok(())
}
#[cfg(not(unix))]
fn regular(_: fs::Metadata) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

// The management batch names the file prepared for a writer, not just
// its bytes. Only publication under the exclusive marker can move it.
// After an interrupted publication it may already be the live owner.
pub(super) fn confirm_pending(file: &File, staged: &Path, target: ManifestV1) -> io::Result<()> {
    trust::mounted::same(file, staged)?;
    regular(file.metadata()?)?;
    if read(staged)? != target {
        return Err(invalid("prepared issuer changed before generation switch"));
    }
    trust::mounted::same(file, staged)
}

impl Guard {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn confirm_retiring_issuer(&self, props: &Properties) -> io::Result<()> {
        let head = successor::head(props)?;
        if self.archived.is_none() {
            trust::check_chain(props, head)?;
            self.verify_local_issuer(props, head)?;
        }
        self.check_import_issuer(head, self.manifest.transition(Some(&head))?)?;
        self.confirm_switch_custody()
    }

    pub(super) fn confirm_switch_custody(&self) -> io::Result<()> {
        if self.published.load(std::sync::atomic::Ordering::Acquire) {
            return self.recheck_live_custody();
        }
        self.confirm_prepared_custody()
    }

    // Also called under the publication gate before the issuer rename.
    // Inspect only files here: a live lease check would reacquire the gate.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn confirm_prepared_custody(&self) -> io::Result<()> {
        // First adoption has already sealed the marker. During an update
        // the existing marker and incumbent must remain the originals.
        if self.is_held() || !self.inspect_marker_files(false, true)? {
            return Err(invalid("issuer custody lost during generation switch"));
        }
        let (file, staged) = if let Some(archive) = &self.archived {
            // A direct update has no selected successor until its local
            // continuity entry is prepared. Never follow historical owners.
            let Some(file) = archive.current.get() else { return Ok(()) };
            if archive.target == self.manifest {
                return archive.published_owner(&self.evidence.join(companion::OWNER));
            }
            let root = archive.old.evidence.parent().ok_or_else(|| invalid("missing successor archive"))?;
            (file, successor::pending(root, self.manifest)?)
        } else if let Some(file) = self.pending_issuer.get() {
            (file, self.evidence.join(ordinary::STAGING))
        } else {
            return Ok(());
        };
        let issued = self.check_known_issuer()?.ok_or_else(|| invalid("missing incumbent before generation switch"))?;
        match self.manifest.transition(Some(&issued))? {
            Decision::Update => confirm_pending(file, &staged, self.manifest),
            Decision::Resume => {
                interrupted::absent(&staged)?;
                trust::mounted::same(file, &self.evidence.join(companion::OWNER))
            }
            _ => Err(invalid("unrelated prepared issuer")),
        }
    }
}

fn inspect(path: &Path, expected: &[u8]) -> io::Result<usize> {
    regular(fs::symlink_metadata(path)?)?;
    let f = File::open(path)?;
    regular(f.metadata()?)?;
    trust::mounted::same(&f, path)?;
    let mut prior = Vec::new();
    (&f).take(expected.len() as u64 + 1).read_to_end(&mut prior)?;
    if !expected.starts_with(&prior) || f.metadata()?.len() != prior.len() as u64 {
        return Err(invalid("staged bytes differ from the approved original"));
    }
    trust::mounted::same(&f, path)?;
    Ok(prior.len())
}

// Do not truncate, replace or repair a foreign file. The sole partial
// file must be the last file in the sync order, with a matching prefix.
fn complete(path: &Path, expected: &[u8], prior: Option<usize>) -> io::Result<()> {
    let mut f = File::options().append(true).create_new(prior.is_none()).open(path)?;
    regular(f.metadata()?)?;
    trust::mounted::same(&f, path)?;
    let length = prior.unwrap_or_default();
    if inspect(path, expected)? != length {
        return Err(invalid("recovery stage changed during inspection"));
    }
    trust::mounted::same(&f, path)?;
    f.write_all(&expected[length..])?;
    f.sync_all()?;
    trust::mounted::same(&f, path)
}

// A normal adoption after recovery keeps the pending issuer outside the
// active evidence directory until its identity is committed by management.
pub(super) fn prepare_issuer(path: &Path, target: ManifestV1) -> io::Result<()> {
    let root = path.parent().ok_or_else(|| invalid("missing retained issuer parent"))?;
    interrupted::directory(root)?;
    let directory = File::open(root)?;
    directory.try_lock().map_err(io::Error::from)?;
    let raw = borsh::to_vec(&target)?;
    let length = match fs::symlink_metadata(path) {
        Ok(_) => Some(inspect(path, &raw)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    trust::mounted::same(&directory, root)?;
    complete(path, &raw, length)?;
    directory.sync_all()?;
    trust::mounted::same(&directory, root)?;
    if read(path)? != target {
        return Err(invalid("successor issuer changed during staging"));
    }
    Ok(())
}

fn finish(path: &Path, target: ManifestV1) -> io::Result<()> {
    interrupted::directory(path)?;
    let dir = File::open(path)?;
    dir.try_lock().map_err(io::Error::from)?;
    let mut owner = None;
    let mut marker = None;
    let raw = borsh::to_vec(&target)?;
    let genesis = target.genesis.as_byte_slice();
    for entry in fs::read_dir(path)? {
        let e = entry?;
        match e.file_name().to_str() {
            Some(companion::OWNER) if owner.is_none() => owner = Some(inspect(&e.path(), &raw)?),
            Some(HEALTHY) if marker.is_none() => marker = Some(inspect(&e.path(), genesis)?),
            _ => return Err(invalid("unrecognized recovery staging original")),
        }
    }
    if marker.is_some() && owner != Some(raw.len()) {
        return Err(invalid("staged marker precedes the complete issuer"));
    }
    trust::mounted::same(&dir, path)?;
    complete(&path.join(companion::OWNER), &raw, owner)?;
    dir.sync_all()?;
    trust::mounted::same(&dir, path)?;
    complete(&path.join(HEALTHY), genesis, marker)?;
    dir.sync_all()?;
    trust::mounted::same(&dir, path)?;
    interrupted::check_staged(path, target)
}

/// Holding the marker exclusively prevents a staged file lock from ever
/// being observed as live authority. A shared owner lock also refuses a
/// published issuer. Keep both identities through the final rename.
pub(super) struct Stage {
    archive: File,
    directory: File,
    marker: File,
    owner: File,
    target: ManifestV1,
}

impl Stage {
    pub(super) fn check(&self, archive: &Path, path: &Path) -> io::Result<()> {
        trust::mounted::same(&self.archive, archive)?;
        trust::mounted::same(&self.directory, path)?;
        trust::mounted::same(&self.marker, &path.join(HEALTHY))?;
        trust::mounted::same(&self.owner, &path.join(companion::OWNER))?;
        regular(self.owner.metadata()?)?;
        regular(self.marker.metadata()?)?;
        interrupted::check_staged(path, self.target)
    }
}

pub(super) fn prepare(archive: &Path, target: ManifestV1, attempt: Option<&str>, moved: bool) -> io::Result<Stage> {
    interrupted::directory(archive)?;
    let root = File::open(archive)?;
    root.try_lock().map_err(io::Error::from)?;
    trust::mounted::same(&root, archive)?;
    let staged = archive.join("staged");
    let mut found = None;
    let mut original = false;
    for entry in fs::read_dir(archive)? {
        let entry = entry?;
        let name = entry.file_name();
        if moved && name == "original" {
            interrupted::directory(&entry.path())?;
            original = true;
        } else if found.is_none() && (name == "staged" || attempt.is_some_and(|id| name == id)) {
            found = Some(entry.path());
        } else {
            return Err(invalid("unrecognized or mixed recovery attempts"));
        }
    }
    if original != moved || moved && attempt.is_some() {
        return Err(invalid("wrong custody move boundary"));
    }
    if found.as_ref() != Some(&staged) {
        let id = attempt.ok_or_else(|| invalid("missing committed recovery stage"))?;
        let path = archive.join(id);
        if found.is_none() {
            fs::create_dir(&path)?;
            root.sync_all()?;
        }
        finish(&path, target)?;
        trust::mounted::same(&root, archive)?;
        interrupted::absent(&staged)?;
        fs::rename(&path, &staged)?;
        root.sync_all()?;
    }
    interrupted::check_staged(&staged, target)?;
    let directory = File::open(&staged)?;
    directory.try_lock().map_err(io::Error::from)?;
    let marker = File::open(staged.join(HEALTHY))?;
    marker.try_lock().map_err(io::Error::from)?;
    let owner = File::open(staged.join(companion::OWNER))?;
    owner.try_lock_shared().map_err(io::Error::from)?;
    let stage = Stage { archive: root, directory, marker, owner, target };
    stage.check(archive, &staged)?;
    stage.owner.sync_all()?;
    stage.marker.sync_all()?;
    stage.directory.sync_all()?;
    stage.archive.sync_all()?;
    stage.check(archive, &staged)?;
    Ok(stage)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::trust::tests::local;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn sync_retry_finishes_only_exact_prefixes_in_the_current_attempt() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let root_path = root.path().canonicalize().unwrap();
        let from = local(&root_path);
        let target = ManifestV1 { previous: from.operator, generation: 2, ..from.manifest };
        let bytes = borsh::to_vec(&target).unwrap();
        let genesis = target.genesis.as_byte_slice();
        let id = "preparing-exact";
        for (i, (a, b)) in [
            (None, None),
            (Some(0), None),
            (Some(11), None),
            (Some(bytes.len()), None),
            (Some(bytes.len()), Some(0)),
            (Some(bytes.len()), Some(19)),
            (Some(bytes.len()), Some(64)),
        ]
        .into_iter()
        .enumerate()
        {
            let archive = root_path.join(format!("archive-{i}"));
            let temp = archive.join(id);
            fs::create_dir_all(&temp).unwrap();
            let prior = a.map(|n| {
                let path = temp.join(companion::OWNER);
                fs::write(&path, &bytes[..n]).unwrap();
                fs::metadata(path).unwrap().ino()
            });
            if let Some(n) = b {
                fs::write(temp.join(HEALTHY), &genesis[..n]).unwrap();
            }
            assert!(prepare(&archive, target, None, false).is_err());
            assert!(prepare(&archive, target, Some("preparing-other"), false).is_err());
            let hold = prepare(&archive, target, Some(id), false).unwrap();
            let ready = archive.join("staged");
            assert!(!temp.exists());
            assert_eq!(read(&ready.join(companion::OWNER)).unwrap(), target);
            assert_eq!(fs::read(ready.join(HEALTHY)).unwrap(), genesis);
            if let Some(ino) = prior {
                assert_eq!(fs::metadata(ready.join(companion::OWNER)).unwrap().ino(), ino);
            }
            assert!(prepare(&archive, target, Some(id), false).is_err());
            assert!(File::open(ready.join(HEALTHY)).unwrap().try_lock_shared().is_err());
            drop(hold);
            prepare(&archive, target, None, false).unwrap();
            fs::write(ready.join(HEALTHY), &genesis[..7]).unwrap();
            assert!(prepare(&archive, target, None, false).is_err());
            assert!(prepare(&archive, target, Some(id), false).is_err());
            assert_eq!(fs::read(ready.join(HEALTHY)).unwrap(), &genesis[..7]);
        }
    }

    #[test]
    fn mixed_unknown_aliased_or_out_of_order_staging_is_untouched() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let target = local(&root).manifest;
        let bytes = borsh::to_vec(&target).unwrap();
        let mut bad = bytes[..10].to_vec();
        bad[9] ^= 1;
        let outside = root.join("outside");
        fs::write(&outside, &bytes[..10]).unwrap();
        for i in 0..7 {
            let archive = root.join(i.to_string());
            let temp = archive.join("preparing-current");
            fs::create_dir_all(&temp).unwrap();
            let owner = temp.join(companion::OWNER);
            let marker = temp.join(HEALTHY);
            match i {
                0 => symlink(&outside, &owner).unwrap(),
                1 => fs::hard_link(&outside, &owner).unwrap(),
                2 => fs::write(&owner, &bad).unwrap(),
                3 => fs::write(&marker, []).unwrap(),
                4 => {
                    fs::write(&owner, &bytes[..10]).unwrap();
                    fs::write(&marker, []).unwrap();
                }
                5 => fs::write(temp.join("unexpected"), []).unwrap(),
                _ => fs::create_dir(archive.join("staged")).unwrap(),
            };
            let before = (fs::read(&owner).ok(), fs::read(&marker).ok());
            assert!(prepare(&archive, target, Some("preparing-current"), false).is_err());
            assert_eq!((fs::read(&owner).ok(), fs::read(&marker).ok()), before);
            assert_eq!(fs::read(&outside).unwrap(), &bytes[..10]);
            assert!(temp.is_dir());
        }
    }
}
