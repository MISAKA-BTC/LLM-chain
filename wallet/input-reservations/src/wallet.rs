//! Native wallet and EXEC use the same outpoint identity. Only a wallet
//! reservation may be released by the wallet after an exact rejection.
use super::*;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};

pub fn root() -> io::Result<PathBuf> {
    Ok(dirs::home_dir().ok_or_else(invalid)?.join(".misaka-exec-grants-v1"))
}

pub(super) fn digest(value: impl serde::Serialize) -> io::Result<Hash64> {
    let bytes = serde_json::to_vec(&value)?;
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/local-signing-journal/v1").update(&(bytes.len() as u64).to_be_bytes()).update(&bytes);
    Ok(Hash64::from_bytes(*hash.finalize().as_array()))
}

pub fn input_key(genesis: Hash64, point: TransactionOutpoint) -> io::Result<Hash64> {
    digest(("EXEC/input/v1", genesis, point))
}

/// Inspect only tracked outputs and read the pinned membership once.
/// This display snapshot never grants permission to sign or dispatch.
pub fn reserved(
    root: &Path,
    genesis: Hash64,
    points: impl IntoIterator<Item = TransactionOutpoint>,
) -> io::Result<Vec<TransactionOutpoint>> {
    with_book(root, |path| {
        let mut held = Vec::new();
        for point in points {
            if occupied_at(path, &input_key(genesis, point)?.as_bytes())? {
                held.push(point);
            }
        }
        Ok(held)
    })
}

pub struct WalletHold {
    owner: [u8; 64],
    keys: Vec<[u8; 64]>,
}

impl WalletHold {
    pub fn new(
        directory: &Path,
        genesis: Hash64,
        anchor: Hash64,
        transaction: Hash64,
        points: impl IntoIterator<Item = TransactionOutpoint>,
    ) -> io::Result<Self> {
        if !directory.is_absolute() || [genesis, anchor, transaction].contains(&Hash64::default()) {
            return Err(invalid());
        }
        let mut keys =
            points.into_iter().map(|point| input_key(genesis, point).map(|h| h.as_bytes())).collect::<io::Result<Vec<_>>>()?;
        keys.sort_unstable();
        let owner =
            digest(("wallet/payment/v1", directory.as_os_str().as_encoded_bytes(), genesis, anchor, transaction))?.as_bytes();
        Ok(Self { owner, keys })
    }

    /// Pin membership once and synchronize once for an unchanged book.
    /// This cannot create or renew an input or finish a pending writer.
    pub fn verify_saved_set(root: &Path, holds: &[WalletHold]) -> io::Result<()> {
        if holds.is_empty() {
            return Ok(());
        }
        let home = existing(root)?;
        shared::lock(&home, libc::LOCK_SH)?;
        let target = shared::target(root)?;
        let path = target.as_ref().map_or(root, |t| t.path.as_path());
        for hold in holds {
            let owner = target.as_ref().map_or(hold.owner, |t| t.owner(hold.owner));
            let prepared = prepare_inner(path, owner, &hold.keys, Mode::Held)?;
            if prepared.publish.is_some() {
                prepared.commit()?;
            }
        }
        existing(path)?.sync_all()
    }

    /// Enrollment already holds the home and volume locks. Use the
    /// wallet's exact saved-set semantics, including protected saves whose
    /// matching revision and seal have both been validated by payment_store.
    pub(super) fn verify_enrollment(&self, root: &Path, book: Option<(&Path, Hash64)>) -> io::Result<()> {
        let (path, owner) = book.map_or((root, self.owner), |(path, member)| (path, shared::scoped(member, self.owner)));
        prepare_inner(path, owner, &self.keys, Mode::Held)?.commit()
    }

    pub fn prepare(&self, root: &Path, mode: Mode) -> io::Result<Preparation> {
        prepare_set(root, self.owner, &self.keys, mode)
    }

    /// Check the complete linked set again. The caller must have durably
    /// removed the rejected row by revision CAS before calling this method.
    pub fn release_rejected(self, root: &Path) -> io::Result<()> {
        let home = existing(root)?;
        shared::lock(&home, libc::LOCK_SH)?;
        let target = shared::target(root)?;
        let (path, owner) = target.as_ref().map_or((root, self.owner), |t| (t.path.as_path(), t.owner(self.owner)));
        let held = prepare_inner(path, owner, &self.keys, Mode::Held)?;
        if held.publish.is_some() {
            return Err(invalid());
        }
        let source = path.join(format!("{}.held", name(&owner)));
        fs::rename(&source, source.with_extension("releasing"))?;
        held.dir.sync_all()?;
        index::reconcile(path, owner, &mut RepairReport::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(i: u8) -> Hash64 {
        Hash64::from_bytes([i; 64])
    }
    #[test]
    fn ordinary_wallet_and_exec_exclude_each_other_across_enrolled_homes() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [left, right, common] = ["a", "b", "shared"].map(|s| tmp.path().join(s));
        let input = TransactionOutpoint::new(h(7), 3);
        let key = input_key(h(1), input)?.as_bytes();
        let wallet = || WalletHold::new(&left, h(1), h(2), h(3), [input]);
        let header = shared::initialize(&common, 2)?;
        wallet()?.prepare(&left, Mode::Fresh)?.commit()?;
        assert!(!shared::enroll(&left, &common, header.book, 0, |_| Ok(vec![]))?);
        assert!(shared::enroll(&right, &common, header.book, 1, |_| Ok(vec![]))?);
        assert!(occupied(&right, &key)?);
        assert_eq!(reserved(&right, h(1), [input, TransactionOutpoint::new(h(7), 4)])?, vec![input]);
        assert!(reserved(&right, h(2), [input])?.is_empty());
        assert!(prepare(&right, [9; 64], &[key], Mode::Fresh).is_err());
        assert!(wallet()?.prepare(&right, Mode::Held).is_err());
        assert!(wallet()?.release_rejected(&right).is_err());
        wallet()?.prepare(&left, Mode::Held)?.commit()?;
        wallet()?.release_rejected(&left)?;
        assert!(!occupied(&right, &key)?);
        prepare(&right, [9; 64], &[key], Mode::Fresh)?.commit()?;
        assert!(shared::enroll(&left, &common, header.book, 0, |_| unreachable!())?);
        assert!(wallet()?.prepare(&left, Mode::Fresh).is_err());
        assert!(wallet()?.release_rejected(&left).is_err());
        prepare(&right, [9; 64], &[key], Mode::Held)?.commit()
    }
    #[test]
    fn interrupted_payment_cas_cannot_be_reclaimed_as_dead_pending() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("local");
        let store = tmp.path().join("outbox");
        let points = [TransactionOutpoint::new(h(1), 2), TransactionOutpoint::new(h(1), 3)];
        let hold = || WalletHold::new(&store, h(2), h(3), h(4), points);
        hold()?.prepare(&root, Mode::Fresh)?.cancel_unpublished_wallet()?;
        assert!(reserved(&root, h(2), points)?.is_empty());
        let mut reservation = hold()?.prepare(&root, Mode::Fresh)?;
        reservation.protect_wallet_save()?;
        assert!(reservation.cancel_unpublished_wallet().is_err());
        let key = input_key(h(2), points[0])?.as_bytes();
        assert!(prepare(&root, [8; 64], &[key], Mode::Fresh).is_err());
        assert!(prepare(&root, [8; 64], &[key], Mode::LegacyReplay).is_err());
        assert!(hold()?.prepare(&root, Mode::Fresh).is_err());
        assert!(hold()?.prepare(&root, Mode::LegacyReplay).is_err());
        assert!(hold()?.release_rejected(&root).is_err());
        let partial = WalletHold::new(&store, h(2), h(3), h(4), [points[0]])?;
        assert!(partial.prepare(&root, Mode::Held).is_err());
        let changed = WalletHold::new(&store, h(2), h(7), h(4), points)?;
        assert!(changed.prepare(&root, Mode::Held).is_err());
        hold()?.prepare(&root, Mode::Held)?.commit()?;
        assert_eq!(reserved(&root, h(2), points)?, points);
        hold()?.release_rejected(&root)?;
        assert!(reserved(&root, h(2), points)?.is_empty());
        Ok(())
    }

    #[test]
    fn legacy_roster_upgrade_requires_the_current_shared_wallet_owner() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        let book = temp.path().join("book");
        private(&book)?;
        let hold = WalletHold::new(temp.path(), h(1), h(2), h(3), [TransactionOutpoint::new(h(4), 0)])?;
        hold.prepare(&home, Mode::Fresh)?.commit()?;
        // A frozen local copy is not evidence of a current payment.
        assert!(hold.verify_enrollment(&home, Some((&book, h(5)))).is_err());
        assert!(!book.join(name(&hold.keys[0])).exists());
        let owner = shared::scoped(h(5), hold.owner);
        let mut pending = prepare_inner(&book, owner, &hold.keys, Mode::Fresh)?;
        pending.protect_wallet_save()?;
        drop(pending);
        assert!(hold.verify_enrollment(&home, Some((&book, h(6)))).is_err());
        hold.verify_enrollment(&home, Some((&book, h(5))))?;
        assert!(book.join(format!("{}.held", name(&owner))).exists());
        fs::remove_file(book.join(name(&hold.keys[0])))?;
        assert!(hold.verify_enrollment(&home, Some((&book, h(5)))).is_err());
        Ok(())
    }

    #[test]
    fn wallet_resume_never_recreates_a_missing_hold_or_adopts_another_store() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("book");
        let wallet = |dir: &str| {
            WalletHold::new(&tmp.path().join(dir), h(1), h(2), h(3), (0..70).map(|i| TransactionOutpoint::new(h(4), i)))
        };
        assert!(wallet("one")?.prepare(&root, Mode::Held).is_err());
        wallet("one")?.prepare(&root, Mode::LegacyReplay)?.commit()?;
        assert!(wallet("two")?.prepare(&root, Mode::Held).is_err());
        assert!(wallet("one")?.prepare(&root, Mode::Fresh).is_err());
        wallet("one")?.prepare(&root, Mode::Held)?.commit()
    }
}
