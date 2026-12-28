//! The worker already produced its four signatures. The only restartable
//! local state before owner authorization is a complete, private request
//! which has not crossed the no-replace transition to the old request name.
//! A separate Bond owner pins a distinct private copy. An exchange file
//! alone is never used as a local restart record.
use super::*;
use std::{fs, os::unix::fs::MetadataExt};

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn consume(src: &Path, dst: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // SAFETY: both buffers are NUL-terminated and live through the call.
    // Never replace an earlier attempt, even if its contents match.
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, src.as_ptr(), libc::AT_FDCWD, dst.as_ptr(), libc::RENAME_NOREPLACE)
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn consume(_: &Path, _: &Path) -> io::Result<()> {
    Err(invalid("local owner restart requires no-replace rename"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum OwnerMode {
    Local,
    Separate,
}
impl OwnerMode {
    fn suffix(self) -> &'static str {
        match self {
            Self::Local => "owner-pending",
            Self::Separate => "separate-owner-pending",
        }
    }
}

pub(super) const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos"));

impl Worker {
    fn pending_path(&self, index: usize, mode: OwnerMode) -> PathBuf {
        self.journal.join(self.name(index, mode.suffix()))
    }

    fn present(&self, index: usize, mode: OwnerMode) -> io::Result<bool> {
        match self.pending_path(index, mode).symlink_metadata() {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 => Ok(true),
            Ok(_) => Err(invalid("SigningStateUncertain: owner pending record has an alias or unexpected type")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(super) fn pending_mode(&self, index: usize) -> io::Result<Option<OwnerMode>> {
        if !self.terms.public_binding() {
            return Ok(None);
        }
        match (self.present(index, OwnerMode::Local)?, self.present(index, OwnerMode::Separate)?) {
            (false, false) => Ok(None),
            (true, false) => Ok(Some(OwnerMode::Local)),
            (false, true) => Ok(Some(OwnerMode::Separate)),
            (true, true) => Err(invalid("SigningStateUncertain: conflicting owner custody records")),
        }
    }

    fn check_owner_mode(&self, index: usize, mode: OwnerMode) -> io::Result<()> {
        let owner = bounded_packet(&self.root.join("owner-mode"), 64)?;
        let matching = match mode {
            OwnerMode::Local => owner.is_none(),
            OwnerMode::Separate => {
                self.journal == self.root
                    && owner.as_deref() == Some(self.id.as_byte_slice())
                    && bounded_packet(&self.root.join("exchange/policy-id"), 64)?.as_deref() == Some(self.id.as_byte_slice())
            }
        };
        if !self.terms.public_binding()
            || self.split_worker()?
            || !matching
            || bounded_packet(&self.journal.join(self.name(index, "worker-split")), 64)?.is_some()
        {
            return Err(invalid("SigningStateUncertain: owner custody changed"));
        }
        Ok(())
    }

    // The directory sync and the final selected-state read can both take
    // time. Recheck the actual custody pins after both, before signing.
    pub(super) fn check_started_owner(
        &self,
        index: usize,
        intent: &Intent,
        mode: OwnerMode,
        binding: &CommonDutyKeyBinding,
        request: &[u8],
    ) -> io::Result<()> {
        self.check_owner_request(index, intent, binding, request)?;
        if self.pending_mode(index)?.is_some() {
            return Err(invalid("SigningStateUncertain: pending owner record after start"));
        }
        self.check_owner_mode(index, mode)
    }

    fn owner_scope(&self, index: usize, intent: &Intent, mode: OwnerMode) -> io::Result<()> {
        self.check_owner_mode(index, mode)?;
        if self.intents.get(index) != Some(intent)
            || bounded_packet(&self.journal.join(self.name(index, "intent")), 2048)? != Some(borsh::to_vec(intent)?)
            || self.public_request_record(index)?.is_some()
            || bounded_packet(&self.journal.join(self.name(index, "packet")), intent.wire_format().1)?.is_some()
        {
            return Err(invalid("SigningStateUncertain: local owner preparation conflicts with custody or a prior attempt"));
        }
        Ok(())
    }

    // A file is never signing authority. The ordinary owner helper also
    // verifies all signatures, assigned Bond, schedule and selected state.
    pub(super) fn pending_owner(&self, index: usize, intent: &Intent, mode: OwnerMode) -> io::Result<Option<Vec<u8>>> {
        let Some(actual) = self.pending_mode(index)? else { return Ok(None) };
        if actual != mode || !SUPPORTED {
            return Err(invalid("SigningStateUncertain: pending owner mode changed"));
        }
        self.owner_scope(index, intent, mode)?;
        let request = bounded_packet(&self.pending_path(index, mode), local_keys::SCHEDULE_ROLE_KEY_PROOF_BYTES)?
            .ok_or_else(|| invalid("SigningStateUncertain: pending request disappeared"))?;
        let parsed = intent.public_request(&request)?;
        let binding: CommonDutyKeyBinding = borsh::from_slice(parsed.body)?;
        if binding.assignment != intent.assignment
            || binding.seat != intent.seat
            || !self.matches_operational_keys(&binding.signing_key, &binding.channels)
        {
            return Err(invalid("pending owner request differs from the original duty"));
        }
        let message = self.root.join(format!("common-role-keys-{}-{}", intent.assignment, intent.seat));
        // In separate custody only, the already verified worker request
        // precedes the owner's own message pin. Both are mandatory at consume.
        if mode == OwnerMode::Local || bounded_packet(&message, common_keys::BODY_LEN + 64)?.is_some() {
            parsed.check_journal(&message)?;
        }
        Ok(Some(request))
    }

    /// Called only after preparing or verifying fresh proofs, under the
    /// directory lock that covers the owner handoff and packet publication.
    pub(super) fn stage_owner(&self, index: usize, intent: &Intent, mode: OwnerMode, request: &[u8]) -> io::Result<()> {
        self.owner_scope(index, intent, mode)?;
        if !SUPPORTED || self.pending_mode(index)?.is_some() {
            return Err(invalid("SigningStateUncertain: owner request already staged"));
        }
        retain_once(&self.journal, &self.name(index, mode.suffix()), request)?;
        kaspa_core::info!("[palw-tb1-holder] KEY assignment={} seat={} state=OwnerUnsigned", intent.assignment, intent.seat);
        Ok(())
    }

    /// Called in authorize_checked_public's final pre-sign callback. From
    /// the rename onward, an absent signed original always stops recovery.
    pub(super) fn begin_owner(&self, index: usize, intent: &Intent, mode: OwnerMode, request: &[u8]) -> io::Result<()> {
        if self.pending_owner(index, intent, mode)?.as_deref() != Some(request) {
            return Err(invalid("SigningStateUncertain: missing or changed pending owner request"));
        }
        intent
            .public_request(request)?
            .check_journal(&self.root.join(format!("common-role-keys-{}-{}", intent.assignment, intent.seat)))?;
        let dir = fs::File::open(&self.journal)?;
        consume(&self.pending_path(index, mode), &self.journal.join(self.name(index, "request")))?;
        dir.sync_all()?;
        if self.pending_mode(index)?.is_some() {
            return Err(invalid("SigningStateUncertain: owner request reappeared"));
        }
        kaspa_core::info!("[palw-tb1-holder] KEY assignment={} seat={} state=SigningStarted", intent.assignment, intent.seat);
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn owner_start_move_never_replaces_an_existing_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let pending = dir.path().join("pending");
    let started = dir.path().join("started");
    fs::write(&pending, b"new").unwrap();
    fs::write(&started, b"old").unwrap();
    assert_eq!(consume(&pending, &started).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&pending).unwrap(), b"new");
    assert_eq!(fs::read(&started).unwrap(), b"old");
}
