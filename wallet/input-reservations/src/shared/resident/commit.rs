//! The commit point is still the wallet's single pending -> held rename.
//! The writer stores a complete private recovery image after preparing
//! every shard and BEFORE that rename. No signed bytes enter this volume.
use super::*;

// Caller holds the contested shard. A bare index entry, an interrupted
// wallet save or a partial release cannot invalidate a local recovery image.
fn verify_winner(root: &Path, owner: &[u8; 64], key: &[u8; 64]) -> io::Result<Vec<Hash64>> {
    let (_, other) = record(&root.join(name(key)))?.ok_or_else(invalid)?;
    if other == *owner {
        return Err(invalid());
    }
    let keys = index::enrollment_keys(root, &other)?;
    if keys.binary_search_by_key(key, |k| k.as_bytes()).is_err() {
        return Err(invalid());
    }
    let winner = RequiredHold { owner: Hash64::from_bytes(other), keys };
    winner.verify_bounded(root, other, 65_536)?;
    Ok(winner.keys)
}

impl Membership {
    /// Selection hint only. Ignore an abandoned pre-commit link so that a
    /// proposal can reach commit_resident, which rechecks under the shard locks.
    /// Never treat a missing primary link with an index entry as available.
    pub fn resident_busy(&self, key: Hash64) -> io::Result<bool> {
        self.with_target(|t| {
            let key = key.as_bytes();
            if index::occupied(&t.path, &key)? {
                return Ok(true);
            }
            let Some((file, id)) = record(&t.path.join(name(&key)))? else {
                return sealed_resident_keys(&t.path, &[key]);
            };
            let pending = t.path.join(format!("{}.pending", name(&id)));
            Ok(!same(&file, &pending)?
                || record(&pending.with_extension("held"))?.is_some()
                || record(&pending.with_extension("wallet-saving"))?.is_some()
                || record(&pending.with_extension("releasing"))?.is_some()
                || index::indexed(&t.path, &id)?)
        })
    }
    /// False means another writer demonstrably won before this commit.
    /// Unavailable or inconsistent storage always returns an error.
    pub fn commit_resident(&self, group: &RequiredHold, recover: bool, stage: impl FnOnce() -> io::Result<()>) -> io::Result<bool> {
        self.commit_checked(group, recover, None, stage)
    }

    pub fn commit_resident_for(
        &self,
        group: &RequiredHold,
        recover: bool,
        genesis: Hash64,
        policy: Hash64,
        inputs: &[(kaspa_consensus_core::tx::TransactionOutpoint, Hash64, Hash64)],
        stage: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        self.commit_checked(group, recover, Some((genesis, policy, inputs)), stage)
    }

    fn commit_checked(
        &self,
        group: &RequiredHold,
        recover: bool,
        requested: Option<(Hash64, Hash64, &[(kaspa_consensus_core::tx::TransactionOutpoint, Hash64, Hash64)])>,
        stage: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        if group.owner == Hash64::default() || !(1..=192).contains(&group.keys.len()) {
            return Err(invalid());
        }
        self.with_target(|t| {
            let owner = t.owner(group.owner.as_bytes());
            let keys = group.keys.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
            let pending = t.path.join(format!("{}.pending", name(&owner)));
            let held = pending.with_extension("held");
            let (dir, locks) = lock_shards(&t.path, &keys)?;
            let transfer = requested.map(|(genesis, policy, inputs)| jobs::Transfer::for_grant(t, group, genesis, policy, inputs)).transpose()?;
            jobs::check_inputs(&t.path, &keys, transfer.as_ref())?;
            if record(&pending.with_extension("wallet-saving"))?.is_some() || record(&pending.with_extension("releasing"))?.is_some() {
                return Err(invalid());
            }
            let prepared = if record(&held)?.is_some() {
                if !recover {
                    return Err(invalid());
                }
                // Finish the index if interrupted just after the held rename.
                prepare_locked(&t.path, owner, &keys, Mode::Held, dir, locks)?
            } else {
                if index::indexed(&t.path, &owner)? {
                    return Err(invalid());
                }
                let original = if recover {
                    // Staging follows the sync of every pending link. Never
                    // replace any of them via LegacyReplay during recovery.
                    let (file, prior) = record(&pending)?.ok_or_else(invalid)?;
                    if prior != owner {
                        return Err(invalid());
                    }
                    Some(file)
                } else {
                    None
                };
                let mut contested = BTreeSet::new();
                let mut links = 1u64;
                for key in &keys {
                    if contested.contains(key) {
                        continue;
                    }
                    if index::occupied(&t.path, key)? {
                        // Verify each competing group once even if all 192
                        // requested keys were taken by a single writer.
                        for other in verify_winner(&t.path, &owner, key)? {
                            if keys.binary_search(&other.as_bytes()).is_ok() {
                                contested.insert(other.as_bytes());
                            }
                        }
                    } else if let Some(file) = &original {
                        if !same(file, &t.path.join(name(key)))? {
                            return Err(invalid());
                        }
                        links += 1;
                    }
                }
                if let Some(file) = &original {
                    if file.metadata()?.nlink() != links {
                        return Err(invalid());
                    }
                }
                if !contested.is_empty() {
                    return Ok(false);
                }
                if recover {
                    if sealed_resident_keys(&t.path, &keys)? {
                        return Err(invalid());
                    }
                    Preparation {
                        dir,
                        _locks: locks,
                        publish: Some((pending, held)),
                        fresh_entries: Vec::new(),
                        inventory: Some((t.path.clone(), owner, keys)),
                    }
                } else {
                    prepare_locked(&t.path, owner, &keys, Mode::Fresh, dir, locks)?
                }
            };
            // The marker must precede the local image. A crashed writer
            // cannot tell RepairLinks on a different host it needs the
            // prepared inode. This marker does not grant any spend right.
            let marked = resident_stage(&t.path, &owner, prepared.publish.is_some())?;
            stage()?;
            prepared.commit()?;
            group.verify_bounded(&t.path, owner, 192)?;
            if marked {
                fs::remove_file(t.path.join(format!("resident-stage-{}", name(&owner))))?;
                t.guard.sync_all()?;
            }
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> io::Result<(tempfile::TempDir, Membership, Membership, RequiredHold)> {
        let dir = tempfile::tempdir()?;
        let [a, b, book] = ["a", "b", "book"].map(|s| dir.path().join(s));
        let header = initialize(&book, 2)?;
        assert!(!enroll(&a, &book, header.book, 0, |_| Ok(vec![]))?);
        assert!(enroll(&b, &book, header.book, 1, |_| Ok(vec![]))?);
        let grant = RequiredHold { owner: Hash64::from_u64_word(101), keys: vec![Hash64::from_u64_word(3)] };
        Ok((dir, Membership::open(&a)?.unwrap(), Membership::open(&b)?.unwrap(), grant))
    }
    #[test]
    fn resident_recovery_needs_its_prepared_or_committed_owner() -> io::Result<()> {
        let (_dir, a, b, g) = setup()?;
        assert!(a.commit_resident(&g, true, || panic!("missing both names")).is_err());
        assert!(a.commit_resident(&g, false, || Err(io::Error::other("local sync interrupted"))).is_err());
        assert!(a.hold(&g, true).is_err());
        assert!(!a.resident_busy(g.keys[0])?);
        assert!(a.commit_resident(&g, true, || Ok(()))?);
        assert!(a.commit_resident(&g, true, || Ok(()))?);
        assert!(!b.commit_resident(&g, false, || panic!("competing grant must not be staged"))?);
        a.hold(&g, true)
    }
    #[test]
    fn repair_from_another_home_preserves_the_private_recovery_preparation() -> io::Result<()> {
        let (dir, a, _, g) = setup()?;
        assert!(a.commit_resident(&g, false, || Err(ErrorKind::Interrupted.into())).is_err());
        let path = dir.path().join("book").join(name(&g.keys[0].as_bytes()));
        let inode = path.symlink_metadata()?.ino();
        let home = dir.path().join("b");
        drop(prepare(&home, [51; 64], &[[43; 64]], Mode::Fresh)?);
        assert_eq!(repair_links(&home)?.discarded_preparations, 1);
        assert_eq!(path.symlink_metadata()?.ino(), inode);
        assert!(a.commit_resident(&g, true, || Ok(()))?);
        assert_eq!(path.symlink_metadata()?.ino(), inode);
        a.hold(&g, true)
    }

    #[test]
    fn another_home_can_win_only_before_the_pending_rename() -> io::Result<()> {
        let (_dir, a, b, g) = setup()?;
        assert!(a.commit_resident(&g, false, || Err(io::Error::other("crash before commit"))).is_err());
        assert!(b.commit_resident(&g, false, || Ok(()))?);
        assert!(!a.commit_resident(&g, true, || panic!("lost preparation"))?);
        b.hold(&g, true)
    }
    #[test]
    fn a_missing_pending_link_cannot_be_recreated_from_local_stage() -> io::Result<()> {
        let (dir, a, b, g) = setup()?;
        assert!(a.commit_resident(&g, false, || Err(ErrorKind::Interrupted.into())).is_err());
        let link = dir.path().join("book").join(name(&g.keys[0].as_bytes()));
        fs::remove_file(&link)?;
        assert!(a.commit_resident(&g, true, || panic!("missing pending link")).is_err());
        assert!(!link.exists());
        let independent = RequiredHold { owner: Hash64::from_u64_word(109), keys: vec![Hash64::from_u64_word(4)] };
        assert!(b.commit_resident(&independent, false, || Ok(()))?);
        Ok(())
    }
    #[test]
    fn index_without_primary_and_protected_wallet_save_do_not_discard_stage() -> io::Result<()> {
        let (dir, a, _, g) = setup()?;
        let book = dir.path().join("book");
        let other = dir.path().join("b");
        assert!(a.commit_resident(&g, false, || Err(ErrorKind::Interrupted.into())).is_err());
        let key = g.keys[0].as_bytes();
        let mut payment = prepare(&other, [12; 64], &[key], Mode::Fresh)?;
        payment.protect_wallet_save()?;
        drop(payment);
        assert!(a.commit_resident(&g, true, || panic!("provisional save")).is_err());
        prepare(&other, [12; 64], &[key], Mode::Held)?.commit()?;
        let link = book.join(name(&key));
        let (_, winner) = record(&link)?.unwrap();
        fs::remove_file(&link)?;
        assert!(a.resident_busy(g.keys[0])?);
        assert!(a.commit_resident(&g, true, || panic!("orphan index")).is_err());
        fs::hard_link(book.join(format!("{}.held", name(&winner))), link)?;
        assert!(!a.commit_resident(&g, true, || panic!("verified conflict"))?);
        Ok(())
    }
    #[test]
    fn missing_held_link_cannot_be_recreated_from_local_stage() -> io::Result<()> {
        let (dir, a, _, g) = setup()?;
        assert!(a.commit_resident(&g, false, || Ok(()))?);
        let link = dir.path().join("book").join(name(&g.keys[0].as_bytes()));
        fs::remove_file(&link)?;
        assert!(a.commit_resident(&g, true, || Ok(())).is_err());
        assert!(!link.exists());
        Ok(())
    }
}
