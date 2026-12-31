//! Retained dedicated-lease custody and the current common-duty exchange.
use super::{invalid, vss_link::fresh_dealer_coefficients, vss_shares::record_key};
use kaspa_consensus_core::palw_tb1::{
    Tb1Field,
    bootstrap::Tb1BootstrapPlan,
    rebootstrap::{RecoveryPurpose, RecoveryReceipt},
    vss_holder::bootstrap_dealer_pair,
};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

mod inbox;
pub use inbox::common;
pub use inbox::{
    check_ready_custody, complaint_messages, consistency_message, cross_check_matches, received_pair, restore_joint_custody,
    retained_ready_message,
};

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

/// Keep all generation-one exposure records live across changes of selected
/// plan or clock window so previously exposed secrets survive branch changes.
#[derive(Default)]
pub struct SuccessorReleaseJournals {
    open: std::collections::BTreeMap<[u8; 64], super::SuccessorExposureJournal>,
    discovered: bool,
}

impl SuccessorReleaseJournals {
    pub fn observe(
        &mut self,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
        root: &Path,
        seat: usize,
        local_key: impl FnOnce() -> io::Result<MLDSA65VerificationKey>,
    ) -> io::Result<()> {
        let discovery = if self.discovered { Ok(()) } else { self.resume_existing(root, seat, local_key) };
        // A halted or damaged EXEC journal must not suppress observation of
        // a withdrawal affecting the previously exposed PANEL (or vice versa).
        let mut result = discovery;
        for journal in self.open.values_mut() {
            result = result.and(journal.observe_branch(native));
        }
        result
    }

    fn resume_existing(
        &mut self,
        root: &Path,
        seat: usize,
        local_key: impl FnOnce() -> io::Result<MLDSA65VerificationKey>,
    ) -> io::Result<()> {
        let dir = root.join("testnet12-successor-custody");
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.open.is_empty() => return Ok(()),
            Err(e) => return Err(e),
        };
        let key = local_key()?;
        let mut count = 0;
        let mut result = Ok(());
        for entry in entries {
            let path = entry?.path();
            if path.extension() != Some(std::ffi::OsStr::new("tb1-exposure")) {
                continue;
            }
            count += 1;
            result = result.and(self.open_record(&dir, &path, &key, seat));
        }
        // The custody directory is created exactly once. Historical two-journal
        // installations keep their EXEC/PANEL duties; a missing ROLE journal
        // is never synthesized on resume.
        let (expected, _) = custody_format(&mut open_file(root)?)?;
        if count != expected {
            return result.and(Err(invalid("incomplete successor exposure journal set")));
        }
        self.discovered = result.is_ok() && self.open.len() == expected;
        result
    }

    fn open_record(&mut self, dir: &Path, path: &Path, key: &MLDSA65VerificationKey, seat: usize) -> io::Result<()> {
        let mut id = [0; 64];
        let name = path.file_stem().and_then(|n| n.to_str()).ok_or_else(|| invalid("invalid exposure journal name"))?;
        if name.len() != id.len() * 2 {
            return Err(invalid("invalid exposure journal name"));
        }
        faster_hex::hex_decode(name.as_bytes(), &mut id).map_err(|_| invalid("invalid exposure journal name"))?;
        if super::location(dir, &id) != path {
            return Err(invalid("noncanonical exposure journal name"));
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.open.entry(id) {
            let (journal, _) = super::SuccessorExposureJournal::resume_bound(dir, id, key.clone(), seat as u32)?;
            entry.insert(journal);
        }
        Ok(())
    }
}

const CUSTODY_V2: &[u8; 8] = b"TB1CUST2";

/// Format, READY coefficients, and expected journal set are in the same
/// custody file. A missing journal can never downgrade the dealer generation.
fn custody_format(file: &mut File) -> io::Result<(usize, u64)> {
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(0))?;
    let mut first = [0; 8];
    file.read_exact(&mut first)?;
    if &first == CUSTODY_V2 && len == (3 * ROW + 8) as u64 {
        return Ok((3, 8));
    }
    if &first != CUSTODY_V2 && len == (3 * ROW) as u64 {
        return Ok((2, 0));
    }
    Err(invalid("invalid successor custody generation or length"))
}

fn open_file(root: &Path) -> io::Result<File> {
    let path = root.join("testnet12-successor-custody/dealer");
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 {
        return Err(invalid("invalid successor custody file"));
    }
    Ok(file)
}

fn coefficients(
    file: &mut File,
    receipt: &RecoveryReceipt,
    seat: usize,
    purpose: RecoveryPurpose,
    storage: &[u8; 32],
) -> io::Result<[Tb1Field; 4]> {
    let aad = context(receipt, purpose, seat)?;
    let (_, offset) = custody_format(file)?;
    file.seek(SeekFrom::Start(offset + purpose.ordinal() * ROW as u64))?;
    let mut row = Zeroizing::new(vec![0; ROW]);
    file.read_exact(&mut row)?;
    let (salt, body) = row.split_at_mut(32);
    let plain = record_key(storage, salt, &aad)?
        .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&aad), body)
        .map_err(|_| invalid("successor custody differs from receipt or storage key"))?;
    decode_fields(plain)
}

fn decode_fields<const N: usize>(body: &[u8]) -> io::Result<[Tb1Field; N]> {
    if body.len() != N * 66 {
        return Err(invalid("invalid VSS record width"));
    }
    let mut fields = [Tb1Field::from_bytes(&[0; 66]).unwrap(); N];
    for (field, raw) in fields.iter_mut().zip(body.chunks_exact(66)) {
        *field = Tb1Field::from_bytes(raw.try_into().expect("field width")).ok_or_else(|| invalid("noncanonical dealer field"))?;
    }
    Ok(fields)
}

pub fn check(root: &Path, receipt: &RecoveryReceipt, seat: usize, storage: &[u8; 32]) -> io::Result<()> {
    let mut file = open_file(root)?;
    for purpose in RecoveryPurpose::ORDERED {
        coefficients(&mut file, receipt, seat, purpose, storage)?;
    }
    Ok(())
}

use libcrux_ml_dsa::ml_dsa_65::MLDSA65VerificationKey;
use misaka_palw_tb1_channel::{Phase, Record};

fn cross_values((row, column): ([Tb1Field; 2], [Tb1Field; 2]), peer: usize) -> [Tb1Field; 2] {
    let x = Tb1BootstrapPlan::coordinates()[peer];
    let (r, c) = kaspa_consensus_core::palw_tb1::vss_holder::cross_check_values(&row, &column, x);
    [r, c]
}

/// Reopen a dealer correction covered by the locally retained complaint cut.
pub fn holder_correction(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &[u8; 32],
    cut: kaspa_consensus_core::Hash64,
    allowed: &[Vec<u8>],
) -> io::Result<Vec<u8>> {
    use kaspa_consensus_core::palw_tb1::vss_public::{VssBroadcast, successor_broadcast_message};
    let coordinate = *Tb1BootstrapPlan::coordinates().get(holder).ok_or_else(|| invalid("unknown correction holder"))?;
    let coeffs = coefficients(&mut open_file(root)?, receipt, dealer, purpose, storage)?;
    let (row, column) = bootstrap_dealer_pair(coeffs, coordinate);
    let body = successor_broadcast_message(
        receipt,
        purpose,
        dealer as u32,
        dealer as u32,
        cut,
        VssBroadcast::Reveal { holder: holder as u32, row: &row, column: &column },
    );
    let digest = blake2b_simd::blake2b(&body);
    if !allowed.iter().any(|entry| entry.as_slice() == digest.as_bytes()) {
        return Err(invalid("no verified correction for this holder at the complaint deadline"));
    }
    Ok(body)
}

/// Protocol 5.6 round 4. Each reveal is derived from the original polynomial
/// only when a signed complaint misstates the complainant's own evaluations.
pub fn correction_messages(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    storage: &[u8; 32],
    complaints: &kaspa_consensus_core::palw_tb1::vss_public::SuccessorComplaints,
) -> io::Result<Vec<Vec<u8>>> {
    use kaspa_consensus_core::palw_tb1::vss_public::{VssBroadcast, successor_broadcast_message};
    if complaints.round() != receipt.round_ref(purpose) || complaints.dealer() != dealer {
        return Err(invalid("complaints differ from successor dealer round"));
    }
    let coeffs = coefficients(&mut open_file(root)?, receipt, dealer, purpose, storage)?;
    let coords = Tb1BootstrapPlan::coordinates();
    let mut revealed = [false; 4];
    let mut messages = Vec::new();
    for ((holder, peer), (u, v)) in complaints.rows() {
        let pair = bootstrap_dealer_pair(coeffs, coords[holder]);
        if !revealed[holder] && cross_values(pair, peer) != [u, v] {
            messages.push(successor_broadcast_message(
                receipt,
                purpose,
                dealer as u32,
                dealer as u32,
                complaints.cut(),
                VssBroadcast::Reveal { holder: holder as u32, row: &pair.0, column: &pair.1 },
            ));
            revealed[holder] = true;
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod journal_format_tests {
    use super::*;

    #[test]
    fn expected_journals_come_from_the_custody_generation() {
        for (prefix, length, expected) in [
            (&[][..], 3 * ROW, Some((2, 0))),
            (CUSTODY_V2.as_slice(), 3 * ROW + 8, Some((3, 8))),
            (CUSTODY_V2.as_slice(), 3 * ROW, None),
            (&[][..], 3 * ROW + 8, None),
        ] {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(prefix).unwrap();
            file.set_len(length as u64).unwrap();
            assert_eq!(custody_format(&mut file).ok(), expected);
        }
    }
}
