//! Immutable recipient records. A retransmission may confirm the same private
//! row and column. An inconsistent delivery cannot replace the first one.
use super::*;
use std::os::fd::AsRawFd;

struct Delivery {
    aad: Vec<u8>,
    path: std::path::PathBuf,
}

impl Delivery {
    fn new(root: &Path, receipt: &RecoveryReceipt, purpose: RecoveryPurpose, dealer: usize, recipient: usize) -> io::Result<Self> {
        let sender = receipt.holders.get(dealer).ok_or_else(|| invalid("unknown successor dealer"))?;
        let receiver = receipt.holders.get(recipient).ok_or_else(|| invalid("unknown successor recipient"))?;
        let round = receipt.round_ref(purpose);
        let mut aad = b"MISAKA/TB1/testnet12/local-delivery/v1".to_vec();
        aad.extend(round.as_bytes());
        aad.extend([dealer as u8, recipient as u8]);
        aad.extend(sender.lease.as_bytes());
        aad.extend(receiver.lease.as_bytes());
        let path = root.join("testnet12-successor-custody").join(format!("delivery-{round}-{dealer}-{recipient}"));
        Ok(Self { aad, path })
    }

    fn read(&self, storage: &[u8; 32]) -> io::Result<[Tb1Field; 4]> {
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != ROW as u64 || meta.mode() & 0o077 != 0 {
            return Err(invalid("invalid retained successor delivery"));
        }
        let mut row = Zeroizing::new(vec![0; ROW]);
        file.read_exact(&mut row)?;
        let (salt, sealed) = row.split_at_mut(32);
        let plain = record_key(storage, salt, &self.aad)?
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&self.aad), sealed)
            .map_err(|_| invalid("retained successor delivery authentication failed"))?;
        decode_fields(plain)
    }
}

pub(super) fn retain(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    recipient: usize,
    storage: &[u8; 32],
    body: &[u8],
) -> io::Result<()> {
    let expected = decode_fields(body)?;
    let record = Delivery::new(root, receipt, purpose, dealer, recipient)?;
    let directory = File::open(record.path.parent().expect("custody directory"))?;
    // SAFETY: directory owns the descriptor through the final fsync. A crash releases the lock.
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    match record.read(storage) {
        Ok(saved) if saved == expected => return directory.sync_all(),
        Ok(_) => return Err(invalid("conflicting successor dealer delivery")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let pending = record.path.with_extension("pending");
    match std::fs::remove_file(&pending) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let mut salt = [0; 32];
    SystemRandom::new().fill(&mut salt).map_err(|_| invalid("delivery storage salt unavailable"))?;
    let mut sealed = Zeroizing::new(body.to_vec());
    record_key(storage, &salt, &record.aad)?
        .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&record.aad), &mut *sealed)
        .map_err(|_| invalid("cannot seal successor delivery"))?;
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
    file.write_all(&salt)?;
    file.write_all(&sealed)?;
    file.sync_all()?;
    std::fs::hard_link(&pending, &record.path)?;
    std::fs::remove_file(pending)?;
    directory.sync_all()
}

/// Return the recipient's row and column for a subsequent cross-check. Its own
/// dealer input comes from the original polynomial without network loopback.
pub fn received_pair(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    recipient: usize,
    storage: &[u8; 32],
) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
    let delivery = Delivery::new(root, receipt, purpose, dealer, recipient)?;
    if dealer == recipient {
        let coeffs = coefficients(&mut open_file(root)?, receipt, dealer, purpose, storage)?;
        return Ok(bootstrap_dealer_pair(coeffs, Tb1BootstrapPlan::coordinates()[recipient]));
    }
    let [a, b, c, d] = delivery.read(storage)?;
    Ok(([a, b], [c, d]))
}
