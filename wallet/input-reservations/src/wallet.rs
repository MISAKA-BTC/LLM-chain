//! Native wallet and EXEC use the same outpoint identity. Only a wallet
//! reservation may be released by the wallet after an exact rejection.
use super::*;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};

pub fn root() -> io::Result<PathBuf> {
    Ok(dirs::home_dir().ok_or_else(invalid)?.join(".misaka-exec-grants-v1"))
}

fn digest(value: impl serde::Serialize) -> io::Result<Hash64> {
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
        for key in self.keys {
            fs::remove_file(path.join(name(&key)))?;
        }
        held.dir.sync_all()?;
        fs::remove_file(path.join(format!("{}.held", name(&owner))))?;
        held.commit()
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
