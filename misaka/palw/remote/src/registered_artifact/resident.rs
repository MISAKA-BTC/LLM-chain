//! Optional local sources for the same resident owner, producer and reviewers.
//! The operator pins this table through the exact settings path. A request
//! can only select an already listed class and inventory in its own domain.
use super::{Deserialize, File, Hash64, Path, PathBuf, Read, fs, io};
use std::{collections::HashSet, os::unix::fs::OpenOptionsExt};

const PREFIX: &str = "resident-models-v1-";
const LIMIT: u64 = 64 << 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    version: u16,
    network: Hash64,
    models: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Entry {
    class_id: Hash64,
    inventory_root: Hash64,
    path: PathBuf,
    // Checked against the file at provisioning. At execution the ordinary
    // TIR reader authenticates the registered inventory and class directly.
    sha256: String,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or changed resident model inventory")
}

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.strip_prefix(PREFIX)?.strip_suffix(".json")
}

impl Catalog {
    pub(super) fn read(path: &Path) -> io::Result<Option<(Self, Hash64)>> {
        let Some(expected) = name(path) else { return Ok(None) };
        if !path.is_absolute() || path.canonicalize()? != path || expected.len() != 128 {
            return Err(invalid());
        }
        let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || !(1..=LIMIT).contains(&meta.len()) {
            return Err(invalid());
        }
        let mut raw = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut raw)?;
        let digest = blake2b_simd::blake2b(&raw);
        if raw.len() as u64 != meta.len() || expected != digest.to_hex().as_str() {
            return Err(invalid());
        }
        let table: Self = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        if table.version != 1 || table.network == Hash64::default() || !(1..=64).contains(&table.models.len()) {
            return Err(invalid());
        }
        let mut paths = HashSet::new();
        let mut previous = None;
        for row in &table.models {
            let id = row.class_id.to_string();
            if previous.as_ref().is_some_and(|last| last >= &id)
                || row.class_id == Hash64::default()
                || row.inventory_root == Hash64::default()
                || row.sha256.len() != 64
                || !row.sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                || !row.path.is_absolute()
                || name(&row.path).is_some()
                || !paths.insert(&row.path)
            {
                return Err(invalid());
            }
            previous = Some(id);
        }
        Ok(Some((table, Hash64::from_bytes(*digest.as_array()))))
    }

    pub(super) fn resolve(&self, network: Hash64, class: Hash64, root: Hash64) -> io::Result<PathBuf> {
        let row = self
            .models
            .iter()
            .find(|row| self.network == network && row.class_id == class && row.inventory_root == root)
            .ok_or_else(invalid)?;
        let meta = fs::symlink_metadata(&row.path)?;
        if !meta.is_file() || meta.len() == 0 || row.path.canonicalize()? != row.path {
            return Err(invalid());
        }
        Ok(row.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registered_artifact::LocalSelection;
    use serde_json::json;

    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn write(root: &Path, models: Vec<serde_json::Value>) -> PathBuf {
        let raw = serde_json::to_vec(&json!({"network":h(90),"version":1,"models":models})).unwrap();
        let path = root.join(format!("{PREFIX}{}.json", blake2b_simd::blake2b(&raw).to_hex()));
        fs::write(&path, raw).unwrap();
        path
    }
    fn entry(root: &Path, n: u8) -> serde_json::Value {
        json!({"classId":h(n),"inventoryRoot":h(n+10),"sha256":"8".repeat(64),"path":root.join(n.to_string())})
    }

    #[test]
    fn all_six_are_selected_only_by_their_own_network_class_and_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = write(&root, (1..=6).map(|i| entry(&root, i)).collect());
        let table = LocalSelection::read(&path).unwrap();
        for i in 1..=6 {
            let file = root.join(i.to_string());
            fs::write(&file, b"not an authenticated TIR").unwrap();
            let (located, stamp) = table.resolve(h(90), h(i), h(i + 10)).unwrap();
            assert_eq!(located, file);
            assert!(stamp.is_some());
            assert!(table.resolve(h(91), h(i), h(i + 10)).is_none());
            assert!(table.resolve(h(90), h(i), h(i + 11)).is_none());
            assert!(super::super::open_selected(&path, h(90), h(i), h(i + 10)).is_err());
        }
        fs::remove_file(root.join("1")).unwrap();
        assert!(table.resolve(h(90), h(1), h(11)).is_none());
        assert!(table.resolve(h(90), h(2), h(12)).is_some());
        fs::write(&path, b"{}").unwrap();
        assert!(LocalSelection::read(&path).is_none());
        fs::remove_file(&path).unwrap();
        assert!(Catalog::read(&path).is_err());
    }

    #[test]
    fn unordered_duplicate_and_redirected_entries_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let a = entry(&root, 1);
        let b = entry(&root, 2);
        let mut same = b.clone();
        same["path"] = a["path"].clone();
        for rows in [vec![b, a.clone()], vec![a.clone(), a.clone()], vec![a.clone(), same]] {
            assert!(Catalog::read(&write(&root, rows)).is_err());
        }
        let path = write(&root, vec![a]);
        fs::write(root.join("2"), b"foreign").unwrap();
        std::os::unix::fs::symlink(root.join("2"), root.join("1")).unwrap();
        assert!(LocalSelection::read(&path).unwrap().resolve(h(90), h(1), h(11)).is_none());
    }
}
