//! In-process space commitments when the node has no configured storage cap.
//! Existing files and abandoned staging generations are already in the free-space
//! sample. Keep only future writes here. Other processes still require a fresh
//! measurement and successful durable publication.
use super::volume_space;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(unix)]
type Device = u64;
#[cfg(not(unix))]
type Device = std::ffi::OsString;

fn device(dir: &Path) -> io::Result<Device> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(dir.metadata()?.dev())
    }
    #[cfg(not(unix))]
    {
        let path = dir.canonicalize()?;
        path.components().next().map(|c| c.as_os_str().to_owned()).ok_or_else(|| io::Error::other("missing retention volume"))
    }
}

/// Minimum remaining bytes and fraction of the volume in thousandths.
/// The stricter of the two limits applies. Default imposes no extra margin.
#[derive(Clone, Copy, Default)]
pub struct VolumeMargin {
    pub minimum: u64,
    pub permille: u16,
}

impl VolumeMargin {
    pub fn bytes(self, total: u64) -> u64 {
        self.minimum.max((total / 1000).saturating_mul(u64::from(self.permille)))
    }

    pub fn fits(self, free: u64, total: u64, pending: u64) -> bool {
        self.bytes(total).checked_add(pending).is_some_and(|required| required <= free)
    }
}

struct Demand {
    bytes: u64,
    margin: VolumeMargin,
}

#[derive(Default)]
struct Volume(BTreeMap<u64, Demand>);

impl Volume {
    fn checked_slot(&self, slot: Option<u64>, demand: &Demand, (free, total): (u64, u64)) -> io::Result<u64> {
        let id = match slot {
            Some(id) if self.0.contains_key(&id) => id,
            Some(_) => return Err(io::Error::other("missing retention reservation")),
            None => self
                .0
                .last_key_value()
                .map_or(Some(0), |(k, _)| k.checked_add(1))
                .ok_or_else(|| io::Error::other("retention slot overflow"))?,
        };
        let mut bytes = demand.bytes;
        let mut margin = demand.margin;
        for (&other, held) in &self.0 {
            if other != id {
                bytes = bytes.checked_add(held.bytes).ok_or_else(|| io::Error::other("retention reservation overflow"))?;
                margin.minimum = margin.minimum.max(held.margin.minimum);
                margin.permille = margin.permille.max(held.margin.permille);
            }
        }
        if !margin.fits(free, total, bytes) {
            let margin = margin.bytes(total);
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("retention volume insufficient: free={free} pending_including_attempt={bytes} reserve={margin}"),
            ));
        }
        Ok(id)
    }

    fn admit(&mut self, slot: Option<u64>, demand: Demand, space: (u64, u64)) -> io::Result<u64> {
        let id = self.checked_slot(slot, &demand, space)?;
        self.0.insert(id, demand);
        Ok(id)
    }
}

static PENDING: Mutex<BTreeMap<Device, Volume>> = Mutex::new(BTreeMap::new());

/// A promise against a single destination volume. For uncapped writers only.
/// A zero-margin writer still preserves all active writers' free-space floors.
pub struct LocalVolumeHold {
    dir: PathBuf,
    device: Device,
    slot: u64,
    margin: VolumeMargin,
}

impl LocalVolumeHold {
    /// Uncapped scheduling hint only. Do not create a directory, allocate a
    /// slot, release another writer's margin or credit projected reclamation.
    pub fn can_acquire(dir: &Path, bytes: u64, margin: VolumeMargin) -> io::Result<()> {
        let mut path = std::path::absolute(dir)?;
        loop {
            match path.symlink_metadata() {
                Ok(_) if path.is_dir() => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound && path.pop() => (),
                _ => return Err(io::Error::other("invalid retention directory")),
            }
        }
        let pending = PENDING.lock().map_err(|_| io::Error::other("retention ledger unavailable"))?;
        let device = device(&path)?;
        let space = volume_space(&path).ok_or_else(|| io::Error::other("cannot measure retention volume"))?;
        let empty = Volume::default();
        pending.get(&device).unwrap_or(&empty).checked_slot(None, &Demand { bytes, margin }, space)?;
        Ok(())
    }

    pub fn acquire(dir: &Path, bytes: u64, margin: VolumeMargin) -> io::Result<Self> {
        let dir = std::path::absolute(dir)?;
        let mut pending = PENDING.lock().map_err(|_| io::Error::other("retention ledger unavailable"))?;
        let device = device(&dir)?;
        let space = volume_space(&dir).ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "cannot measure retention volume"))?;
        let demand = Demand { bytes, margin };
        let slot = match pending.get_mut(&device) {
            Some(v) => v.admit(None, demand, space)?,
            None => {
                let mut volume = Volume::default();
                let slot = volume.admit(None, demand, space)?;
                pending.insert(device.clone(), volume);
                slot
            }
        };
        Ok(Self { dir, device, slot, margin })
    }

    /// Grow if necessary and resample even when the existing quote suffices.
    pub fn ensure(&mut self, bytes: u64) -> io::Result<()> {
        self.resize(&self.dir, bytes, false)
    }

    /// Update the outstanding portion after a complete allocation scan by
    /// the generation owner. Never use projected reclamation as a credit.
    pub fn reconcile(&self, directory: &Path, remaining: u64) -> io::Result<()> {
        self.resize(directory, remaining, true)
    }

    fn resize(&self, directory: &Path, bytes: u64, measured: bool) -> io::Result<()> {
        let mut pending = PENDING.lock().map_err(|_| io::Error::other("retention ledger unavailable"))?;
        if device(directory)? != self.device {
            return Err(io::Error::other("retention volume changed during execution"));
        }
        let space =
            volume_space(directory).ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "cannot measure retention volume"))?;
        let volume = pending.get_mut(&self.device).ok_or_else(|| io::Error::other("missing retention volume"))?;
        let bytes = if measured { bytes } else { bytes.max(volume.0[&self.slot].bytes) };
        let demand = Demand { bytes, margin: self.margin };
        volume.admit(Some(self.slot), demand, space)?;
        Ok(())
    }

    /// The next free-space sample includes any installed prefix, even if sync failed.
    pub fn finish_write(&mut self, bytes: u64) {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        let held = pending.get_mut(&self.device).unwrap().0.get_mut(&self.slot).unwrap();
        held.bytes = held.bytes.checked_sub(bytes).expect("write exceeded retention reservation");
    }
}

impl Drop for LocalVolumeHold {
    fn drop(&mut self) {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(volume) = pending.get_mut(&self.device) {
            volume.0.remove(&self.slot);
            if volume.0.is_empty() {
                pending.remove(&self.device);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(bytes: u64) -> Demand {
        Demand { bytes, margin: VolumeMargin { minimum: 20, permille: 0 } }
    }
    fn provider(bytes: u64) -> Demand {
        Demand { bytes, margin: VolumeMargin::default() }
    }

    #[test]
    fn readiness_counts_other_writers_without_occupying_a_slot() {
        let mut v = Volume::default();
        let held = v.admit(None, writer(80), (120, 1000)).unwrap();
        let request = provider(20);
        assert!(v.checked_slot(None, &request, (119, 1000)).is_err());
        assert!(v.checked_slot(None, &provider(u64::MAX), (120, 1000)).is_err());
        for _ in 0..2 {
            assert_eq!(v.checked_slot(None, &request, (120, 1000)).unwrap(), held + 1);
        }
        assert_eq!(v.0.len(), 1);
        assert!(v.admit(None, request, (119, 1000)).is_err());
        v.0.remove(&held);
        assert!(v.checked_slot(None, &writer(20), (40, 1000)).is_ok());
    }

    #[test]
    fn probe_uses_parent_of_a_future_retention_directory_without_creating_it() {
        let dir = std::env::temp_dir().join(format!("unopened-retention-{}", std::process::id())).join("nested");
        LocalVolumeHold::can_acquire(&dir, 1, VolumeMargin::default()).unwrap();
        assert!(LocalVolumeHold::can_acquire(&dir, u64::MAX, VolumeMargin::default()).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn concurrent_attempts_preserve_margin_and_release_refused_growth() {
        let mut v = Volume::default();
        let free = (120, 1000);
        let a = v.admit(None, writer(80), free).unwrap();
        assert!(v.admit(None, provider(21), free).is_err());
        let b = v.admit(None, provider(20), free).unwrap();
        assert!(v.admit(Some(a), writer(81), free).is_err());
        assert!(v.admit(Some(a), writer(u64::MAX), free).is_err());
        assert!(v.admit(Some(a), writer(80), (119, 1000)).is_err());
        assert_eq!(v.0[&a].bytes, 80);
        v.admit(Some(a), writer(30), (70, 1000)).unwrap();
        assert!(v.admit(Some(b), provider(21), (70, 1000)).is_err());
        v.0.remove(&a);
        v.admit(Some(b), provider(70), (70, 1000)).unwrap();
    }

    #[test]
    fn separate_volumes_and_equal_margins_do_not_cancel_each_other() {
        let mut v = Volume::default();
        let free = (60, 100);
        let a = v.admit(None, writer(20), free).unwrap();
        v.admit(None, writer(20), free).unwrap();
        v.0.remove(&a);
        assert!(v.admit(None, provider(21), free).is_err());
        Volume::default().admit(None, provider(60), free).unwrap();
        assert!(Volume::default().admit(None, writer(u64::MAX), (u64::MAX, u64::MAX)).is_err());
    }

    #[test]
    fn unbudgeted_rechecks_partial_writes_and_preserves_the_initial_quote() {
        let dir = std::env::temp_dir();
        let mut hold = LocalVolumeHold::acquire(&dir, 4096, VolumeMargin::default()).unwrap();
        let remaining = |hold: &LocalVolumeHold| PENDING.lock().unwrap()[&hold.device].0[&hold.slot].bytes;
        hold.ensure(128).unwrap();
        hold.finish_write(128);
        assert_eq!(remaining(&hold), 3968);
        assert!(hold.ensure(u64::MAX).is_err());
        assert_eq!(remaining(&hold), 3968);
        hold.ensure(4096).unwrap();
        assert_eq!(remaining(&hold), 4096);
        hold.reconcile(&dir, 512).unwrap();
        assert_eq!(remaining(&hold), 512);
        assert!(hold.reconcile(&dir, u64::MAX).is_err());
        assert_eq!(remaining(&hold), 512);
    }
}
