//! Process-local producer holds. Other processes may consume space during a draw,
//! so resample at each write and still require durable publication to succeed.
use kaspa_utils::storage_budget::{self, LocalVolumeHold, StorageCategory, StorageReservation};
use std::path::{Path, PathBuf};

pub(super) struct AttemptStorage {
    dir: PathBuf,
    budget: Option<StorageReservation>,
    local: Option<LocalVolumeHold>,
}

fn check_margin(dir: &Path, reservation: &StorageReservation) -> Result<(), String> {
    let required = reservation.required_free_before_retained_write().ok_or("retention margin overflow")?;
    let (free, _) = crate::palw_retention::volume_space_v1(dir).ok_or("cannot measure retention volume")?;
    if free < required {
        return Err(format!("retention volume insufficient: pending_with_margin={required} free={free}"));
    }
    Ok(())
}

/// Pre-template scheduling hint. Never reserve or run a reclaimer here.
/// A fresh attempt still has to pass acquire() for the full quote.
pub(super) fn source_room(dir: &Path, witness_chunks: u32) -> bool {
    let Ok(bytes) = super::retention_quote::fixed_quote(witness_chunks) else { return false };
    match storage_budget::global() {
        Some(budget) => budget.check_retained_room(dir, bytes).is_ok(),
        None => LocalVolumeHold::can_acquire(dir, bytes, crate::palw_retention::RETENTION_MARGIN).is_ok(),
    }
}

impl AttemptStorage {
    pub(super) fn acquire(dir: &Path, quote: u64) -> Result<Self, String> {
        let budget = storage_budget::reserve_global(StorageCategory::PalwRetained, quote).map_err(|e| e.to_string())?;
        let local = if let Some(reservation) = &budget {
            check_margin(dir, reservation)?;
            None
        } else {
            Some(LocalVolumeHold::acquire(dir, quote, crate::palw_retention::RETENTION_MARGIN).map_err(|e| e.to_string())?)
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
            hold.ensure(bytes).map_err(|e| e.to_string())?;
        }
        let result = publish();
        if let Some(reservation) = &mut self.budget {
            // A failing multi-file write may already have installed a prefix.
            reservation.handoff_retained(bytes);
        }
        if let Some(hold) = &mut self.local {
            hold.finish_write(bytes);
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
}
