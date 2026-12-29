//! Non-rewindable guard for locally signed originals. File names come
//! exclusively from the signer's existing fork-independent duty key.
//! No signing permission can be recovered from a chain snapshot.
use super::{invalid, successor_dealer::common::retain_once};
use sha3::{Digest, Sha3_512};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

fn uncertain() -> io::Error {
    invalid("SigningStateUncertain: recover the original reservation and signed bytes before resuming")
}

fn bound(name: &str, message: &[u8], signed: Option<&[u8]>) -> [u8; 64] {
    let mut digest = Sha3_512::new();
    digest.update(b"MISAKA/local-signing-original/v1");
    digest.update((name.len() as u64).to_le_bytes());
    digest.update(name.as_bytes());
    digest.update((message.len() as u64).to_le_bytes());
    digest.update(message);
    digest.update([u8::from(signed.is_some())]);
    if let Some(bytes) = signed {
        digest.update(bytes);
    }
    digest.finalize().into()
}

/// Never infer absence from a broken symlink or an unreadable entry.
pub(super) fn missing(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// Call only if there is no signed original. An orphan reservation in a
/// legacy two-file format cannot distinguish a crash from payload loss.
pub(super) fn unused(dir: &Path, name: &str, reserved: bool) -> io::Result<()> {
    if reserved || !missing(&dir.join(format!("{name}.signing-v1")))? || !missing(&dir.join(format!("{name}.issued-v1")))? {
        return Err(uncertain());
    }
    Ok(())
}

/// With a distinct pre-sign stage, an interruption before the signer
/// can resume. Never backfill this stage from an old lone reservation.
pub(super) fn prepare(dir: &Path, name: &str, message: &[u8], prior: bool) -> io::Result<()> {
    unused(dir, name, false)?;
    let stage = format!("{name}.prepared-v1");
    if prior && missing(&dir.join(&stage))? {
        return Err(uncertain());
    }
    retain_once(dir, &stage, &bound(name, message, None))
}

/// One writer may cross this boundary, even if two local actors have the
/// same intent. Failure after it leaves a stop record, never a retry token.
pub(super) fn begin(dir: &Path, name: &str, message: &[u8]) -> io::Result<()> {
    unused(dir, name, false)?;
    let path = dir.join(format!("{name}.signing-v1"));
    let mut marker = super::options()
        .create_new(true)
        .open(path)
        .map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { uncertain() } else { e })?;
    marker.write_all(&bound(name, message, None))?;
    marker.sync_all()?;
    File::open(dir)?.sync_all()
}

/// The caller has authenticated the saved bytes against the exact local
/// scope and key. An intact legacy pair may be pinned without signing.
/// Both guards are compared on every retry, including after a branch switch.
pub(super) fn pin(dir: &Path, name: &str, message: &[u8], signed: &[u8]) -> io::Result<()> {
    for (suffix, data) in [("signing-v1", None), ("issued-v1", Some(signed))] {
        let file = format!("{name}.{suffix}");
        let expected = bound(name, message, data);
        let path = dir.join(&file);
        if missing(&path)? {
            retain_once(dir, &file, &expected)?;
        }
        if super::minimal_review_vote::optional_file(&path, 64)?.as_deref() != Some(expected.as_slice()) {
            return Err(uncertain());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_signing_never_grants_another_start_even_for_identical_input() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(unused(root, "duty", true).is_err());
        begin(root, "duty", b"ballot").unwrap();
        assert!(begin(root, "duty", b"ballot").is_err());
        assert!(begin(root, "duty", b"other").is_err());
        assert!(pin(root, "duty", b"other", b"signed").is_err());
        pin(root, "duty", b"ballot", b"signed").unwrap();
        fs::remove_file(root.join("duty.signing-v1")).unwrap();
        assert!(unused(root, "duty", false).is_err());
        assert!(begin(root, "duty", b"ballot").is_err());
        begin(root, "another", b"ballot").unwrap();
    }

    #[test]
    fn existing_original_pins_exact_bytes_and_does_not_follow_dangling_markers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        pin(root, "vote", b"message", b"legacy").unwrap();
        pin(root, "vote", b"message", b"legacy").unwrap();
        assert!(pin(root, "vote", b"message", b"replacement").is_err());
        fs::write(root.join("vote.signing-v1"), [0; 3]).unwrap();
        assert!(pin(root, "vote", b"message", b"legacy").is_err());
        std::os::unix::fs::symlink(root.join("missing"), root.join("other.issued-v1")).unwrap();
        assert!(begin(root, "other", b"message").is_err());
    }
}

use super::{MLDSA87KeyPair, MLDSA87Signature, Tb1ExposureJournal};
use kaspa_consensus_core::palw_tb1::{qualification::Tb1Ready, ready_carrier, signatures};

impl Tb1ExposureJournal {
    fn ready_slot(&self, row: &Tb1Ready<'_>) -> io::Result<(&Path, String)> {
        self.check_halt()?;
        self.check_journal_path()?;
        if row.holder_slot != self.slot as usize || super::binding(row.round_ref, &self.key)? != self.id {
            return Err(invalid("Ready signature differs from holder custody"));
        }
        let dir = self.path.parent().ok_or_else(|| invalid("missing Ready custody"))?;
        Ok((dir, format!("tb1-ready-{}-{}", faster_hex::hex_string(&self.id), row.dealer_slot)))
    }

    pub(super) fn pin_ready(&self, row: &Tb1Ready<'_>) -> io::Result<()> {
        let (dir, name) = self.ready_slot(row)?;
        let message = signatures::ready_message(row, ready_carrier::READY_MESSAGE_BYTES)
            .ok_or_else(|| invalid("invalid retained Ready message"))?;
        let signature = MLDSA87Signature::new(row.signature.try_into().map_err(|_| invalid("invalid Ready signature length"))?);
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&self.key, &message, signatures::READY_CONTEXT, &signature)
            .map_err(|_| invalid("invalid retained Ready signature"))?;
        pin(dir, &name, &message, row.signature)?;
        if missing(&dir.join(format!("{name}.signature")))? {
            retain_once(dir, &format!("{name}.signature"), row.signature)?;
        }
        if super::minimal_review_vote::optional_file(&dir.join(format!("{name}.signature")), 4627)?.as_deref() != Some(row.signature) {
            return Err(uncertain());
        }
        Ok(())
    }

    pub(super) fn sign_ready_once(&self, row: &Tb1Ready<'_>, key: &MLDSA87KeyPair, entropy: [u8; 32]) -> io::Result<MLDSA87Signature> {
        let (dir, name) = self.ready_slot(row)?;
        if self.key.as_slice() != key.verification_key.as_slice() {
            return Err(invalid("Ready signer differs from enrollment"));
        }
        let file = format!("{name}.signature");
        let sig = match super::minimal_review_vote::optional_file(&dir.join(&file), 4627)? {
            Some(raw) => MLDSA87Signature::new(raw.try_into().map_err(|_| invalid("invalid retained Ready length"))?),
            None => {
                let message =
                    signatures::ready_message(row, ready_carrier::READY_MESSAGE_BYTES).ok_or_else(|| invalid("invalid Ready size"))?;
                begin(dir, &name, &message)?;
                kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &message, signatures::READY_CONTEXT, entropy)
                    .map_err(|_| invalid("Ready signing failed"))?
            }
        };
        self.pin_ready(&Tb1Ready { signature: sig.as_slice(), ..*row })?;
        Ok(sig)
    }
}
