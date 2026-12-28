//! A running payer must never silently switch to standalone reservations.
//! Use the wallet's existing enrollment, shard locks, links and inventory.
use super::*;
mod commit;
mod source;

#[derive(Clone)]
pub struct Membership {
    home: PathBuf,
    id: Hash64,
    local: std::sync::Arc<File>,
    volume: std::sync::Arc<File>,
}

impl Membership {
    fn identify(target: &Target) -> Hash64 {
        Hash64::from_bytes(scoped(target.member, target.book.as_bytes()))
    }

    /// Only a home without either enrollment witness is standalone.
    pub fn open(home: &Path) -> io::Result<Option<Self>> {
        match home.join(PIN).symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                standalone(home)?;
                if home.join(HEADER).try_exists()? {
                    return Err(invalid());
                }
                return Ok(None);
            }
            Err(e) => return Err(e),
            Ok(_) => (),
        }
        let local = existing(home)?;
        lock(&local, libc::LOCK_SH)?;
        let current = resolve(home, libc::LOCK_SH, false)?.ok_or_else(waiting)?;
        if get::<(Header, Vec<Hash64>)>(&current.path.join(ROSTER))?.is_none() {
            return Err(waiting());
        }
        // Separate, unlocked descriptors pin the two original inodes across
        // calls. Never retain a shared flock across enrollment attempts.
        let home_pin = existing(home)?;
        let volume = existing(&current.path)?;
        roster::same_dir(&local, home)?;
        roster::same_dir(&current.guard, &current.path)?;
        Ok(Some(Self { home: home.into(), id: Self::identify(&current), local: home_pin.into(), volume: volume.into() }))
    }

    pub fn id(&self) -> Hash64 {
        self.id
    }

    fn with_target<T>(&self, use_book: impl FnOnce(&Target) -> io::Result<T>) -> io::Result<T> {
        let local = existing(&self.home)?;
        lock(&local, libc::LOCK_SH)?;
        let current = resolve(&self.home, libc::LOCK_SH, false)?.ok_or_else(waiting)?;
        if Self::identify(&current) != self.id || get::<(Header, Vec<Hash64>)>(&current.path.join(ROSTER))?.is_none() {
            return Err(waiting());
        }
        roster::same_dir(&self.local, &self.home)?;
        roster::same_dir(&self.volume, &current.path)?;
        let result = use_book(&current)?;
        // Do not report success from a volume replaced during publication.
        for (dir, path) in [(&local, &self.home), (&current.guard, &current.path)] {
            let pinned = dir.metadata()?;
            let live = existing(path)?.metadata()?;
            if (pinned.dev(), pinned.ino()) != (live.dev(), live.ino()) {
                return Err(waiting());
            }
        }
        check_pin(&self.home, false)?;
        Ok(result)
    }

    pub fn check_resident_target(&self, root: &Path, genesis: Hash64, policy: Hash64) -> io::Result<()> {
        self.with_target(|_| roster::check_target(&self.home, self.id, root, genesis, policy, None))
    }

    pub fn check_resident(&self, root: &Path, genesis: Hash64, policy: Hash64, groups: &[RequiredHold]) -> io::Result<()> {
        self.with_target(|_| roster::check_target(&self.home, self.id, root, genesis, policy, Some(groups)))
    }

    pub fn occupied(&self, key: Hash64) -> io::Result<bool> {
        self.with_target(|t| occupied_at(&t.path, &key.as_bytes()))
    }

    /// The payer binds up to 64 inputs, their action IDs and their journal
    /// slots in one set. The ordinary 64-key client interface is unchanged.
    pub fn hold(&self, group: &RequiredHold, existing_only: bool) -> io::Result<()> {
        const MAX: usize = 3 * 64;
        if group.owner == Hash64::default() || group.keys.is_empty() || group.keys.len() > MAX {
            return Err(invalid());
        }
        self.with_target(|t| {
            let owner = t.owner(group.owner.as_bytes());
            if !existing_only {
                let keys = group.keys.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
                // Exact recovery is allowed after a crash between shared
                // commit and the payer's original append. No new owner can
                // take even one input from that complete set.
                prepare_inner(&t.path, owner, &keys, Mode::LegacyReplay)?.commit()?;
            }
            if !index::indexed(&t.path, &owner)? {
                return Err(invalid());
            }
            group.verify_bounded(&t.path, owner, MAX)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_shared_link_or_inventory_is_not_rebuilt_by_a_journal_read() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let [a, b, book] = ["a", "b", "book"].map(|s| temp.path().join(s));
        assert!(Membership::open(&a)?.is_none());
        let header = initialize(&book, 2)?;
        assert!(!enroll(&a, &book, header.book, 0, |_| Ok(vec![]))?);
        assert!(enroll(&b, &book, header.book, 1, |_| Ok(vec![]))?);
        let member = Membership::open(&a)?.unwrap();
        let set =
            RequiredHold { owner: Hash64::from_bytes([1; 64]), keys: (2..=129u8).map(|n| Hash64::from_bytes([n; 64])).collect() };
        assert!(member.hold(&set, true).is_err());
        assert!(!member.occupied(set.keys[0])?);
        member.hold(&set, false)?;
        member.hold(&set, true)?;
        let key = name(&set.keys[1].as_bytes());
        let backup = book.join(index::DIR).join(&key);
        fs::remove_file(&backup)?;
        assert!(member.hold(&set, true).is_err());
        assert!(!backup.exists());
        assert!(occupied(&b, &set.keys[1].as_bytes())?);
        fs::remove_file(book.join(&key))?;
        assert!(member.hold(&set, true).is_err());
        assert!(!book.join(&key).exists());
        Ok(())
    }
}
