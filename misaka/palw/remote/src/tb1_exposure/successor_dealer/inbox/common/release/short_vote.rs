//! Append-only short-freeze reservation provisioned with the VSS secret.
//! Its filename excludes the close, current branch, selected key and vote.
use super::*;
use kaspa_consensus_core::palw_tb1::short_freeze::{DOMAIN, ShortFreeze, VOTE_BYTES};
use std::io::{Seek, SeekFrom};

const HEADER: &[u8; 8] = b"TB1SVJ01";

pub(super) fn provision(dir: &Path, round: Hash64) -> io::Result<()> {
    let mut file = OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join(format!("vote-lock-{round}")))?;
    file.write_all(HEADER)?;
    file.write_all(round.as_byte_slice())?;
    file.sync_all()?;
    File::open(dir)?.sync_all()
}

pub(super) fn reserve(dir: &Path, round: Hash64, message: &[u8]) -> io::Result<()> {
    check_reservation(dir, round, message, true).map(|_| ())
}

// Only the process that appended the intent may invoke the signer.
pub(super) fn check_reservation(dir: &Path, round: Hash64, message: &[u8], allow_new: bool) -> io::Result<bool> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(format!("vote-lock-{round}")))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 {
        return Err(invalid("invalid TB1 vote journal"));
    }
    crate::monetary_material::try_exclusive_lease(&file)?;
    let mut header = [0; 72];
    file.read_exact(&mut header)?;
    if &header[..8] != HEADER || &header[8..] != round.as_byte_slice() {
        return Err(invalid("incorrect TB1 vote journal binding"));
    }
    let mut saved = Vec::new();
    (&mut file).take(message.len() as u64 + 1).read_to_end(&mut saved)?;
    if saved.is_empty() && allow_new {
        file.seek(SeekFrom::End(0))?;
        file.write_all(message)?;
    } else if saved != message {
        return Err(invalid("conflicting or incomplete short freeze vote reservation"));
    }
    file.sync_all()?;
    Ok(saved.is_empty())
}

pub(super) fn record(
    dir: &Path,
    statement: &ShortFreeze,
    seat: u8,
    key: &MLDSA87KeyPair,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    record_bound(dir, statement.round, seat, key, &statement.message(), DOMAIN, check)
}

pub(super) fn record_bound(
    dir: &Path,
    round: Hash64,
    seat: u8,
    key: &MLDSA87KeyPair,
    message: &[u8],
    domain: &[u8],
    check: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    use libcrux_ml_dsa::ml_dsa_87;
    check()?;
    let name = format!("freeze-vote-{round}-{seat}");
    match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(dir.join(&name)) {
        Ok(mut file) => {
            let metadata = file.metadata()?;
            if !metadata.is_file() || metadata.len() != VOTE_BYTES as u64 {
                return Err(invalid("incorrect stored freeze ballot length"));
            }
            let mut vote = vec![0; VOTE_BYTES];
            file.read_exact(&mut vote)?;
            check_reservation(dir, round, message, false)?;
            if vote[0] != seat {
                return Err(invalid("incorrect stored freeze ballot seat"));
            }
            let signature = ml_dsa_87::MLDSA87Signature::new(vote[1..].try_into().map_err(|_| invalid("incorrect signature width"))?);
            ml_dsa_87::verify(&key.verification_key, message, domain, &signature)
                .map_err(|_| invalid("stored freeze ballot differs from original statement"))?;
            File::open(dir)?.sync_all()?;
            check()?;
            return Ok(vote);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    check()?;
    if !check_reservation(dir, round, message, true)? {
        return Err(invalid("SigningStateUncertain: reserved TB1 vote missing its signed bytes"));
    }
    // The durable reservation can span the final DAA edge. Keep the lock
    // even when the original view has closed before signing.
    check()?;
    let signature = ml_dsa_87::sign(&key.signing_key, message, domain, [0; 32]).map_err(|_| invalid("short freeze signing failed"))?;
    ml_dsa_87::verify(&key.verification_key, message, domain, &signature).map_err(|_| invalid("short freeze signature mismatch"))?;
    let mut vote = Vec::with_capacity(1 + signature.as_slice().len());
    vote.push(seat);
    vote.extend_from_slice(signature.as_slice());
    retain_once(dir, &name, &vote)?;
    check()?;
    Ok(vote)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retained_ballot_requires_the_original_durable_lock() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let mut statement = ShortFreeze {
            network: h(1),
            ruleset: h(2),
            assignment: h(3),
            purpose: RecoveryPurpose::Exec,
            round: h(4),
            close: h(5),
            freeze_id: h(6),
        };
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([8; 32]);
        provision(dir.path(), statement.round).unwrap();
        let first = record(dir.path(), &statement, 1, &key, || Ok(())).unwrap();
        assert_eq!(record(dir.path(), &statement, 1, &key, || Ok(())).unwrap(), first);
        let path = dir.path().join(format!("vote-lock-{}", statement.round));
        File::options().write(true).open(&path).unwrap().set_len(72).unwrap();
        statement.close = h(7);
        assert!(record(dir.path(), &statement, 1, &key, || Ok(())).is_err());
        assert_eq!(std::fs::metadata(path).unwrap().len(), 72);
    }

    #[test]
    fn expiry_after_freeze_reservation_prevents_signing_and_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(17);
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([9; 32]);
        provision(dir.path(), id).unwrap();
        let lock = dir.path().join(format!("vote-lock-{id}"));
        let initial = std::fs::metadata(&lock).unwrap().len();
        let blocked = record_bound(dir.path(), id, 0, &key, b"role", DOMAIN, || {
            if std::fs::metadata(&lock)?.len() > initial {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        });
        assert_eq!(blocked.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(std::fs::metadata(&lock).unwrap().len() > initial);
        let retry = record_bound(dir.path(), id, 0, &key, b"role", DOMAIN, || Ok(()));
        assert!(retry.unwrap_err().to_string().contains("SigningStateUncertain"));
        assert!(!dir.path().join(format!("freeze-vote-{id}-0")).exists());
    }

    #[test]
    fn lost_response_restores_vote_but_orphaned_intent_never_resigns() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(7);
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([8; 32]);
        provision(dir.path(), id).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            record_bound(dir.path(), id, 0, &key, b"one", DOMAIN, || {
                calls.set(calls.get() + 1);
                if calls.get() == 4 { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) }
            })
            .is_err()
        );
        let saved = dir.path().join(format!("freeze-vote-{id}-0"));
        let bytes = std::fs::read(&saved).unwrap();
        assert_eq!(record_bound(dir.path(), id, 0, &key, b"one", DOMAIN, || Ok(())).unwrap(), bytes);
        std::fs::remove_file(&saved).unwrap();
        let err = record_bound(dir.path(), id, 0, &key, b"one", DOMAIN, || Ok(())).unwrap_err();
        assert!(err.to_string().contains("SigningStateUncertain"));
        assert!(!saved.exists());
    }

    #[test]
    fn reservation_is_durable_and_partial_or_missing_records_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let round = Hash64::from_u64_word(1);
        assert!(reserve(dir.path(), round, b"first").is_err());
        provision(dir.path(), round).unwrap();
        reserve(dir.path(), round, b"first").unwrap();
        reserve(dir.path(), round, b"first").unwrap();
        assert!(reserve(dir.path(), round, b"other").is_err());
        let file = OpenOptions::new().write(true).open(dir.path().join(format!("vote-lock-{round}"))).unwrap();
        file.set_len(74).unwrap();
        assert!(reserve(dir.path(), round, b"first").is_err());
        assert!(provision(dir.path(), round).is_err());
    }
}
