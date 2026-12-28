//! Process-local producer holds. Other processes may consume space during a draw,
//! so resample at each write and still require durable publication to succeed.
use kaspa_utils::storage_budget::{self, StorageCategory, StorageReservation};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(unix)]
type Volume = u64;
#[cfg(not(unix))]
type Volume = std::ffi::OsString;

fn volume(dir: &Path) -> Result<Volume, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        dir.metadata().map(|m| m.dev()).map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        let path = dir.canonicalize().map_err(|e| e.to_string())?;
        path.components().next().map(|c| c.as_os_str().to_owned()).ok_or_else(|| "missing retention volume".into())
    }
}

static PENDING: Mutex<BTreeMap<Volume, u64>> = Mutex::new(BTreeMap::new());

struct LocalHold {
    volume: Volume,
    bytes: u64,
}

impl LocalHold {
    fn resize(&mut self, bytes: u64, space: impl FnOnce() -> Option<(u64, u64)>) -> Result<(), String> {
        let mut pending = PENDING.lock().map_err(|_| "retention ledger unavailable")?;
        let (free, total) = space().ok_or("cannot measure retention volume")?;
        let requested = pending
            .get(&self.volume)
            .copied()
            .unwrap_or_default()
            .checked_sub(self.bytes)
            .and_then(|n| n.checked_add(bytes))
            .ok_or("retention reservation overflow")?;
        if !super::unbudgeted_attempt_storage_available(free, total, requested) {
            return Err(format!(
                "retention volume insufficient: free={free} pending_including_attempt={requested} reserve={}",
                crate::palw_retention::retention_reserve_bytes_v1(total)
            ));
        }
        pending.insert(self.volume.clone(), requested);
        self.bytes = bytes;
        Ok(())
    }

    fn release(&mut self, bytes: u64) {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(total) = pending.get_mut(&self.volume) {
            *total -= bytes;
            self.bytes -= bytes;
            if *total == 0 {
                pending.remove(&self.volume);
            }
        }
    }
}

impl Drop for LocalHold {
    fn drop(&mut self) {
        self.release(self.bytes);
    }
}

pub(super) struct AttemptStorage {
    dir: PathBuf,
    budget: Option<StorageReservation>,
    local: Option<LocalHold>,
}

fn check_margin(dir: &Path, reservation: &StorageReservation) -> Result<(), String> {
    let required = reservation.required_free_before_retained_write().ok_or("retention margin overflow")?;
    let (free, _) = crate::palw_retention::volume_space_v1(dir).ok_or("cannot measure retention volume")?;
    if free < required {
        return Err(format!("retention volume insufficient: pending_with_margin={required} free={free}"));
    }
    Ok(())
}

impl AttemptStorage {
    pub(super) fn acquire(dir: &Path, quote: u64) -> Result<Self, String> {
        let budget = storage_budget::reserve_global(StorageCategory::PalwRetained, quote).map_err(|e| e.to_string())?;
        let local = if let Some(reservation) = &budget {
            check_margin(dir, reservation)?;
            None
        } else {
            let mut hold = LocalHold { volume: volume(dir)?, bytes: 0 };
            hold.resize(quote, || crate::palw_retention::volume_space_v1(dir))?;
            Some(hold)
        };
        Ok(Self { dir: dir.to_owned(), budget, local })
    }

    /// The budget counts the whole attempt until handoff to its scanner.
    /// The unbudgeted ledger counts only bytes not yet reflected in free space.
    pub(super) fn write<T>(&mut self, bytes: u64, publish: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if let Some(reservation) = &mut self.budget {
            if !storage_budget::global_writable() {
                return Err("retention storage budget paused".into());
            }
            reservation.ensure(bytes).map_err(|e| e.to_string())?;
            check_margin(&self.dir, reservation)?;
        }
        if let Some(hold) = &mut self.local {
            if volume(&self.dir)? != hold.volume {
                return Err("retention volume changed during execution".into());
            }
            hold.resize(hold.bytes.max(bytes), || crate::palw_retention::volume_space_v1(&self.dir))?;
        }
        let result = publish();
        if let Some(reservation) = &mut self.budget {
            // A failing multi-file write may already have installed a prefix.
            reservation.handoff_retained(bytes);
        }
        if let Some(hold) = &mut self.local {
            hold.release(bytes);
        }
        result
    }
}

/// Panel writes use the same volume ledger as in-flight producer attempts.
/// A rename can have committed before a later sync error. In either case
/// keep the quoted prefix charged until the next complete storage scan.
pub(crate) struct PanelWrite(AttemptStorage);

impl Drop for PanelWrite {
    fn drop(&mut self) {
        if let Some(reservation) = &mut self.0.budget {
            reservation.handoff_retained(reservation.bytes());
        }
    }
}

pub(crate) fn reserve_panel_write(path: &Path, bytes: u64) -> std::io::Result<PanelWrite> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let storage = AttemptStorage::acquire(dir, bytes).map_err(std::io::Error::other)?;
    if let Some(reservation) = &storage.budget {
        reservation.check_fresh_allocation(dir).map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    Ok(PanelWrite(storage))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_publication_holds_possible_partial_output_and_releases_unused_quote() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = storage_budget::StorageBudgetConfig::for_cap(dir.path().to_owned(), 1 << 30);
        config.safety_margin_bytes = 0;
        config.physical_margin_bytes = 0;
        let budget = storage_budget::StorageBudget::with_probe(config, std::sync::Arc::new(|_| Some(1 << 30)));
        budget.refresh_measurement();
        let category = StorageCategory::PalwRetained;
        let mut storage =
            AttemptStorage { dir: dir.path().to_owned(), budget: Some(budget.reserve(category, 1024).unwrap()), local: None };
        assert!(storage.write::<()>(u64::MAX, || panic!("unfunded write")).is_err());
        assert!(storage.write::<()>(128, || Err("write failed".into())).is_err());
        drop(storage);
        assert_eq!(budget.snapshot().reserved[category.index()], 128);
        budget.refresh_measurement();
        assert_eq!(budget.snapshot().reserved[category.index()], 0);
    }

    #[test]
    fn concurrent_attempts_preserve_margin_and_release_refused_growth() {
        #[cfg(unix)]
        let id = u64::MAX;
        #[cfg(not(unix))]
        let id = Volume::from("test-retention-volume");
        let total = 100 << 30;
        let floor = crate::palw_retention::retention_reserve_bytes_v1(total);
        let free = || Some((floor + 100, total));
        let mut first = LocalHold { volume: id.clone(), bytes: 0 };
        let mut second = LocalHold { volume: id, bytes: 0 };
        first.resize(80, free).unwrap();
        assert!(second.resize(21, free).is_err());
        second.resize(20, free).unwrap();
        assert!(first.resize(81, free).is_err());
        assert!(first.resize(u64::MAX, free).is_err());
        assert!(first.resize(80, || None).is_err());
        assert!(first.resize(80, || Some((floor + 99, total))).is_err());
        assert_eq!(first.bytes, 80);
        first.release(50);
        first.resize(30, || Some((floor + 50, total))).unwrap();
        drop(first);
        second.resize(100, free).unwrap();
    }
}
