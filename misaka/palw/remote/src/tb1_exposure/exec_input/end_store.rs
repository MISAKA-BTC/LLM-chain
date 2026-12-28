use kaspa_hashes::Hash64;
use kaspa_utils::storage_budget::{LocalVolumeHold, StorageBudget, StorageCategory, allocated_bytes};
use std::{io, path::Path, sync::Arc};

pub(super) fn persist_end(directory: &Path, original: Hash64, wire: &[u8], budget: Option<&Arc<StorageBudget>>) -> io::Result<()> {
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Write},
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    };
    let path = directory.join(format!("{original}.end"));
    let existing = || -> io::Result<bool> {
        let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "expected regular retained QF1 End file"));
        }
        let mut bytes = Vec::new();
        (&mut file).take(wire.len() as u64 + 1).read_to_end(&mut bytes)?;
        if bytes != wire {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "conflicting retained QF1 End disclosure"));
        }
        file.sync_all()?;
        Ok(true)
    };
    let holder = File::open(directory)?;
    if existing()? {
        return holder.sync_all();
    }
    // All publishers take the same crash-released lock before allocating a new file.
    // SAFETY: holder owns this open descriptor until the directory sync below completes.
    if unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if existing()? {
        return holder.sync_all();
    }
    let bytes = wire.len() as u64;
    let defer = |error| io::Error::new(io::ErrorKind::WouldBlock, format!("QF1 holder volume: {error}"));
    let (mut reservation, _local) = if let Some(budget) = budget {
        // Include completed writes by other processes before admitting this write.
        budget.refresh_measurement();
        let hold = budget.reserve(StorageCategory::PalwRetained, bytes).map_err(defer)?;
        hold.check_fresh_allocation(directory).map_err(defer)?;
        (Some(hold), None)
    } else {
        (None, Some(LocalVolumeHold::acquire(directory, bytes, Default::default())?))
    };
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    pending.write_all(wire)?;
    pending.as_file().sync_all()?;
    let actual = allocated_bytes(&pending.as_file().metadata()?);
    if let Some(hold) = &mut reservation {
        hold.ensure(actual).map_err(defer)?;
    }
    match pending.persist_noclobber(&path) {
        Ok(_) => {
            // Keep the publication charged even if the directory sync fails.
            if let Some(hold) = &mut reservation {
                hold.handoff_retained(actual);
            }
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists && existing()? => (),
        Err(e) => return Err(e.error),
    }
    holder.sync_all()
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
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                match persist_end(dir, Hash64::from_bytes([id; 64]), &vec![id; 16384], Some(&budget)) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    result => {
                        result.unwrap();
                        break;
                    }
                }
            }
            return;
        }

        let holder = tempfile::tempdir().unwrap();
        // A separate process budget measured the empty holder before the children started.
        let mut small = StorageBudgetConfig::for_cap(node.path().into(), 16 * 1024);
        small.safety_margin_bytes = 0;
        small.qf1_holder_dir = Some(holder.path().into());
        small.budgets[StorageCategory::PalwRetained.index()] = small.cap_bytes;
        let stale = StorageBudget::new(small);
        drop(stale.reserve(StorageCategory::PalwRetained, 16384).unwrap());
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
        let third = Hash64::from_bytes([3; 64]);
        let error = persist_end(holder.path(), third, &vec![3; 16384], Some(&stale)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(!holder.path().join(format!("{third}.end")).exists());
        let measured = observer.refresh();
        assert!(measured.usage_known);
        assert_eq!(measured.scanned[StorageCategory::PalwRetained.index()], expected);
        assert_eq!(measured.charge_total, expected);
        drop(observer);
        assert_eq!(open(holder.path()).refresh().charge_total, expected);
    }

    #[test]
    fn busy_holder_defers_only_new_material_and_releases_on_close() {
        use std::{fs::File, os::fd::AsRawFd};
        let dir = tempfile::tempdir().unwrap();
        let first = Hash64::from_bytes([4; 64]);
        let second = Hash64::from_bytes([5; 64]);
        persist_end(dir.path(), first, b"first", None).unwrap();
        let busy = File::open(dir.path()).unwrap();
        // SAFETY: busy owns the descriptor until dropped below.
        assert_eq!(unsafe { libc::flock(busy.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        persist_end(dir.path(), first, b"first", None).unwrap();
        assert_eq!(persist_end(dir.path(), first, b"other", None).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(persist_end(dir.path(), second, b"second", None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        drop(busy);
        persist_end(dir.path(), second, b"second", None).unwrap();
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
        let category = StorageCategory::PalwRetained;
        let allowance = 64 * 1024;
        config.budgets[category.index()] = allowance;
        config.qf1_holder_dir = Some(dir.path().into());
        let budget = StorageBudget::new(config);
        budget.refresh();
        let save = |wire: &[u8]| persist_end(dir.path(), original, wire, Some(&budget));
        assert_eq!(save(&vec![1; allowance as usize + 1]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        save(b"x").unwrap();
        let actual = allocated_bytes(&std::fs::metadata(dir.path().join(format!("{original}.end"))).unwrap());
        assert_eq!(budget.snapshot().reserved[category.index()], actual);
        budget.refresh_measurement();
        let scanned = budget.snapshot();
        assert_eq!(scanned.reserved[category.index()], 0);
        assert_eq!(scanned.scanned[category.index()], actual);
        let _held = budget.reserve(category, allowance).unwrap();
        assert_eq!(
            persist_end(dir.path(), Hash64::from_bytes([9; 64]), b"z", Some(&budget)).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        save(b"x").unwrap();
        assert_eq!(save(b"y").unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(dir.path().join(format!("{original}.end"))).unwrap(), b"x");
    }
}
