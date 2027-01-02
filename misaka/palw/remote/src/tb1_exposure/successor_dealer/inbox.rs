//! Immutable recipient records. A retransmission may confirm the same private
//! row and column. An inconsistent delivery cannot replace the first one.
use super::*;
use std::os::fd::AsRawFd;

mod receipt;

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

    fn cross(mut self, sender: usize, receipt: &RecoveryReceipt) -> io::Result<Self> {
        let holder = receipt.holders.get(sender).ok_or_else(|| invalid("unknown cross-check sender"))?;
        self.aad.extend(b"/cross/");
        self.aad.push(sender as u8);
        self.aad.extend(holder.lease.as_bytes());
        self.path.set_extension(format!("cross-{sender}"));
        Ok(self)
    }

    fn read<const N: usize>(&self, storage: &[u8; 32]) -> io::Result<[Tb1Field; N]> {
        let width = 32 + N * 66 + 16;
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != width as u64 || meta.mode() & 0o077 != 0 {
            return Err(invalid("invalid retained successor delivery"));
        }
        let mut row = Zeroizing::new(vec![0; width]);
        file.read_exact(&mut row)?;
        let (salt, sealed) = row.split_at_mut(32);
        let plain = record_key(storage, salt, &self.aad)?
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&self.aad), sealed)
            .map_err(|_| invalid("retained successor delivery authentication failed"))?;
        decode_fields(plain)
    }
}

fn save<const N: usize>(record: &Delivery, storage: &[u8; 32], body: &[u8], expected: [Tb1Field; N]) -> io::Result<()> {
    save_inner(record, storage, body, expected, SaveMode::Other)
}

enum SaveMode<'a> {
    Other,
    CommonReady,
    IndependentInbound,
    CommonInbound(&'a dyn Fn() -> io::Result<()>),
}

// A common Holder shares the poll with peer handshakes and funded duties.
// Return WouldBlock on contention so a new poll can recheck the selected
// assignment and original cut. Other custody users keep their existing lock.
fn lock_directory(path: &Path, nonblocking: bool) -> io::Result<File> {
    let directory = File::open(path)?;
    let flags = if nonblocking { libc::LOCK_EX | libc::LOCK_NB } else { libc::LOCK_EX };
    // SAFETY: the returned directory owns the descriptor through the final fsync.
    if unsafe { libc::flock(directory.as_raw_fd(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(directory)
}

fn save_inner<const N: usize>(
    record: &Delivery,
    storage: &[u8; 32],
    body: &[u8],
    expected: [Tb1Field; N],
    mode: SaveMode<'_>,
) -> io::Result<()> {
    let directory = lock_directory(record.path.parent().expect("custody directory"), !matches!(mode, SaveMode::Other))?;
    let inbound_view = match mode {
        SaveMode::CommonInbound(current) => Some(current),
        _ => None,
    };
    let inbound = inbound_view.is_some() || matches!(mode, SaveMode::IndependentInbound);
    let commit = || {
        if inbound {
            receipt::link(record)?;
            // A restored backup can materialize the two names separately.
            // No ACK until both refer to the authenticated original.
            if receipt::read::<N>(record, storage)? != expected {
                return Err(invalid("retained inbound receipt changed during commit"));
            }
        }
        directory.sync_all()
    };
    let previous = if inbound { receipt::read::<N>(record, storage) } else { record.read::<N>(storage) };
    match previous {
        Ok(saved) if saved == expected => return commit(),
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
    // The directory lock and pending-file sync can span a cut or reorg.
    // Only a first publication needs this guard. Never unlink a retained
    // original when the subsequent pre-acknowledgement check fails.
    if let Some(current) = inbound_view
        && let Err(error) = current()
    {
        std::fs::remove_file(&pending)?;
        directory.sync_all()?;
        return Err(error);
    }
    std::fs::hard_link(&pending, &record.path)?;
    std::fs::remove_file(pending)?;
    commit()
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

/// A missing record is an I/O error. A mismatching authenticated record remains available for complaint resolution.
pub fn cross_check_matches(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    recipient: usize,
    peer: usize,
    storage: &[u8; 32],
) -> io::Result<bool> {
    if peer == recipient {
        return Err(invalid("self cross-check"));
    }
    let record = Delivery::new(root, receipt, purpose, dealer, recipient)?.cross(peer, receipt)?;
    let [remote_row, remote_column] = record.read(storage)?;
    let pair = received_pair(root, receipt, purpose, dealer, recipient, storage)?;
    Ok(cross_values(pair, peer) == [remote_column, remote_row])
}

/// Prepare the unsigned complaints for a single dealer after a complete exchange.
pub fn complaint_messages(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    recipient: usize,
    storage: &[u8; 32],
    exchange_end: kaspa_consensus_core::Hash64,
) -> io::Result<Vec<Vec<u8>>> {
    use kaspa_consensus_core::palw_tb1::vss_public::{VssBroadcast, successor_broadcast_message};
    let pair = received_pair(root, receipt, purpose, dealer, recipient, storage)?;
    let mut messages = Vec::new();
    for peer in (0..receipt.holders.len()).filter(|&p| p != recipient) {
        let delivery = Delivery::new(root, receipt, purpose, dealer, recipient)?.cross(peer, receipt)?;
        let [remote_row, remote_column] = delivery.read(storage)?;
        let [row_at_peer, column_at_peer] = cross_values(pair, peer);
        if [remote_column, remote_row] != [row_at_peer, column_at_peer] {
            messages.push(successor_broadcast_message(
                receipt,
                purpose,
                dealer as u32,
                recipient as u32,
                exchange_end,
                VssBroadcast::Complaint { peer: peer as u32, row_at_peer, column_at_peer },
            ));
        }
    }
    Ok(messages)
}

pub fn consistency_message(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    parent: kaspa_consensus_core::Hash64,
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &[u8; 32],
    max_span: u64,
) -> io::Result<(kaspa_consensus_core::Hash64, Option<Vec<u8>>)> {
    let ((row, column), incoming) = holder_inputs(root, receipt, purpose, dealer, holder, storage)?;
    kaspa_consensus_core::palw_tb1::vss_public::successor_consistency(
        native,
        parent,
        receipt.round_ref(purpose),
        purpose,
        dealer,
        holder,
        &row,
        &column,
        &incoming,
        max_span,
    )
}

type HolderInputs = (([Tb1Field; 2], [Tb1Field; 2]), [Option<[Tb1Field; 2]>; 4]);
fn holder_inputs(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &[u8; 32],
) -> io::Result<HolderInputs> {
    let (row, column) = received_pair(root, receipt, purpose, dealer, holder, storage)?;
    let mut incoming = [None; 4];
    for (peer, value) in incoming.iter_mut().enumerate().filter(|(peer, _)| *peer != holder) {
        *value = Some(Delivery::new(root, receipt, purpose, dealer, holder)?.cross(peer, receipt)?.read(storage)?);
    }
    Ok(((row, column), incoming))
}

pub fn retained_ready_message(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    parent: kaspa_consensus_core::Hash64,
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &[u8; 32],
    max_span: u64,
) -> io::Result<(kaspa_consensus_core::Hash64, Option<Vec<u8>>)> {
    use kaspa_consensus_core::palw_tb1::{
        qualification::Tb1Ready, ready_carrier::successor_ready_message, vss_public::successor_ready_share,
    };
    let ((row, column), incoming) = holder_inputs(root, receipt, purpose, dealer, holder, storage)?;
    let round = receipt.round_ref(purpose);
    let (cut, outcome) = successor_ready_share(native, parent, round, purpose, dealer, holder, &row, &column, &incoming, max_span)?;
    let Some((end, value)) = outcome else {
        return Ok((cut, None));
    };
    let record = ready_record(root, receipt, purpose, dealer, holder, end)?;
    let bytes = Zeroizing::new(value.to_bytes());
    save(&record, storage, &bytes[..], [value])?;
    if record.read::<1>(storage)? != [value] {
        return Err(invalid("stored successor Ready share differs"));
    }
    let round_bytes = round.as_bytes();
    let message = successor_ready_message(&Tb1Ready {
        round_ref: &round_bytes,
        dealer_slot: dealer,
        holder_slot: holder,
        end,
        position: 0,
        signature: &[],
    })
    .ok_or_else(|| invalid("invalid successor Ready coordinates"))?;
    Ok((cut, Some(message)))
}

fn ready_record(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    end: kaspa_consensus_core::palw_tb1::qualification::Tb1VssEnd,
) -> io::Result<Delivery> {
    let mut record = Delivery::new(root, receipt, purpose, dealer, holder)?;
    record.aad.extend(b"/ready/");
    record.aad.extend(end.end_anchor);
    record.aad.extend(end.transcript_root);
    let name = blake2b_simd::blake2b(&record.aad).to_hex();
    record.path.set_file_name(format!("ready-{name}"));
    Ok(record)
}

pub fn check_ready_custody(
    root: &Path,
    receipt: &RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    end: kaspa_consensus_core::palw_tb1::qualification::Tb1VssEnd,
    storage: &[u8; 32],
) -> io::Result<()> {
    ready_record(root, receipt, purpose, dealer, holder, end)?.read::<1>(storage)?;
    Ok(())
}

/// Reopen all qualified columns without publishing any value. Only an absent
/// derived share can be rebuilt; authentication failures must surface.
pub fn restore_joint_custody(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    root: &Path,
    receipt: &RecoveryReceipt,
    joint: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::JointReadyReceipt,
    holder: usize,
    storage: &[u8; 32],
) -> io::Result<()> {
    use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::restore_ready_share;
    if !joint.matches_recovery(receipt) {
        return Err(invalid("joint Ready differs from the authorized successor"));
    }
    for (cut, purpose) in joint.rounds.iter().zip([RecoveryPurpose::Exec, RecoveryPurpose::Panel]) {
        for (dealer, end) in cut.qualified_ends() {
            let record = ready_record(root, receipt, purpose, dealer, holder, end)?;
            match record.read::<1>(storage) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            let ((row, column), incoming) = holder_inputs(root, receipt, purpose, dealer, holder, storage)?;
            let value = restore_ready_share(native, receipt, purpose, dealer, holder, end, &row, &column, &incoming)?;
            let bytes = Zeroizing::new(value.to_bytes());
            save(&record, storage, &bytes[..], [value])?;
            if record.read::<1>(storage)? != [value] {
                return Err(invalid("restored Ready share differs"));
            }
        }
    }
    Ok(())
}

fn reserve_and_sign_with<K>(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    tip: kaspa_consensus_core::Hash64,
    epoch: u64,
    freeze: crate::tb1_exposure::Tb1HolderFreeze,
    mut packet: Vec<u8>,
    journal: &mut crate::tb1_exposure::HolderJournal<K>,
    sign: impl FnOnce(&[u8], &K) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    use crate::tb1_exposure::stable_import_epoch;
    let previous = journal.read_record()?;
    if let Some(body) = &previous {
        freeze.check_window(journal.check_exposed(native, body, epoch)?)?;
    }
    journal.reserve_message(native, freeze, &packet, epoch, previous)?;
    let sig = sign(&packet, &journal.key)?;
    let saved = journal.read_record()?.ok_or_else(|| invalid("missing successor exposure reservation"))?;
    freeze.check_window(journal.check_exposed(native, &saved, epoch)?)?;
    journal.certified_window(native, freeze, epoch)?;
    if stable_import_epoch(native)? != epoch || native.get_sink() != tip {
        return Err(invalid("selected successor view changed"));
    }
    journal.check_journal_path()?;
    packet.extend(sig.as_slice());
    Ok(packet)
}

pub mod common;
