//! A second, independent hard link per item. Its inode records the complete
//! sorted set, allowing a missing link to be restored without issuing a hold.
//! This is local crash recovery, not authorization to sign or retransmit.
use super::*;
use kaspa_consensus_core::Hash64;

pub(super) const DIR: &str = ".input-sets-v1";
type Id = [u8; 64];

fn path(root: &Path, owner: &Id) -> PathBuf {
    root.join(DIR).join(format!("{}.keys", name(owner)))
}

fn present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn indexed(root: &Path, owner: &Id) -> io::Result<bool> {
    present(&path(root, owner))
}

pub(super) fn occupied(root: &Path, key: &Id) -> io::Result<bool> {
    let dir = root.join(DIR);
    if !present(&dir)? {
        return Ok(false);
    }
    existing(&dir)?;
    present(&dir.join(name(key)))
}

fn checksum(data: &[u8]) -> Id {
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/input-sets/v1").update(data);
    *hash.finalize().as_array()
}

fn read(path: &Path, owner: &Id) -> io::Result<(File, Vec<Id>)> {
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() }
        || !(192..=64 * (65_536 + 2)).contains(&meta.len()) || meta.len() % 64 != 0
    {
        return Err(invalid());
    }
    let mut data = vec![0; meta.len() as usize];
    file.read_exact(&mut data)?;
    let (body, digest) = data.split_at(data.len() - 64);
    if &body[..64] != owner || &checksum(body)[..] != digest {
        return Err(invalid());
    }
    let keys: Vec<Id> = body[64..].chunks_exact(64).map(|part| part.try_into().unwrap()).collect();
    if keys.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid());
    }
    Ok((file, keys))
}

// A foreign or substituted link must never be treated as an absent link.
fn linked(file: &File, entry: &Path) -> io::Result<bool> {
    let a = file.metadata()?;
    let b = match entry.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    if !b.is_file() || (a.dev(), a.ino()) != (b.dev(), b.ino()) {
        return Err(invalid());
    }
    Ok(true)
}

// At the final enrollment barrier, inspect earlier slots without
// requiring access to other hosts' private payer directories.
pub(super) fn enrollment_keys(root: &Path, owner: &Id) -> io::Result<Vec<Hash64>> {
    existing(&root.join(DIR))?;
    let (_, recorded) = read(&path(root, owner), owner)?;
    Ok(recorded.into_iter().map(Hash64::from_bytes).collect())
}

pub(super) fn check_existing(root: &Path, owner: &Id, keys: &[Hash64]) -> io::Result<()> {
    if !indexed(root, owner)? {
        // Older holds can be verified from their complete primary set.
        // A remaining secondary without its manifest is not an old hold.
        for key in keys {
            if occupied(root, &key.as_bytes())? {
                return Err(invalid());
            }
        }
        return Ok(());
    }
    existing(&root.join(DIR))?;
    let (file, recorded) = read(&path(root, owner), owner)?;
    if !recorded.iter().copied().eq(keys.iter().copied().map(Hash64::as_bytes))
        || file.metadata()?.nlink() != keys.len() as u64 + 1
    {
        return Err(invalid());
    }
    for key in recorded {
        if !linked(&file, &root.join(DIR).join(name(&key)))? {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Called under all original shard locks after verification of every primary
/// link. Also upgrades pre-index holds upon their first exact replay.
pub(super) fn ensure(root: &Path, owner: &Id, keys: &[Id]) -> io::Result<()> {
    let dir = private(&root.join(DIR))?;
    let manifest = path(root, owner);
    if !present(&manifest)? {
        let mut body = Vec::with_capacity((keys.len() + 1) * 64);
        body.extend_from_slice(owner);
        for key in keys {
            body.extend_from_slice(key);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(root.join(DIR))?;
        tmp.write_all(&body)?;
        tmp.write_all(&checksum(&body))?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&manifest).map_err(|e| e.error)?;
        dir.sync_all()?;
    }
    let (file, recorded) = read(&manifest, owner)?;
    if recorded != keys {
        return Err(invalid());
    }
    let mut missing = Vec::new();
    for key in keys {
        let entry = root.join(DIR).join(name(key));
        if !linked(&file, &entry)? {
            missing.push(entry);
        }
    }
    if file.metadata()?.nlink() != (1 + keys.len() - missing.len()) as u64 {
        return Err(invalid());
    }
    for entry in missing {
        fs::hard_link(&manifest, entry)?;
    }
    dir.sync_all()
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairReport {
    pub checked_sets: usize,
    pub restored_links: usize,
    pub completed_rejections: usize,
    pub unindexed_sets: usize,
    pub discarded_preparations: usize,
    pub protected_saves: usize,
}

/// Called exclusively during repair, or by release_rejected under all the
/// original shard locks. The release marker follows the wallet's durable
/// rejection CAS. No absence, timeout or orphaned receipt can create it.
pub(super) fn reconcile(root: &Path, owner: Id, report: &mut RepairReport) -> io::Result<()> {
    let base = root.join(name(&owner));
    let mut state = None;
    for ext in ["held", "wallet-saving", "releasing"] {
        let source = base.with_extension(ext);
        if let Some((file, id)) = record(&source)? {
            if state.is_some() || id != owner || present(&base.with_extension("pending"))? {
                return Err(invalid());
            }
            state = Some((file, source, ext == "releasing"));
        }
    }
    let (original, source, releasing) = state.ok_or_else(invalid)?;
    if source.extension().is_some_and(|s| s == "wallet-saving") {
        report.protected_saves += 1;
    }
    let manifest = path(root, &owner);
    let home = existing(root)?;
    if !present(&manifest)? {
        if !releasing {
            report.unindexed_sets += 1;
            return Ok(());
        }
        // Last cleanup barrier. Only the empty rejection marker survives.
        if original.metadata()?.nlink() != 1 {
            return Err(invalid());
        }
        fs::remove_file(source)?;
        home.sync_all()?;
        report.completed_rejections += 1;
        return Ok(());
    }
    let dir = existing(&root.join(DIR))?;
    let (index, keys) = read(&manifest, &owner)?;
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    let mut counts = [1u64; 2];
    for key in &keys {
        let entry = root.join(name(key));
        let witness = root.join(DIR).join(name(key));
        let a = linked(&original, &entry)?;
        let b = linked(&index, &witness)?;
        if !b && a == releasing {
            // No evidence for a repair, or a release in impossible order.
            return Err(invalid());
        }
        counts[0] += u64::from(a);
        counts[1] += u64::from(b);
        if a == releasing {
            primary.push(entry);
        }
        if b == releasing {
            secondary.push(witness);
        }
    }
    if counts != [original.metadata()?.nlink(), index.metadata()?.nlink()] {
        return Err(invalid());
    }
    report.checked_sets += 1;
    if releasing {
        for entry in primary {
            fs::remove_file(entry)?;
        }
        home.sync_all()?;
        for witness in secondary {
            fs::remove_file(witness)?;
        }
        dir.sync_all()?;
        fs::remove_file(manifest)?;
        dir.sync_all()?;
        fs::remove_file(source)?;
        home.sync_all()?;
        report.completed_rejections += 1;
    } else {
        for entry in primary {
            fs::hard_link(&source, entry)?;
            report.restored_links += 1;
        }
        home.sync_all()?;
        for witness in secondary {
            fs::hard_link(&manifest, witness)?;
            report.restored_links += 1;
        }
        dir.sync_all()?;
    }
    Ok(())
}

fn id(label: &str) -> io::Result<Id> {
    let id = label.parse::<Hash64>().map_err(|_| invalid())?.as_bytes();
    if name(&id) != label {
        return Err(invalid());
    }
    Ok(id)
}

// Check the index in both directions, including owners with *no* primary
// links remaining. Caller owns the book exclusively during this scan.
pub(super) fn inventory(root: &Path) -> io::Result<BTreeSet<Id>> {
    let mut owners = BTreeSet::new();
    let dir = root.join(DIR);
    if present(&dir)? {
        existing(&dir)?;
        for item in fs::read_dir(&dir)? {
            let entry = item?;
            let filename = entry.file_name();
            let label = filename.to_str().ok_or_else(invalid)?;
            if let Some(label) = label.strip_suffix(".keys") {
                owners.insert(id(label)?);
            } else if !label.starts_with(".tmp") {
                let _ = id(label)?;
                let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(entry.path())?;
                if !file.metadata()?.is_file() {
                    return Err(invalid());
                }
                let mut owner = [0; 64];
                file.read_exact(&mut owner)?;
                if !linked(&file, &path(root, &owner))? {
                    return Err(invalid());
                }
            }
        }
    }
    Ok(owners)
}

/// Repair only the authoritative book, never its frozen pre-join copy.
/// No original owner record or key set can be synthesized by this operation.
pub fn repair_links(root: &Path) -> io::Result<RepairReport> {
    let home = existing(root)?;
    shared::lock(&home, libc::LOCK_EX)?;
    let target = shared::target_locked(root, libc::LOCK_EX)?;
    let path = target.as_ref().map_or(root, |t| t.path.as_path());
    repair_exclusive(path)
}

/// Called only while holding the book exclusively. This is the same dead
/// .pending state as normal shard reclamation, including a staging inode
/// with no item links left. Protected saves and resident recovery stages
/// are retained even if no private journal is mounted on this host.
pub(super) fn repair_exclusive(path: &Path) -> io::Result<RepairReport> {
    use std::collections::BTreeMap;
    let mut owners = inventory(path)?;
    let mut pending = BTreeSet::new();
    let mut entries = BTreeMap::<Id, Vec<PathBuf>>::new();
    for item in fs::read_dir(path)? {
        let filename = item?.file_name();
        let label = filename.to_str().ok_or_else(invalid)?;
        if let Some(label) = label.strip_suffix(".pending") {
            pending.insert(id(label)?);
        } else if label.len() == 128 {
            let _ = id(label)?;
            let key = path.join(label);
            let (_, owner) = record(&key)?.ok_or_else(invalid)?;
            entries.entry(owner).or_default().push(key);
        }
        for ext in [".held", ".wallet-saving", ".releasing"] {
            if let Some(label) = label.strip_suffix(ext) {
                owners.insert(id(label)?);
            }
        }
    }
    if !pending.is_disjoint(&owners) || entries.keys().any(|id| !owners.contains(id) && !pending.contains(id)) {
        return Err(invalid());
    }
    let mut report = RepairReport::default();
    let dir = existing(path)?;
    for owner in pending {
        let source = path.join(format!("{}.pending", name(&owner)));
        let (file, marker) = record(&source)?.ok_or_else(invalid)?;
        let links = entries.remove(&owner).unwrap_or_default();
        if marker != owner || file.metadata()?.nlink() != links.len() as u64 + 1 {
            return Err(invalid());
        }
        for entry in &links {
            if !linked(&file, entry)? || present(&path.join(DIR).join(entry.file_name().ok_or_else(invalid)?))? {
                return Err(invalid());
            }
        }
        if shared::resident_stage(path, &owner, false)? {
            continue;
        }
        for entry in links {
            fs::remove_file(entry)?;
        }
        dir.sync_all()?;
        fs::remove_file(source)?;
        dir.sync_all()?;
        report.discarded_preparations += 1;
    }
    for owner in owners {
        reconcile(path, owner, &mut report)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;

    #[test]
    fn pre_index_hold_requires_the_complete_original_for_upgrade() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("book");
        let owner = [10; 64];
        let keys = [[1; 64], [2; 64]];
        let mut old = prepare(&root, owner, &keys, Mode::LegacyReplay)?;
        old.inventory = None; // simulate a writer from before the second index
        old.commit()?;
        assert_eq!(repair_links(&root)?.unindexed_sets, 1);
        assert!(prepare(&root, owner, &keys[..1], Mode::Held).is_err());
        assert!(!indexed(&root, &owner)?);
        prepare(&root, owner, &keys, Mode::Held)?.commit()?;
        assert!(indexed(&root, &owner)?);
        assert_eq!(repair_links(&root)?.unindexed_sets, 0);
        fs::remove_file(root.join(format!("{}.held", name(&owner))))?;
        assert!(repair_links(&root).is_err());
        assert!(prepare(&root, owner, &keys, Mode::LegacyReplay).is_err());
        Ok(())
    }

    #[test]
    fn enrollment_after_abandoned_preparation_does_not_freeze_the_home() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let [a, b, common] = ["a", "b", "common"].map(|s| temp.path().join(s));
        let book = shared::initialize(&common, 2)?.book;
        let keys = [[2; 64], [3; 64]];
        drop(prepare(&a, [4; 64], &keys, Mode::Fresh)?);
        prepare(&a, [5; 64], &keys[..1], Mode::Fresh)?.commit()?;
        assert!(!shared::enroll(&a, &common, book, 0, |_| Ok(vec![]))?);
        assert!(shared::enroll(&b, &common, book, 1, |_| Ok(vec![]))?);
        assert!(super::super::occupied(&b, &keys[0])?);
        assert!(!super::super::occupied(&b, &keys[1])?);
        prepare(&b, [6; 64], &keys[1..], Mode::Fresh)?.commit()
    }

    #[test]
    fn legacy_payout_lost_item_stays_reserved_across_homes_until_exact_repair() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let [a, b, common] = ["a", "b", "common"].map(|s| temp.path().join(s));
        let book = shared::initialize(&common, 2)?.book;
        let owner = [30; 64];
        let keys = [1, 2, 3, 4, 5].map(|i| [i; 64]);
        prepare(&a, owner, &keys, Mode::LegacyReplay)?.commit()?;
        assert!(!shared::enroll(&a, &common, book, 0, |_| Ok(vec![]))?);
        assert!(repair_links(&a).is_err());
        assert!(shared::enroll(&b, &common, book, 1, |_| Ok(vec![]))?);
        let item = common.join(name(&keys[3]));
        fs::remove_file(&item)?;
        assert!(super::super::occupied(&b, &keys[3])?);
        for mode in [Mode::Fresh, Mode::LegacyReplay, Mode::Held] {
            assert!(prepare(&b, [31; 64], &keys[3..4], mode).is_err());
        }
        assert!(prepare(&a, owner, &keys, Mode::LegacyReplay).is_err());
        assert!(!item.exists());
        let busy = prepare(&a, [33; 64], &[[8; 64]], Mode::Fresh)?;
        assert!(repair_links(&b).is_err());
        busy.commit()?;
        assert_eq!(repair_links(&b)?.restored_links, 1);
        assert_eq!(repair_links(&b)?.restored_links, 0);
        prepare(&a, owner, &keys, Mode::Held)?.commit()?;
        assert!(prepare(&b, owner, &keys, Mode::Held).is_err());
        assert!(prepare(&a, owner, &keys[..4], Mode::LegacyReplay).is_err());
        Ok(())
    }

    #[test]
    fn wallet_save_and_rejected_release_are_distinct_recovery_boundaries() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("book");
        let h = Hash64::from_u64_word;
        let points = [1, 2].map(|n| TransactionOutpoint::new(h(40), n));
        let hold = || WalletHold::new(temp.path(), h(1), h(2), h(3), points);
        let mut saving = hold()?.prepare(&root, Mode::Fresh)?;
        saving.protect_wallet_save()?;
        drop(saving);
        let key = input_key(h(1), points[0])?.as_bytes();
        let item = root.join(name(&key));
        let (_, owner) = record(&item)?.unwrap();
        fs::remove_file(&item)?;
        assert_eq!(reserved(&root, h(1), points)?, points);
        assert!(hold()?.prepare(&root, Mode::Held).is_err());
        assert_eq!(repair_links(&root)?.restored_links, 1);
        assert!(hold()?.release_rejected(&root).is_err());
        hold()?.prepare(&root, Mode::Held)?.commit()?;
        let source = root.join(format!("{}.held", name(&owner)));
        fs::rename(&source, source.with_extension("releasing"))?;
        fs::remove_file(&item)?;
        assert!(prepare(&root, [30; 64], &[key], Mode::LegacyReplay).is_err());
        assert!(hold()?.prepare(&root, Mode::Held).is_err());
        assert_eq!(repair_links(&root)?.completed_rejections, 1);
        assert!(reserved(&root, h(1), points)?.is_empty());
        prepare(&root, [30; 64], &[key], Mode::Fresh)?.commit()?;
        assert_eq!(repair_links(&root)?.completed_rejections, 0);
        prepare(&root, [30; 64], &[key], Mode::Held)?.commit()
    }

    #[test]
    fn damaged_or_conflicting_witness_never_reissues_a_grant() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("book");
        let owner = [10; 64];
        let keys = [[1; 64], [2; 64]];
        prepare(&root, owner, &keys, Mode::Fresh)?.commit()?;
        prepare(&root, [11; 64], &[[3; 64]], Mode::Fresh)?.commit()?;
        let primary = root.join(name(&keys[0]));
        let witness = root.join(DIR).join(name(&keys[0]));
        fs::remove_file(&witness)?;
        assert_eq!(repair_links(&root)?.restored_links, 1);
        fs::remove_file(&primary)?;
        let other = root.join(name(&[3; 64]));
        fs::hard_link(&other, &primary)?;
        assert!(repair_links(&root).is_err());
        assert!(same(&File::open(&other)?, &primary)?);
        fs::remove_file(&primary)?;
        fs::remove_file(&witness)?;
        assert!(repair_links(&root).is_err());
        assert!(!primary.exists());
        assert!(prepare(&root, owner, &keys, Mode::Held).is_err());
        assert!(prepare(&root, owner, &keys, Mode::LegacyReplay).is_err());
        Ok(())
    }

    #[test]
    fn a_lost_joined_slot_cannot_reimport_pre_rejection_wallet_links() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let [a, b, common] = ["a", "b", "common"].map(|s| temp.path().join(s));
        let book = shared::initialize(&common, 2)?.book;
        let h = Hash64::from_u64_word;
        let input = TransactionOutpoint::new(h(4), 0);
        let key = input_key(h(1), input)?.as_bytes();
        let hold = || WalletHold::new(&a, h(1), h(2), h(3), [input]);
        hold()?.prepare(&a, Mode::Fresh)?.commit()?;
        assert!(!shared::enroll(&a, &common, book, 0, |_| Ok(vec![]))?);
        assert!(shared::enroll(&b, &common, book, 1, |_| Ok(vec![]))?);
        hold()?.release_rejected(&a)?;
        assert!(a.join(name(&key)).exists());
        fs::remove_file(common.join("member-0"))?;
        assert!(shared::enroll(&a, &common, book, 0, |_| Ok(vec![])).is_err());
        assert!(repair_links(&b).is_err());
        assert!(prepare(&b, [11; 64], &[key], Mode::Fresh).is_err());
        assert!(!common.join(name(&key)).exists());
        Ok(())
    }
}
