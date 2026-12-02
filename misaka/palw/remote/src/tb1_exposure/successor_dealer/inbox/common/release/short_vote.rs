//! Append-only short-freeze reservation provisioned with the VSS secret.
//! Its filename excludes the close, current branch, selected key and vote.
use super::*;
use kaspa_consensus_core::palw_tb1::short_freeze::{DOMAIN, ShortFreeze};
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
    if saved.is_empty() {
        file.seek(SeekFrom::End(0))?;
        file.write_all(message)?;
    } else if saved != message {
        return Err(invalid("conflicting or incomplete short freeze vote reservation"));
    }
    file.sync_all()
}

pub(super) fn record(
    dir: &Path,
    statement: &ShortFreeze,
    seat: u8,
    key: &MLDSA87KeyPair,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    use libcrux_ml_dsa::ml_dsa_87;
    let message = statement.message();
    check()?;
    reserve(dir, statement.round, &message)?;
    check()?;
    let signature =
        ml_dsa_87::sign(&key.signing_key, &message, DOMAIN, [0; 32]).map_err(|_| invalid("short freeze signing failed"))?;
    ml_dsa_87::verify(&key.verification_key, &message, DOMAIN, &signature).map_err(|_| invalid("short freeze signature mismatch"))?;
    let mut vote = Vec::with_capacity(1 + signature.as_slice().len());
    vote.push(seat);
    vote.extend_from_slice(signature.as_slice());
    check()?;
    retain_once(dir, &format!("freeze-vote-{}-{seat}", statement.round), &vote)?;
    Ok(vote)
}

#[cfg(test)]
mod tests {
    use super::*;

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
