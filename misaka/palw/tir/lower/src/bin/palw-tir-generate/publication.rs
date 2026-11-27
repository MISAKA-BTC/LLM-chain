//! Keep all output files private until the entire pinned job has succeeded.
use std::{io, path::Path};
use tempfile::TempDir;

pub fn stage(dest: &Path) -> io::Result<TempDir> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "atomic job publication requires macOS or Linux"));
    }
    match std::fs::symlink_metadata(dest) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "job destination already exists")),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.prefix(".palw-job-").tempdir_in(parent)
}

pub fn publish(stage: TempDir, dest: &Path) -> io::Result<()> {
    rename_exclusive(stage.path(), dest)?;
    // The directory now belongs to the caller. Never clean a subsequently reused staging name.
    let _ = stage.into_path();
    Ok(())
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
