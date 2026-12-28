//! TX and SLICE share one monotone slot. TX additionally records its own
//! round. Keep the stable lock inodes and the global-first publication
//! order so a restart can never reopen an already reserved slot.
use super::{Interrupted, ReservationError, check_scheduled_round, counter_lock_path, global_slot_path};
use crate::palw_retention::{RetainedPublication, publish_retained_file};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};

#[cfg(not(windows))]
use crate::palw_host_ledger::PalwHostFlockV1 as Guard;
#[cfg(windows)]
type Guard = File;

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options
}

fn lock(file: File, wait: bool) -> io::Result<Guard> {
    #[cfg(not(windows))]
    if wait {
        Guard::acquire(file)
    } else {
        Guard::try_acquire(file)
    }
    #[cfg(windows)]
    {
        let _ = wait;
        Ok(file)
    }
}

fn check_prior(path: &Path, next: u64, fresh: bool) -> io::Result<()> {
    match fs::read_to_string(path) {
        Ok(text) if next <= text.trim().parse::<u64>().map_err(io::Error::other)? => {
            Err(io::Error::other("permit round already reserved"))
        }
        Ok(_) => Ok(()),
        Err(e) if fresh && e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn ensure_parent(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path.parent().ok_or_else(|| io::Error::other("missing journal directory"))?)
}

fn publish(path: &Path, next: u64) -> io::Result<()> {
    publish_retained_file(path, next.to_string().as_bytes(), RetainedPublication::DurableReplace)?;
    Ok(())
}

/// Historical tickets and standalone SLICE writers keep their blocking
/// exclusion and the original first-use versus missing-counter distinction.
pub(super) fn reserve_counter(path: &Path, round: u64) -> Result<(), String> {
    let reserve = || -> io::Result<()> {
        ensure_parent(path)?;
        let sibling = counter_lock_path(path);
        let (file, fresh) = match options().create_new(true).open(&sibling) {
            Ok(file) => (file, true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (options().open(sibling)?, false),
            Err(e) => return Err(e),
        };
        let _guard = lock(file, true)?;
        check_prior(path, round, fresh)?;
        publish(path, round)
    };
    reserve().map_err(|e| format!("cannot reserve permit round {round}: {e}"))
}

struct Pending<'a> {
    path: &'a Path,
    next: u64,
    guard: Option<Guard>,
}

fn closed(e: io::Error) -> ReservationError {
    ReservationError::Closed(format!("cannot reserve realtime EXEC counter: {e}"))
}

impl<'a> Pending<'a> {
    /// Only contention on an existing lock is retryable. No lock file
    /// may be created while the caller can still discard this probe.
    fn prepare(path: &'a Path, next: u64) -> Result<Self, ReservationError> {
        let guard = match options().open(counter_lock_path(path)) {
            Ok(file) => match lock(file, false) {
                Ok(guard) => Some(guard),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Err(ReservationError::BeforeWrite(Interrupted::Unavailable));
                }
                Err(e) => return Err(closed(e)),
            },
            #[cfg(windows)]
            Err(e) if e.raw_os_error() == Some(32) => {
                // ERROR_SHARING_VIOLATION
                return Err(ReservationError::BeforeWrite(Interrupted::Unavailable));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(closed(e)),
        };
        if guard.is_some() {
            check_prior(path, next, false).map_err(closed)?;
        }
        Ok(Self { path, next, guard })
    }

    fn commit(&mut self) -> io::Result<()> {
        if self.guard.is_none() {
            // Losing first creation is terminal for this attempt. Never
            // treat another writer's lock as permission to start from zero.
            let file = options().create_new(true).open(counter_lock_path(self.path))?;
            self.guard = Some(lock(file, false)?);
            check_prior(self.path, self.next, true)?;
        }
        publish(self.path, self.next)
    }
}

pub(super) fn reserve_live(
    path: &Path,
    round: u64,
    slot: u64,
    recheck: impl FnOnce() -> Result<(), ReservationError>,
    interrupted: impl FnOnce() -> Option<Interrupted>,
) -> Result<(), ReservationError> {
    check_scheduled_round(path, round, slot)?;
    // Run the potentially expensive schedule lookup outside the locks.
    recheck()?;
    ensure_parent(path).map_err(closed)?;
    let global = global_slot_path(path);
    let mut shared = Pending::prepare(&global, slot)?;
    let mut local = Pending::prepare(path, round)?;
    // Even an uncontended read may outlast the selected publication.
    if let Some(reason) = interrupted() {
        return Err(ReservationError::BeforeWrite(reason));
    }
    // From the first create or replace onwards even an I/O error may
    // have left durable evidence. Neither error can reopen the round.
    shared.commit().map_err(closed)?;
    local.commit().map_err(closed)
}

#[cfg(test)]
mod tests {
    use super::super::{last_global_slot, last_signed_round, record_signed_round, reserve_global_slot};
    use super::*;

    fn live(path: &Path, n: u64) -> Result<(), ReservationError> {
        reserve_live(path, n, n + 10, || Ok(()), || None)
    }

    #[test]
    fn expired_before_first_write_never_creates_or_advances_a_lock() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("tx");
        for n in [1, 2] {
            for reason in [Interrupted::Expired, Interrupted::Daa, Interrupted::Publication] {
                let result = reserve_live(&p, n, n + 10, || Ok(()), || Some(reason));
                assert!(matches!(result,Err(ReservationError::BeforeWrite(actual)) if reason == actual));
                assert_eq!(last_signed_round(&p).unwrap(), n - 1);
                assert_eq!(last_global_slot(&p).unwrap(), (n > 1).then_some(n + 9));
                if n == 1 {
                    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
                }
            }
            live(&p, n).unwrap();
        }
        assert!(reserve_global_slot(&p, 12).is_err());
        assert!(record_signed_round(&p, 2).is_err());
    }

    #[test]
    fn busy_either_counter_preserves_both_for_a_bounded_live_retry() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("tx");
        live(&p, 1).unwrap();
        for target in [global_slot_path(&p), p.clone()] {
            let held = lock(options().open(counter_lock_path(&target)).unwrap(), true).unwrap();
            assert!(matches!(live(&p, 2), Err(ReservationError::BeforeWrite(Interrupted::Unavailable))));
            assert_eq!(last_global_slot(&p).unwrap(), Some(11));
            assert_eq!(last_signed_round(&p).unwrap(), 1);
            drop(held);
        }
        live(&p, 2).unwrap();
    }

    #[test]
    fn competing_writer_during_schedule_read_is_seen_before_the_other_counter_advances() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("tx");
        live(&p, 1).unwrap();
        let result = reserve_live(
            &p,
            2,
            12,
            || {
                record_signed_round(&p, 2)?;
                Ok(())
            },
            || panic!("round was already written"),
        );
        assert!(matches!(result, Err(ReservationError::Closed(_))));
        assert_eq!(last_global_slot(&p).unwrap(), Some(11));
        reserve_global_slot(&p, 12).unwrap();
        fs::remove_file(&p).unwrap();
        assert!(matches!(live(&p, 3), Err(ReservationError::Closed(_))));
        assert_eq!(last_global_slot(&p).unwrap(), Some(12));
    }

    #[test]
    fn first_use_collision_after_shared_commit_is_terminal_and_retains_the_higher_round() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("tx");
        let result = reserve_live(
            &p,
            1,
            11,
            || Ok(()),
            || {
                record_signed_round(&p, 2).unwrap();
                None
            },
        );
        assert!(matches!(result, Err(ReservationError::Closed(_))));
        assert_eq!(last_global_slot(&p).unwrap(), Some(11));
        assert_eq!(last_signed_round(&p).unwrap(), 2);
        assert!(matches!(live(&p, 1), Err(ReservationError::Closed(_))));
        live(&p, 3).unwrap();
    }
}
