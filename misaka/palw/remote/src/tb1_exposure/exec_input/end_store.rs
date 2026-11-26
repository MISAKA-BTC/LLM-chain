use kaspa_hashes::Hash64;
use kaspa_utils::storage_budget::{StorageBudget, StorageCategory, volume_free_bytes};
use std::{io, path::Path, sync::Arc};

pub(super) fn persist_end(directory: &Path, original: Hash64, wire: &[u8], budget: Option<&Arc<StorageBudget>>) -> io::Result<()> {
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Write},
        os::unix::fs::OpenOptionsExt,
    };
    let path = directory.join(format!("{original}.end"));
    let existing = || -> io::Result<()> {
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "expected regular retained QF1 End file"));
        }
        let mut bytes = Vec::new();
        (&mut file).take(wire.len() as u64 + 1).read_to_end(&mut bytes)?;
        if bytes != wire {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "conflicting retained QF1 End disclosure"));
        }
        file.sync_all()
    };
    match existing() {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // The holder may live on another volume than the node's managed root.
            let _reservation = if let Some(budget) = budget {
                let bytes = wire.len() as u64;
                let free = volume_free_bytes(directory)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "cannot measure QF1 holder volume"))?;
                if free.saturating_sub(budget.config().physical_margin_bytes) < bytes {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "insufficient space on QF1 holder volume"));
                }
                Some(
                    budget
                        .reserve(StorageCategory::PalwRetained, bytes)
                        .map_err(|error| io::Error::new(io::ErrorKind::WouldBlock, error))?,
                )
            } else {
                None
            };
            let mut pending = tempfile::NamedTempFile::new_in(directory)?;
            pending.write_all(wire)?;
            pending.as_file().sync_all()?;
            match pending.persist_noclobber(&path) {
                Ok(_) => return File::open(directory)?.sync_all(),
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => existing()?,
                Err(e) => return Err(e.error),
            }
        }
        Err(e) => return Err(e),
    }
    File::open(directory)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_utils::storage_budget::StorageBudgetConfig;

    #[test]
    fn reopened_node_charges_disclosures_published_by_two_processes() {
        use std::{env, fs, process::Command};
        const HOLDER: &str = "MISAKA_TEST_SHARED_QF1_HOLDER";
        const WRITER: &str = "MISAKA_TEST_QF1_WRITER_ID";
        let node = tempfile::tempdir().unwrap();
        let open = |dir: &Path| {
            let mut config = StorageBudgetConfig::for_cap(node.path().to_owned(), 1 << 20);
            config.qf1_holder_dir = Some(dir.to_owned());
            StorageBudget::new(config)
        };
        if let Some(dir) = env::var_os(HOLDER) {
            let dir = Path::new(&dir);
            let id: u8 = env::var(WRITER).unwrap().parse().unwrap();
            let budget = open(dir);
            persist_end(dir, Hash64::from_bytes([id; 64]), &vec![id; 16384], Some(&budget)).unwrap();
            return;
        }

        let holder = tempfile::tempdir().unwrap();
        let observer = open(holder.path());
        assert_eq!(observer.refresh().charge_total, 0);
        let mut children = Vec::new();
        for id in [1, 2] {
            children.push(
                Command::new(env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1"])
                    .env(HOLDER, holder.path())
                    .env(WRITER, id.to_string())
                    .spawn()
                    .unwrap(),
            );
        }
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }
        let mut expected = 0;
        for id in [1, 2] {
            let path = holder.path().join(format!("{}.end", Hash64::from_bytes([id; 64])));
            assert_eq!(fs::read(&path).unwrap(), vec![id; 16384]);
            expected += kaspa_utils::storage_budget::allocated_bytes(&fs::metadata(path).unwrap());
        }
        assert!(expected > 0);
        let measured = observer.refresh();
        assert!(measured.usage_known);
        assert_eq!(measured.scanned[StorageCategory::PalwRetained.index()], expected);
        assert_eq!(measured.charge_total, expected);
        drop(observer);
        assert_eq!(open(holder.path()).refresh().charge_total, expected);
    }

    #[test]
    fn enforces_free_space_on_the_disclosure_volume_before_creating_a_file() {
        let node = tempfile::tempdir().unwrap();
        let holder = tempfile::tempdir().unwrap();
        let mut config = StorageBudgetConfig::for_cap(node.path().into(), 1 << 20);
        config.physical_margin_bytes = u64::MAX;
        let budget = StorageBudget::new(config);
        budget.refresh();
        let error = persist_end(holder.path(), Hash64::from_bytes([8; 64]), b"end", Some(&budget)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(error.to_string().contains("holder volume"));
        assert_eq!(holder.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn refuses_new_disclosures_but_rechecks_existing_bytes_under_pressure() {
        let dir = tempfile::tempdir().unwrap();
        let original = Hash64::from_bytes([7; 64]);
        let mut config = StorageBudgetConfig::for_cap(dir.path().into(), 1 << 20);
        config.physical_margin_bytes = 0;
        config.budgets[StorageCategory::PalwRetained.index()] = 1;
        let budget = StorageBudget::new(config);
        budget.refresh();
        let save = |wire: &[u8]| persist_end(dir.path(), original, wire, Some(&budget));
        assert_eq!(save(b"xx").unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        save(b"x").unwrap();
        let _held = budget.reserve(StorageCategory::PalwRetained, 1).unwrap();
        save(b"x").unwrap();
        assert_eq!(save(b"y").unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(dir.path().join(format!("{original}.end"))).unwrap(), b"x");
    }
}
