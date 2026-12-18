//! Last solved child for a local operator packet or historical permit.
//! The journal is only a pointer. The native block store determines whether a retry is needed.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub(super) fn read(permit: &Path, parent: [u8; 64]) -> io::Result<Option<[u8; 64]>> {
    let mut file = match fs::File::open(permit.with_extension("submitted-child")) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if file.metadata()?.len() != 128 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid submitted-child record"));
    }
    let mut recorded_parent = [0; 64];
    let mut child = [0; 64];
    file.read_exact(&mut recorded_parent)?;
    file.read_exact(&mut child)?;
    Ok((recorded_parent == parent).then_some(child))
}

pub(super) fn write(permit: &Path, parent: [u8; 64], child: [u8; 64]) -> io::Result<()> {
    let destination = permit.with_extension("submitted-child");
    let temporary = permit.with_extension("submitted-child.tmp");
    let mut bytes = [0; 128];
    bytes[..64].copy_from_slice(&parent);
    bytes[64..].copy_from_slice(&child);
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, destination)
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
