//! Relay already released common-duty messages over the existing four seat connections.
use super::{TimedStream, handover_votes::current, retain_once};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{
        rebootstrap::RecoveryPurpose, release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES, vss_public::successor_ready::CommonVssEpoch,
    },
};
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"SRP1";

pub(super) fn name(round: Hash64, close: Hash64, seat: usize) -> String {
    let locator = format!("common-role-release-{round}-{close}-{seat}");
    format!("release-packet-{}", blake2b_simd::blake2b(locator.as_bytes()).to_hex())
}

fn directory(root: &Path, assignment: Hash64) -> PathBuf {
    root.join(format!("common-tb1-{assignment}"))
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid TB1 release file"));
    }
    let mut packet = Vec::new();
    file.take(MAX_SUCCESSOR_PACKET_BYTES as u64 + 1).read_to_end(&mut packet)?;
    if packet.len() > MAX_SUCCESSOR_PACKET_BYTES {
        return Err(io::Error::other("oversized TB1 release"));
    }
    Ok(Some(packet))
}

fn selected_close(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
) -> io::Result<Option<Hash64>> {
    let schedule = &epoch.plan.rounds[purpose.ordinal() as usize];
    let daa = native.get_header(tip).map_err(io::Error::other)?.daa_score;
    if !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&daa) {
        return Ok(None);
    }
    Ok(native.palw_tb1_short_freeze(tip, epoch.round_ref(purpose))?.map(|[_, close, _]| close))
}

pub(super) fn receive(
    stream: &mut impl Read,
    root: &Path,
    native: &dyn ConsensusApi,
    view: (Hash64, u64),
    epoch: &CommonVssEpoch,
    seat: usize,
) -> io::Result<()> {
    let mut header = [0; 3];
    stream.read_exact(&mut header)?;
    let [p, sender, receiver] = header.map(usize::from);
    let purpose = *RecoveryPurpose::ORDERED.get(p).ok_or_else(|| io::Error::other("invalid common release purpose"))?;
    if receiver != seat || sender >= 4 || sender == seat {
        return Err(io::Error::other("invalid common release route"));
    }
    let mut size = [0; 2];
    stream.read_exact(&mut size)?;
    let size = usize::from(u16::from_be_bytes(size));
    if size == 0 || size > MAX_SUCCESSOR_PACKET_BYTES {
        return Err(io::Error::other("invalid common release size"));
    }
    let mut packet = vec![0; size];
    stream.read_exact(&mut packet)?;
    let close =
        selected_close(native, view.0, epoch, purpose)?.ok_or_else(|| io::Error::other("common release has no accepted freeze"))?;
    native.palw_tb1_verify_common_share(view.0, epoch.assignment, purpose, close, sender, &packet)?;
    current(native, view.0, view.1)?;
    retain_once(&directory(root, epoch.assignment), &name(epoch.round_ref(purpose), close, sender), &packet)
}

#[derive(Default)]
pub(super) struct Exchange {
    next: usize,
    last_send: Option<Instant>,
}
impl Exchange {
    pub fn poll(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        view: (Hash64, u64),
        epoch: &CommonVssEpoch,
        seat: usize,
        peers: &[SocketAddr; 4],
    ) -> io::Result<()> {
        if self.last_send.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return Ok(());
        }
        let dir = directory(root, epoch.assignment);
        for offset in 0..12 {
            let index = (self.next + offset) % 12;
            let peer = index % 4;
            if peer == seat {
                continue;
            }
            let purpose = RecoveryPurpose::ORDERED[index / 4];
            let Some(close) = selected_close(native, view.0, epoch, purpose)? else { continue };
            let Some(raw) = read(&dir.join(name(epoch.round_ref(purpose), close, seat)))? else { continue };
            self.next = (index + 1) % 12;
            self.last_send = Some(Instant::now());
            native.palw_tb1_verify_common_share(view.0, epoch.assignment, purpose, close, seat, &raw)?;
            let timeout = Duration::from_millis(500);
            let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], timeout)?, timeout)?;
            current(native, view.0, view.1)?;
            stream.write_all(TAG)?;
            stream.write_all(&[(index / 4) as u8, seat as u8, peer as u8])?;
            stream.write_all(&(raw.len() as u16).to_be_bytes())?;
            return stream.write_all(&raw);
        }
        Ok(())
    }
}

pub(super) fn batch(
    root: &Path,
    native: &dyn ConsensusApi,
    view: (Hash64, u64),
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
) -> io::Result<Option<Vec<u8>>> {
    let round = epoch.round_ref(purpose);
    let Some(close) = selected_close(native, view.0, epoch, purpose)? else { return Ok(None) };
    let dir = directory(root, epoch.assignment);
    let mut records = Vec::new();
    for seat in 0..4 {
        if let Some(raw) = read(&dir.join(name(round, close, seat)))? {
            records.push((seat, raw));
        }
    }
    // Reconstruct the same retained batch on every retry even if a fourth share arrives later.
    // A faulty point cannot suppress reconstruction from the other three seats.
    let order = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
    let mut rejected = None;
    let ballot = format!("release-batch-{round}.seats");
    let saved = super::handover_votes::read_record::<3>(&dir.join(&ballot))?;
    for indices in order {
        if indices[2] >= records.len() {
            continue;
        }
        let selected = indices.map(|i| records[i].0 as u8);
        if saved.is_some_and(|s| s != selected) {
            continue;
        }
        let packets = indices.map(|i| records[i].1.clone());
        match native.palw_tb1_assemble_release_batch(view.0, purpose, close, &packets) {
            Ok(payload) => {
                current(native, view.0, view.1)?;
                retain_once(&dir, &ballot, &selected)?;
                return Ok(Some(payload));
            }
            Err(e) => rejected = Some(e),
        }
    }
    if let Some(e) = rejected {
        return Err(e);
    }
    Ok(None)
}
