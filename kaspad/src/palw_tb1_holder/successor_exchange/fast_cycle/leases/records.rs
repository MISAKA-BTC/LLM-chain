//! Two 128-digit identifiers cannot share a filename on a 255-byte
//! filesystem. Keep one immutable record per policy, lease, seat and
//! (for a send debit) attempt. Neither consent nor wire IDs change.
use super::*;

pub(super) struct Record {
    pub(super) name: String,
    legacy: String,
}

impl LeaseSource {
    fn record_id(&self, lease: Hash64) -> Hash64 {
        digest(&[b"MISAKA/TB1/cycle-lease/journal/v2".as_slice(), self.id.as_byte_slice(), lease.as_byte_slice()].concat())
    }

    pub(super) fn peer_record(&self, lease: Hash64, seat: u8) -> Record {
        Record {
            name: format!("resident-cycle-lease-peer-v2-{}-{seat}", self.record_id(lease)),
            legacy: format!("resident-cycle-lease-peer-{}-{lease}-{seat}", self.id),
        }
    }

    pub(super) fn send_record(&self, lease: Hash64, seat: usize, index: u16) -> Record {
        Record {
            name: format!("resident-cycle-lease-send-v2-{}-{seat}-{index}", self.record_id(lease)),
            legacy: format!("resident-cycle-lease-send-{}-{lease}-{seat}-{index}", self.id),
        }
    }
}

impl Record {
    // Only an impossible legacy component may be absent due to its
    // length. A long root, failed compact lookup or any other I/O error
    // cannot certify an unused retry slot.
    fn legacy<T: Default>(&self, root: &Path, lookup: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let path = root.join(&self.legacy);
        match lookup(&path) {
            Err(e)
                if e.raw_os_error() == Some(libc::ENAMETOOLONG)
                    && self.legacy.len() > 255
                    && path.as_os_str().len() < libc::PATH_MAX as usize =>
            {
                Ok(T::default())
            }
            result => result,
        }
    }

    // A presence hint may defer work. Funding reopens all four receipts.
    pub(super) fn present(&self, root: &Path) -> io::Result<bool> {
        Ok(root.join(&self.name).try_exists()? || self.legacy(root, Path::try_exists)?)
    }

    pub(super) fn read(&self, root: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let current = bounded_packet(&root.join(&self.name), limit)?;
        let prior = self.legacy(root, |path| bounded_packet(path, limit))?;
        if current.is_some() && prior.is_some() && current != prior {
            return Err(bad("SigningStateUncertain: lease journal names disagree"));
        }
        Ok(current.or(prior))
    }

    pub(super) fn retain(&self, root: &Path, raw: &[u8]) -> io::Result<()> {
        if let Some(prior) = self.legacy(root, |path| bounded_packet(path, raw.len()))? {
            if prior != raw {
                return Err(bad("SigningStateUncertain: retained lease record changed"));
            }
        }
        retain_once(root, &self.name, raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_compact_records_must_agree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // A representable stand-in also exercises compatibility on NAME_MAX=255.
        let record = Record { name: "new".into(), legacy: "old".into() };
        std::fs::write(root.join("old"), b"old").unwrap();
        assert!(record.present(root).unwrap());
        assert_eq!(record.read(root, 3).unwrap().unwrap(), b"old");
        assert!(record.retain(root, b"new").is_err());
        record.retain(root, b"old").unwrap();
        assert_eq!(record.read(root, 3).unwrap().unwrap(), b"old");
        std::fs::write(root.join("new"), b"new").unwrap();
        assert_eq!(record.read(root, 3).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
