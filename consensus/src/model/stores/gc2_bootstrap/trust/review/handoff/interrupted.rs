//! Before the second rename the only legitimate reader is the original,
//! stopped issuer. Neither a complete staging directory nor an archived
//! issuer implies that management committed the transfer.
use super::*;

pub(super) fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(invalid("custody destination already occupied")),
    }
}

pub(super) fn directory(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() || path.canonicalize()? != path {
        return Err(invalid("recovery requires the original canonical directory"));
    }
    Ok(())
}

impl Input {
    // A missing path can only select a stopped reader with both retained
    // directories. The factory still has to match the durable receipt.
    pub(in crate::model::stores::gc2_bootstrap) fn interrupted_reader(&self) -> io::Result<Option<Input>> {
        let Some(request) = self.recovery_review.as_ref().filter(|r| r.adopt.is_some()) else { return Ok(None) };
        match fs::symlink_metadata(&self.evidence) {
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let archive = request.destination(&self.evidence)?;
        if self.evidence.file_name().is_none() || self.manifest.starts_with(&self.evidence) {
            return Err(invalid("invalid interrupted custody destination"));
        }
        let original = archive.join("original");
        directory(&original)?;
        directory(&archive.join("staged"))?;
        absent(&self.evidence)?;
        Ok(Some(Input {
            manifest: self.manifest.clone(),
            operator_digest: self.operator_digest,
            evidence: original,
            recovery_review: self.recovery_review.clone(),
            recovery_history: Vec::new(),
            notice_archive: self.notice_archive.clone(),
        }))
    }
}

pub(super) fn check_staged(path: &Path, target: ManifestV1) -> io::Result<()> {
    directory(path)?;
    let owner = path.join(companion::OWNER);
    let marker = path.join(HEALTHY);
    if fs::read_dir(path)?.take(3).collect::<io::Result<Vec<_>>>()?.len() != 2
        || read(&owner)? != target
        || !fs::symlink_metadata(&marker)?.is_file()
    {
        return Err(invalid("interrupted bootstrap stage has unexpected contents"));
    }
    let mut bytes = Vec::new();
    fs::File::open(marker)?.take(65).read_to_end(&mut bytes)?;
    if bytes != target.genesis.as_byte_slice() {
        return Err(invalid("interrupted marker does not match the approved genesis"));
    }
    Ok(())
}

// Do not accept a partial batch, a new physical DB, a copied directory,
// a new target with identical amounts or a different original deadline.
pub(super) fn check_pending(
    request: &Request,
    from: ManifestV1,
    target: ManifestV1,
    props: &Properties,
    old: &Path,
    destination: &Path,
    original_end_ms: u64,
    now: u64,
) -> io::Result<()> {
    let archive = request.destination(destination)?;
    let original = archive.join("original");
    let staged = archive.join("staged");
    let moved = old != destination;
    if moved {
        if old != original {
            return Err(invalid("unexpected predecessor location"));
        }
        absent(destination)?;
    } else {
        absent(&original)?;
    }
    directory(old)?;
    if fs::read_dir(archive)?.take(3).collect::<io::Result<Vec<_>>>()?.len() != 1 + usize::from(moved) {
        return Err(invalid("unrecognized custody archive entry"));
    }
    check_staged(&staged, target)?;
    if !fs::symlink_metadata(old.join("stopped-v1"))?.is_file()
        || read(&old.join(companion::OWNER))? != from
        || target.transition(Some(&from))? != Decision::Update
        || trust::custody_entry(props)?.1 != destination.as_os_str().as_encoded_bytes()
        || props.get(HEAD) != Some(&borsh::to_vec(&target)?)
        || props.get(HANDOFF) != Some(&receipt(request, from, target, props, old, &staged)?)
        || history::committed_time(props, target, original_end_ms)? > now
    {
        return Err(invalid("interrupted custody does not match the committed handoff"));
    }
    trust::check_chain(props, target)
}

impl Guard {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn pending_handoff(&self, props: &Properties) -> io::Result<bool> {
        if self.interrupted_destination.is_some() && !props.contains_key(HANDOFF) {
            return Err(invalid("a missing custody path requires a committed handoff"));
        }
        if self.corrected.is_none() || !props.contains_key(HANDOFF) {
            return Ok(false);
        }
        if successor::head(props)? == self.manifest {
            if self.interrupted_destination.is_some() || self.history.is_empty() {
                return Err(invalid("old recovery without matching retained originals"));
            }
            // The batch still names this stopped owner. The receipt is
            // its prior recovery, not evidence of a new committed transfer.
            return Ok(false);
        }
        let input = self.review.as_ref().ok_or_else(|| invalid("interrupted handoff requires original review"))?;
        let approved = self.approval(input)?;
        let target = read(&input.manifest)?;
        if !self.is_held() || !approved.local_handoff || !input.matches_distribution(self.manifest, target)? {
            return Err(invalid("unapproved interrupted handoff"));
        }
        self.check_directory()?;
        let (_, owner) = self.corrected.as_ref().ok_or_else(|| invalid("missing corrected issuer"))?;
        trust::mounted::same(owner, &self.evidence.join(companion::OWNER))?;
        check_pending(
            input,
            self.manifest,
            target,
            props,
            &self.evidence,
            self.interrupted_destination.as_deref().unwrap_or(&self.evidence),
            approved.original_end_ms,
            crate::model::stores::gc2_bootstrap::freshness::now_ms()?,
        )?;
        self.verify_local_issuer(props, self.manifest)?;
        self.pending_history(props, self.interrupted_destination.as_deref().unwrap_or(&self.evidence))?;
        self.confirm_archives()?;
        Ok(true)
    }
}

#[cfg(all(test, unix))]
#[test]
fn committed_handoff_can_resume_on_either_side_of_archival_without_replacing_a_new_owner() {
    use crate::model::stores::gc2_bootstrap::trust::tests::local;
    for moved in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let destination = root.join("custody");
        let archive = root.join("archive");
        fs::create_dir(&destination).unwrap();
        fs::create_dir(&archive).unwrap();
        let g = local(&destination);
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        let from = g.manifest;
        g.stop_conflict(from, ManifestV1 { expires_ms: 19, ..from }).unwrap();
        let target = ManifestV1 { generation: 2, previous: g.operator, ..from };
        let staged = stage_files(&archive, target).unwrap();
        let mut request = super::tests::request(&root, target);
        request.adopt = Some(Adoption { record_sha256: request.sha256.clone(), archive: archive.clone() });
        let inventory = Input {
            manifest: request.manifest.clone(),
            operator_digest: request.operator_digest,
            evidence: destination.clone(),
            recovery_review: Some(request.clone()),
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        let mut props = Properties::from([
            (VERIFIED.to_vec(), b"physical owner".to_vec()),
            (OBSERVED.to_vec(), 11u64.to_le_bytes().to_vec()),
            (PROTECTED.to_vec(), 9u64.to_le_bytes().to_vec()),
            (HEAD.to_vec(), borsh::to_vec(&target).unwrap()),
            (CUSTODY.to_vec(), destination.as_os_str().as_encoded_bytes().to_vec()),
            (trust::key(1), borsh::to_vec(&from).unwrap()),
            (trust::key(2), borsh::to_vec(&target).unwrap()),
        ]);
        let record = receipt(&request, from, target, &props, &destination, &staged).unwrap();
        let old = if moved {
            let path = archive.join("original");
            fs::rename(&destination, &path).unwrap();
            path
        } else {
            destination.clone()
        };
        assert_eq!(inventory.interrupted_reader().unwrap().map(|v| v.evidence), moved.then_some(old.clone()));
        let check = |p: &Properties| check_pending(&request, from, target, p, &old, &destination, target.expires_ms, 12);
        assert!(check(&props).is_err());
        props.insert(HANDOFF.to_vec(), record);
        check(&props).unwrap();
        // A valid current time is not a substitute for a valid commit.
        assert!(check_pending(&request, from, target, &props, &old, &destination, 11, 12).is_err());
        for (key, value) in [
            (OBSERVED, 9u64.to_le_bytes().to_vec()),
            (OBSERVED, 13u64.to_le_bytes().to_vec()),
            (PROTECTED, 11u64.to_le_bytes().to_vec()),
            (VERIFIED, vec![0]),
            (HEAD, borsh::to_vec(&from).unwrap()),
        ] {
            let mut other = props.clone();
            other.insert(key.to_vec(), value);
            assert!(check(&other).is_err());
        }
        if moved {
            fs::create_dir(&destination).unwrap();
            assert!(check(&props).is_err());
            assert!(install(&destination, &archive, &staged, true, |_, _| Ok(())).is_err());
            fs::remove_dir(&destination).unwrap();
        }
        install(&destination, &archive, &staged, moved, |original, issuer| {
            if issuer == staged {
                check_pending(&request, from, target, &props, original, &destination, target.expires_ms, 12)?;
            }
            assert_eq!(props[HANDOFF], receipt(&request, from, target, &props, original, issuer)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(read(&archive.join("original").join(companion::OWNER)).unwrap(), from);
        assert_eq!(read(&destination.join(companion::OWNER)).unwrap(), target);
        assert!(check(&props).is_err());
        assert!(inventory.interrupted_reader().unwrap().is_none());
    }
}
