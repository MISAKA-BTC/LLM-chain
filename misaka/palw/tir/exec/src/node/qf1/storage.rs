//! Filesystem headroom before reserving the Original, body spool and KV file.
//! Preallocation still enforces actual capacity if another process races the snapshot.
use std::path::{Path, PathBuf};

/// One local filesystem ledger per class of payload. Keep this descriptor locked
/// until scratch release or transfer of a retained reservation to its generation.
pub(super) fn reserve_disk(
    directory: &Path,
    ledger: &str,
    capacity: std::num::NonZeroU64,
    bytes: u64,
    control: &super::RunControl,
) -> std::io::Result<tempfile::NamedTempFile> {
    let control = control.clone();
    crate::shared_pool::reserve_named(directory, ledger, capacity, bytes, Some(std::sync::Arc::new(move || control.check())))
}

pub(super) use crate::shared_pool::SCRATCH_POOL;
pub(super) use crate::shared_pool::RETAINED_POOL;
pub(super) const RETAINED_LEASE: &str = ".qf1-retained-quota-v1";

pub(super) fn transfer_retained(record: tempfile::NamedTempFile, generation: &Path) -> std::io::Result<()> {
    crate::shared_pool::transfer_retained(record, &generation.join(RETAINED_LEASE))
}

/// Reserve a fresh regular file in full before it can accept any records.
pub(crate) fn reserve_file(file: &std::fs::File, bytes: u64) -> std::io::Result<()> {
    if bytes == 0 {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // A contiguous-only F_PREALLOCATE can succeed with a partial extent.
        // F_ALLOCATEALL permits fragmented extents and requests the entire size.
        let length = i64::try_from(bytes).map_err(|_| std::io::Error::other("QF1 reservation exceeds file offset range"))?;
        let mut request = libc::fstore_t {
            fst_flags: libc::F_ALLOCATEALL,
            fst_posmode: libc::F_PEOFPOSMODE,
            fst_offset: 0,
            fst_length: length,
            fst_bytesalloc: 0,
        };
        // SAFETY: the open descriptor lives through fcntl, which writes the output
        // byte count into this initialized, exclusively borrowed fstore_t.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PREALLOCATE, &mut request) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        if request.fst_bytesalloc < length {
            return Err(std::io::Error::other(format!("QF1 reserved only {} of {bytes} file bytes", request.fst_bytesalloc)));
        }
        file.set_len(bytes)
    }
    #[cfg(target_os = "linux")]
    {
        Ok(rustix::fs::fallocate(file, rustix::fs::FallocateFlags::empty(), 0, bytes)?)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = file;
        Err(std::io::Error::other("QF1 disk reservation unavailable on this platform"))
    }
}

/// Reserve the complete output extent while leaving the requested space on its volume.
pub fn reserve_output_with_headroom(file: &std::fs::File, bytes: u64, floor: u64) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let check = |required: u64| {
        let fs = rustix::fs::fstatvfs(file).map_err(|e| e.to_string())?;
        let available = fs.f_bavail.saturating_mul(fs.f_frsize);
        if required > available {
            return Err(format!("QF1 output requires {required} free bytes, {available} available"));
        }
        Ok(())
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let check = |_: u64| Err::<(), String>("QF1 disk reservation unavailable on this platform".into());
    check(bytes.checked_add(floor).ok_or("QF1 output and free-space floor exceed u64")?)?;
    reserve_file(file, bytes).map_err(|e| format!("QF1 output allocation: {e}"))?;
    // Another writer may have consumed space during the allocation.
    check(floor)
}

/// Bytes charged in 512-byte filesystem blocks for this open regular file.
pub(crate) fn allocated_file_bytes(file: &std::fs::File) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().ok()?.blocks().checked_mul(512)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RetainedFileUsage {
    pub logical_bytes: u64,
    /// Filesystem allocation after final truncation and sync; directory metadata excluded.
    pub allocated_bytes: Option<u64>,
}

impl RetainedFileUsage {
    pub(super) fn record(&mut self, file: &std::fs::File, logical: u64) {
        self.logical_bytes += logical; // The generation's full extent was checked before allocation.
        self.allocated_bytes = self.allocated_bytes.and_then(|n| n.checked_add(allocated_file_bytes(file)?));
    }
}

#[derive(Debug)]
pub struct VolumeCapacity {
    pub directory: PathBuf,
    pub required_file_bytes: u64,
    pub available_bytes: u64,
}

impl VolumeCapacity {
    pub fn shortfall_bytes(&self) -> u64 {
        self.required_file_bytes.saturating_sub(self.available_bytes)
    }
}

/// Snapshot the volumes used by tempfile scratch and the optional retained generation.
/// Payload totals exclude filesystem metadata and block rounding.
pub fn storage_capacity(scratch_file_bytes: u64, retained: Option<(&Path, u64)>) -> Result<Vec<VolumeCapacity>, String> {
    let scratch = std::env::temp_dir();
    let paths = std::iter::once((scratch.as_path(), scratch_file_bytes)).chain(retained);
    group_volumes(paths, |path| {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
            if !meta.is_dir() {
                return Err(format!("QF1 storage path is not a directory: {}", path.display()));
            }
            let fs = rustix::fs::statvfs(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok((meta.dev(), fs.f_bavail.saturating_mul(fs.f_frsize)))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = path;
            Err("QF1 disk reservation unavailable on this platform".into())
        }
    })
}

fn group_volumes<'a>(
    paths: impl IntoIterator<Item = (&'a Path, u64)>,
    mut stat: impl FnMut(&Path) -> Result<(u64, u64), String>,
) -> Result<Vec<VolumeCapacity>, String> {
    let mut volumes = std::collections::BTreeMap::<u64, VolumeCapacity>::new();
    for (path, bytes) in paths {
        if bytes == 0 {
            continue;
        }
        let (device, available) = stat(path)?;
        let entry = volumes.entry(device).or_insert_with(|| VolumeCapacity {
            directory: path.to_owned(),
            required_file_bytes: 0,
            available_bytes: available,
        });
        entry.required_file_bytes = entry.required_file_bytes.checked_add(bytes).ok_or("QF1 volume requirement overflow")?;
        entry.available_bytes = entry.available_bytes.min(available);
    }
    Ok(volumes.into_values().collect())
}

/// Check the available blocks on every requested volume before creating temporary files.
pub fn check_storage(scratch_file_bytes: u64, retained: Option<(&Path, u64)>) -> Result<(), String> {
    for volume in storage_capacity(scratch_file_bytes, retained)? {
        if volume.shortfall_bytes() > 0 {
            return Err(format!(
                "QF1 storage requires {} file bytes on {}, {} available",
                volume.required_file_bytes,
                volume.directory.display(),
                volume.available_bytes
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn output_floor_is_checked_before_reserving_the_extent() {
        let directory = tempfile::tempdir().unwrap();
        let file = tempfile::tempfile_in(directory.path()).unwrap();
        let size = 1_048_577;
        let err = reserve_output_with_headroom(&file, size, u64::MAX - size).unwrap_err();
        assert!(err.contains("available"));
        assert_eq!(file.metadata().unwrap().len(), 0);
        reserve_output_with_headroom(&file, size, 1 << 20).unwrap();
        assert_eq!(file.metadata().unwrap().len(), size);
        assert!(allocated_file_bytes(&file).unwrap() >= size);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn preallocation_covers_every_byte_of_an_unaligned_extent() {
        let f = tempfile::tempfile().unwrap();
        let bytes = 5_910_185;
        reserve_file(&f, bytes).unwrap();
        assert_eq!(f.metadata().unwrap().len(), bytes);
        assert!(allocated_file_bytes(&f).unwrap() >= bytes);
    }

    #[test]
    fn shared_volume_combines_scratch_and_generation_before_allocation() {
        let paths = [(Path::new("scratch"), 60), (Path::new("archive"), 50)];
        let same = group_volumes(paths, |_| Ok((1, 100))).unwrap();
        assert_eq!(same.len(), 1);
        assert_eq!(same[0].shortfall_bytes(), 10);
        let separate = group_volumes(paths, |p| Ok((u64::from(p == paths[0].0), 100))).unwrap();
        assert_eq!(separate.len(), 2);
        assert!(separate.iter().all(|v| v.shortfall_bytes() == 0));
        assert!(group_volumes([(paths[0].0, u64::MAX), paths[1]], |_| Ok((1, u64::MAX))).is_err());
    }
}
