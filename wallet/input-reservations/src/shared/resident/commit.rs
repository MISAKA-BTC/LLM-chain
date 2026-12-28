//! The commit point is still the wallet's single pending -> held rename.
//! The writer stores a complete private recovery image after preparing
//! every shard and BEFORE that rename. No signed bytes enter this volume.
use super::*;

impl Membership {
    /// False means another writer demonstrably won before this commit.
    /// Unavailable or inconsistent storage always returns an error.
    pub fn commit_resident(&self, group: &RequiredHold, recover: bool, stage: impl FnOnce() -> io::Result<()>) -> io::Result<bool> {
        if group.owner == Hash64::default() || !(1..=192).contains(&group.keys.len()) {
            return Err(invalid());
        }
        self.with_target(|t| {
            let owner = t.owner(group.owner.as_bytes());
            let keys = group.keys.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
            let pending = t.path.join(format!("{}.pending", name(&owner)));
            let held = pending.with_extension("held");
            let mode = if !recover {
                Mode::Fresh
            } else if let Some((_, prior)) = record(&held)? {
                if prior != owner {
                    return Err(invalid());
                }
                // Also finish index creation after a crash immediately
                // following the rename. Every original key must still exist.
                Mode::Held
            } else {
                // The caller could only have saved an image after all links
                // were synced. Missing BOTH names is loss, never an unused slot.
                if record(&pending)?.is_none_or(|(_, prior)| prior != owner) || index::indexed(&t.path, &owner)? {
                    return Err(invalid());
                }
                Mode::LegacyReplay
            };
            let prepared = match prepare_inner(&t.path, owner, &keys, mode) {
                Ok(p) => p,
                Err(e) if e.kind() == ErrorKind::AlreadyExists && mode != Mode::Held => {
                    if record(&held)?.is_some()
                        || index::indexed(&t.path, &owner)?
                        || recover && record(&pending)?.is_none_or(|(_, prior)| prior != owner)
                    {
                        return Err(invalid());
                    }
                    return Ok(false);
                }
                Err(e) => return Err(e),
            };
            stage()?;
            prepared.commit()?;
            group.verify_bounded(&t.path, owner, 192)?;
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
        assert!(a.commit_resident(&g, true, || Ok(()))?);
        assert!(a.commit_resident(&g, true, || Ok(()))?);
        assert!(!b.commit_resident(&g, false, || panic!("competing grant must not be staged"))?);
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
