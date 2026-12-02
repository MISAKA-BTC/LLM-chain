//! Local dealer custody for the first authorized successor. The three purposes
//! are provisioned together. Reopening only authenticates existing material.
use super::{invalid, vss_link::fresh_dealer_coefficients, vss_shares::record_key};
use kaspa_consensus_core::palw_tb1::{
    Tb1Field,
    rebootstrap::{RecoveryPurpose, RecoveryReceipt},
};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

const PLAIN: usize = 4 * 66;
const ROW: usize = 32 + PLAIN + 16;

fn context(receipt: &RecoveryReceipt, purpose: RecoveryPurpose, seat: usize) -> io::Result<Vec<u8>> {
    let holder = receipt.holders.get(seat).ok_or_else(|| invalid("unknown successor seat"))?;
    let mut aad = b"MISAKA/TB1/testnet12/local-dealer/v1".to_vec();
    aad.extend(receipt.round_ref(purpose).as_bytes());
    aad.extend(holder.lease.as_bytes());
    aad.push(seat as u8);
    Ok(aad)
}

pub fn provision(root: &Path, receipt: &RecoveryReceipt, seat: usize, storage: &[u8; 32]) -> io::Result<()> {
    let mut sealed = Vec::with_capacity(3 * ROW);
    for purpose in RecoveryPurpose::ORDERED {
        let aad = context(receipt, purpose, seat)?;
        let mut salt = [0; 32];
        SystemRandom::new().fill(&mut salt).map_err(|_| invalid("dealer storage salt unavailable"))?;
        let mut plain = fresh_dealer_coefficients()?;
        let tag = record_key(storage, &salt, &aad)?
            .seal_in_place_separate_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&aad), &mut plain[..])
            .map_err(|_| invalid("cannot seal successor dealer"))?;
        sealed.extend(salt);
        sealed.extend_from_slice(&plain);
        sealed.extend_from_slice(tag.as_ref());
    }
    let dir = root.join("testnet12-successor-custody");
    DirBuilder::new().mode(0o700).create(&dir)?;
    File::open(root)?.sync_all()?;
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("dealer"))?;
    file.write_all(&sealed)?;
    file.sync_all()?;
    File::open(dir)?.sync_all()
}

pub fn check(root: &Path, receipt: &RecoveryReceipt, seat: usize, storage: &[u8; 32]) -> io::Result<()> {
    let path = root.join("testnet12-successor-custody/dealer");
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.len() != (3 * ROW) as u64 {
        return Err(invalid("invalid successor custody file"));
    }
    for purpose in RecoveryPurpose::ORDERED {
        let aad = context(receipt, purpose, seat)?;
        let mut row = Zeroizing::new(vec![0; ROW]);
        file.read_exact(&mut row)?;
        let (salt, body) = row.split_at_mut(32);
        let plain = record_key(storage, salt, &aad)?
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&aad), body)
            .map_err(|_| invalid("successor custody differs from receipt or storage key"))?;
        for field in plain.chunks_exact(66) {
            if Tb1Field::from_bytes(field.try_into().expect("field width")).is_none() {
                return Err(invalid("noncanonical successor dealer coefficient"));
            }
        }
    }
    Ok(())
}
