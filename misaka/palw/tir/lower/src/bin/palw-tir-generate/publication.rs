//! Keep all output files private until the entire pinned job has succeeded.
pub(super) use leased_stage::lock;
use misaka_palw_tir_lower::leased_stage::{self, Purpose, Stage};
use std::{fs::File, io, path::Path};

pub fn stage(dest: &Path) -> io::Result<Stage> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "atomic job publication requires macOS or Linux"));
    }
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stage = leased_stage::create(parent, dest.file_name().ok_or(io::ErrorKind::InvalidInput)?, Purpose::Job)?;
    match std::fs::symlink_metadata(dest) {
        Ok(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "job destination already exists")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(stage),
        Err(e) => Err(e),
    }
}

pub fn publish(
    stage: Stage,
    dest: &Path,
    check: impl Fn() -> io::Result<()>,
    retain: impl FnOnce(u64, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // The payload contains the completed report and (for producers) its Readout.
    // Flush them before making either visible at the public job path.
    let mut bytes = 0u64;
    for entry in stage.path().read_dir()? {
        check()?;
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            return Err(io::Error::other("unexpected entry in completed job directory"));
        }
        let file = File::open(entry.path())?;
        file.sync_all()?;
        bytes = bytes.checked_add(file.metadata()?.len()).ok_or_else(|| io::Error::other("completed output size overflow"))?;
    }
    retain(bytes, stage.path())?;
    File::open(stage.path())?.sync_all()?;
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let destination_parent = File::open(parent)?;
    let staging_parent = File::open(stage.directory())?;
    check()?;
    rename_exclusive(stage.path(), dest)?;
    // A failure here is observable after the exclusive rename. Preserve the
    // completed destination so that the caller can inspect or replay it.
    destination_parent
        .sync_all()
        .and_then(|()| staging_parent.sync_all())
        .map_err(|error| io::Error::new(error.kind(), format!("job is published but directory sync failed: {error}")))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // SAFETY: both NUL-terminated path buffers live through the call.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, src.as_ptr(), libc::AT_FDCWD, dst.as_ptr(), libc::RENAME_NOREPLACE)
    };
    if result != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn rename_exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "atomic job publication requires macOS or Linux"))
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn final_cancellation_keeps_synced_files_private_and_allows_retry() {
        let parent = tempfile::tempdir().unwrap();
        let dest = parent.path().join("original");
        let prepare = || {
            let stage = stage(&dest).unwrap();
            std::fs::write(stage.path().join("report.json"), b"{}").unwrap();
            std::fs::write(stage.path().join("readout.i32le"), [1, 2, 3, 4]).unwrap();
            stage
        };
        let retain = |bytes, dir: &Path| {
            assert_eq!(bytes, 6);
            misaka_palw_tir_exec::shared_pool::retain_decoder_output(
                parent.path(),
                6.try_into().unwrap(),
                bytes,
                dir,
                std::sync::Arc::new(|| Ok(())),
            )
        };
        let checks = Cell::new(0);
        let err = publish(
            prepare(),
            &dest,
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
            },
            retain,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(!dest.exists());
        publish(prepare(), &dest, || Ok(()), retain).unwrap();
        assert_eq!(std::fs::read(dest.join("report.json")).unwrap(), b"{}");
        assert_eq!(std::fs::read(dest.join("readout.i32le")).unwrap(), [1, 2, 3, 4]);
    }
}
