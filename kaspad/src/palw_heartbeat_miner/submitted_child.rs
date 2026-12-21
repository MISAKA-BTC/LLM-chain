//! Last solved child for a local operator packet or historical permit.
//! The native block store determines retries except for a single-use private ROLE choice.
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

fn invalid_record() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid or changed submitted-child record")
}

fn check_record(meta: &fs::Metadata) -> io::Result<()> {
    if !meta.is_file() || meta.len() != 128 {
        return Err(invalid_record());
    }
    #[cfg(unix)]
    if meta.nlink() != 1 {
        return Err(invalid_record());
    }
    Ok(())
}

fn read_pointer(path: &Path) -> io::Result<Option<[u8; 128]>> {
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    check_record(&before)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut file = options.open(path)?;
    let opened = file.metadata()?;
    check_record(&opened)?;
    let mut bytes = [0; 128];
    file.read_exact(&mut bytes)?;
    let after = fs::symlink_metadata(path)?;
    check_record(&after)?;
    #[cfg(unix)]
    {
        let identity = |m: &fs::Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec());
        if identity(&before) != identity(&opened) || identity(&opened) != identity(&after) {
            return Err(invalid_record());
        }
    }
    Ok(Some(bytes))
}

fn require_idle(permit: &Path) -> io::Result<()> {
    match fs::symlink_metadata(permit.with_extension("submitted-child.tmp")) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
        Ok(_) => Err(io::Error::other("pending submitted-child record; reconcile before submission")),
    }
}

pub(super) fn read(permit: &Path, parent: [u8; 64]) -> io::Result<Option<[u8; 64]>> {
    require_idle(permit)?;
    let record = read_pointer(&permit.with_extension("submitted-child"))?;
    require_idle(permit)?;
    let Some(bytes) = record else { return Ok(None) };
    Ok((bytes[..64] == parent).then(|| bytes[64..].try_into().expect("fixed child length")))
}

pub(super) fn write(permit: &Path, parent: [u8; 64], child: [u8; 64]) -> io::Result<()> {
    write_pointer(permit, parent, child, false)
}

#[cfg(feature = "private-integration-clock")]
pub(super) fn write_role_once(permit: &Path, parent: [u8; 64], child: [u8; 64]) -> io::Result<()> {
    write_pointer(permit, parent, child, true)
}

fn write_pointer(permit: &Path, parent: [u8; 64], child: [u8; 64], single_use: bool) -> io::Result<()> {
    let destination = permit.with_extension("submitted-child");
    let temporary = permit.with_extension("submitted-child.tmp");
    let previous = read_pointer(&destination)?;
    if single_use && previous.as_ref().is_some_and(|bytes| bytes[..64] == parent) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "ROLE child already recorded for parent"));
    }
    let mut bytes = [0; 128];
    bytes[..64].copy_from_slice(&parent);
    bytes[64..].copy_from_slice(&child);

    // A partial write or an interrupted rename is evidence, even if it
    // belongs to a different parent. Never truncate it on a later pass.
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    if read_pointer(&temporary)? != Some(bytes) || read_pointer(&destination)? != previous {
        return Err(invalid_record());
    }
    fs::rename(temporary, &destination)?;
    #[cfg(unix)]
    fs::File::open(destination.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?.sync_all()?;
    Ok(())
}

/// Bracket the journal write with the same authorization check for every
/// local carrier. A failed second check preserves the pointer and any
/// first-enrollment intent for reconciliation. It never authorizes a retry.
pub(super) async fn record_current<F: std::future::Future<Output = io::Result<bool>>>(
    packet: &Path,
    parent: [u8; 64],
    child: [u8; 64],
    current: impl Fn() -> F,
    record: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    if !current().await? {
        return Ok(false);
    }
    record()?;
    if !current().await? {
        return Ok(false);
    }
    if read(packet, parent)? != Some(child) {
        return Err(io::Error::other("local submission pointer changed after recording child"));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewritten_permit_at_same_parent_retains_child_across_reopen() {
        let dir = std::env::temp_dir().join(format!("t12-submitted-child-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let permit = dir.join("heartbeat-permit.json");
        assert_eq!(read(&permit, [1; 64]).unwrap(), None);
        write(&permit, [1; 64], [2; 64]).unwrap();
        fs::write(&permit, b"new permit for same parent").unwrap();
        assert_eq!(read(&permit, [1; 64]).unwrap(), Some([2; 64]));
        assert_eq!(read(&permit, [2; 64]).unwrap(), None);
        write(&permit, [2; 64], [3; 64]).unwrap();
        assert_eq!(read(&permit, [2; 64]).unwrap(), Some([3; 64]));
        fs::write(permit.with_extension("submitted-child"), [0; 5]).unwrap();
        assert_eq!(read(&permit, [2; 64]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "private-integration-clock")]
    #[test]
    fn role_choice_cannot_replace_an_unconfirmed_child() {
        let dir = tempfile::tempdir().unwrap();
        let permit = dir.path().join("permit.json");
        write(&permit, [1; 64], [2; 64]).unwrap();
        write_role_once(&permit, [2; 64], [3; 64]).unwrap();
        for child in [[3; 64], [4; 64]] {
            assert_eq!(write_role_once(&permit, [2; 64], child).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(read(&permit, [2; 64]).unwrap(), Some([3; 64]));
        }
        write_role_once(&permit, [3; 64], [4; 64]).unwrap();
        assert_eq!(read(&permit, [3; 64]).unwrap(), Some([4; 64]));
    }

    #[test]
    fn interrupted_write_blocks_reopen_and_preserves_both_records() {
        let dir = tempfile::tempdir().unwrap();
        let permit = dir.path().join("vote.json");
        let pointer = permit.with_extension("submitted-child");
        let temporary = permit.with_extension("submitted-child.tmp");
        write(&permit, [1; 64], [2; 64]).unwrap();
        let old = fs::read(&pointer).unwrap();
        for pending in [vec![], vec![7; 9], vec![8; 128]] {
            fs::write(&temporary, &pending).unwrap();
            assert!(read(&permit, [1; 64]).is_err());
            assert!(read(&permit, [3; 64]).is_err());
            assert!(write(&permit, [3; 64], [4; 64]).is_err());
            assert_eq!(fs::read(&temporary).unwrap(), pending);
            assert_eq!(fs::read(&pointer).unwrap(), old);
            fs::remove_file(&temporary).unwrap();
        }
        fs::write(&pointer, b"incomplete").unwrap();
        assert!(write(&permit, [3; 64], [4; 64]).is_err());
        assert_eq!(fs::read(pointer).unwrap(), b"incomplete");
        assert!(!temporary.exists());
    }

    #[cfg(unix)]
    #[test]
    fn linked_pointer_or_temporary_is_never_used_or_replaced() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let permit = dir.path().join("proposal.json");
        let saved = dir.path().join("prior");
        fs::write(&saved, [9; 128]).unwrap();
        for ext in ["submitted-child", "submitted-child.tmp"] {
            let path = permit.with_extension(ext);
            for kind in ["regular link", "dangling link", "hard link"] {
                match kind {
                    "regular link" => symlink(&saved, &path).unwrap(),
                    "dangling link" => symlink(dir.path().join("absent"), &path).unwrap(),
                    _ => fs::hard_link(&saved, &path).unwrap(),
                }
                let prior = fs::symlink_metadata(&path).unwrap().ino();
                assert!(read(&permit, [9; 64]).is_err());
                assert!(write(&permit, [3; 64], [4; 64]).is_err());
                assert_eq!(fs::symlink_metadata(&path).unwrap().ino(), prior);
                assert_eq!(fs::read(&saved).unwrap(), [9; 128]);
                assert!(!dir.path().join("absent").exists());
                fs::remove_file(&path).unwrap();
            }
        }
    }

    fn run_ready<T>(future: impl std::future::Future<Output = T>) -> T {
        use std::task::{Context, Poll, Waker};
        match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("synchronous test fixture unexpectedly yielded"),
        }
    }

    #[test]
    fn superseded_before_record_does_not_write() {
        let result = run_ready(record_current(
            Path::new("unused"),
            [1; 64],
            [2; 64],
            || std::future::ready(Ok(false)),
            || panic!("stale packet must not record a child"),
        ));
        assert!(!result.unwrap());
    }

    #[test]
    fn failed_write_never_reaches_the_submission_check() {
        let calls = std::cell::Cell::new(0);
        let result = run_ready(record_current(
            Path::new("unused"),
            [1; 64],
            [2; 64],
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Ok(true))
            },
            || Err(io::Error::other("write failed")),
        ));
        assert!(result.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn retain_record_but_reject_withdrawal_or_pointer_change() {
        let dir = std::env::temp_dir().join(format!("t12-local-submit-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let packet = dir.join("packet.json");
        let parent = [1; 64];
        let child = [2; 64];
        for case in ["stable", "withdrawn", "read failure", "other parent", "other child", "missing"] {
            let written = std::cell::Cell::new(false);
            let result = run_ready(record_current(
                &packet,
                parent,
                child,
                || {
                    let current = if written.get() {
                        match case {
                            "withdrawn" => Ok(false),
                            "read failure" => Err(io::Error::other("unavailable")),
                            "other parent" => write(&packet, [3; 64], child).map(|_| true),
                            "other child" => write(&packet, parent, [4; 64]).map(|_| true),
                            "missing" => fs::remove_file(packet.with_extension("submitted-child")).map(|_| true),
                            _ => Ok(true),
                        }
                    } else {
                        Ok(true)
                    };
                    std::future::ready(current)
                },
                || {
                    assert!(!written.replace(true));
                    write(&packet, parent, child)
                },
            ));
            match case {
                "stable" => assert!(result.unwrap()),
                "withdrawn" => assert!(!result.unwrap()),
                _ => assert!(result.is_err(), "{case}"),
            }
            if matches!(case, "withdrawn" | "read failure") {
                assert_eq!(read(&packet, parent).unwrap(), Some(child));
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
