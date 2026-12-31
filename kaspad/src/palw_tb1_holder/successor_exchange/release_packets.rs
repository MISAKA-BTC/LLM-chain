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
    io::{self, Read},
    net::{SocketAddr, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"SRP1";
pub(super) const ORIGINAL_TAG: &[u8; 4] = b"SRP2";

pub(super) use misaka_palw_remote::tb1_exposure::successor_dealer::common::release::packet_name as name;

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

#[derive(Clone, Copy)]
pub(super) struct Close {
    pub block: Hash64,
    pub certificate: Option<Hash64>,
}

pub(super) fn receive(
    stream: &mut impl Read,
    root: &Path,
    native: &dyn ConsensusApi,
    view: (Hash64, u64),
    epoch: &CommonVssEpoch,
    seat: usize,
    original_mining: bool,
    closes: &[Option<Close>; 3],
) -> io::Result<()> {
    let mut header = [0; 3];
    stream.read_exact(&mut header)?;
    let [p, sender, receiver] = header.map(usize::from);
    let purpose = *RecoveryPurpose::ORDERED.get(p).ok_or_else(|| io::Error::other("invalid common release purpose"))?;
    if receiver != seat || sender >= 4 || sender == seat || (original_mining && matches!(purpose, RecoveryPurpose::Role)) {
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
    let close = closes[p].ok_or_else(|| io::Error::other("common release has no accepted freeze"))?.block;
    if original_mining && native.palw_tb1_funded_mining_duty(view.0, epoch.assignment, seat, close, purpose)?.is_none() {
        return Ok(());
    }
    native.palw_tb1_verify_common_share(view.0, epoch.assignment, purpose, close, sender, &packet)?;
    current(native, view.0, view.1)?;
    let dir = directory(root, epoch.assignment);
    let source = name(epoch.round_ref(purpose), close, sender);
    match retain_once(&dir, &source, &packet) {
        Ok(()) => Ok(()),
        Err(error) => {
            let Some(prior) = read(&dir.join(source))? else { return Err(error) };
            let Some(evidence) =
                kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::compose_payload(&prior, &packet)
            else {
                return Err(error);
            };
            if native.palw_tb1_check_conflict_packet(view.0, &evidence)? != Some((epoch.assignment, sender as u8)) {
                return Err(error);
            }
            retain_once(&dir, &format!("conflict-{sender}.packet"), &evidence)
        }
    }
}

#[derive(Default)]
pub(super) struct Exchange {
    next: usize,
    held_collector: bool,
    role_source: Option<(Hash64, Hash64)>,
    last_send: Option<Instant>,
}
impl Exchange {
    fn observe_role_source(&mut self, assignment: Hash64, close: Hash64) {
        let source = (assignment, close);
        if self.role_source != Some(source) {
            self.role_source = Some(source);
            // Never inherit the prior assignment's partially traversed ROLE
            // cycle. Preserve the outstanding EXEC/PANEL turn and rate limit.
            self.next = self.next.min(8);
            self.held_collector = false;
        }
    }

    pub fn poll(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        view: (Hash64, u64),
        epoch: &CommonVssEpoch,
        seat: usize,
        peers: &[SocketAddr; 4],
        original_mining: bool,
        closes: &[Option<Close>; 3],
    ) -> io::Result<()> {
        if self.last_send.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return Ok(());
        }
        let dir = directory(root, epoch.assignment);
        if !original_mining && let Some(close) = closes[RecoveryPurpose::Role.ordinal() as usize] {
            self.observe_role_source(epoch.assignment, close.block);
        }
        let routes = if original_mining { 8 } else { 12 };
        for offset in 0..routes {
            let index = (self.next + offset) % routes;
            let peer = super::role_route::peer(index, epoch.epoch_number, 2);
            if peer == seat {
                continue;
            }
            let purpose = RecoveryPurpose::ORDERED[index / 4];
            let Some(Close { block: close, .. }) = closes[index / 4] else { continue };
            if original_mining && native.palw_tb1_funded_mining_duty(view.0, epoch.assignment, seat, close, purpose)?.is_none() {
                continue;
            }
            let Some(raw) = read(&dir.join(name(epoch.round_ref(purpose), close, seat)))? else { continue };
            let service = kaspa_consensus_core::palw_tb1::split_windows::Service::Release;
            let event = purpose != RecoveryPurpose::Role && native.palw_tb1_event_service(view.0, epoch.assignment)?;
            let daa =
                if event { native.get_virtual_daa_score() } else { native.get_header(view.0).map_err(io::Error::other)?.daa_score };
            if !native.palw_tb1_service_permits(view.0, epoch.assignment, purpose, service, daa)? {
                continue;
            }
            self.last_send = Some(Instant::now());
            let timeout = Duration::from_millis(500);
            let check = || {
                let end = epoch.plan.rounds[index / 4].deadline_exclusive_daa;
                super::Exchange::handover_view(native, view.0, view.1, end)?;
                if event && !native.palw_tb1_service_permits(view.0, epoch.assignment, purpose, service, daa)? {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            };
            let ready =
                native.palw_tb1_verify_common_share(view.0, epoch.assignment, purpose, close, seat, &raw).and_then(|()| check());
            (self.next, self.held_collector) = super::role_route::after_check(index, routes, self.held_collector, &ready);
            ready?;
            return super::timing::timed("release_connect_write_us", || {
                let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], timeout)?, timeout)?;
                let (tag, id): (&[u8], &[u8]) =
                    if original_mining { (ORIGINAL_TAG, epoch.assignment.as_byte_slice()) } else { (TAG, &[][..]) };
                super::write_checked_frame(
                    &mut stream,
                    [tag, id, &[(index / 4) as u8, seat as u8, peer as u8], &(raw.len() as u16).to_be_bytes(), &raw],
                    check,
                )
            });
        }
        Ok(())
    }
}

// A fourth unreadable share must not prevent three independent seats from
// reaching native verification. After the first assembly only its original
// seats are eligible, even if all three alternatives are now available.
fn batch_records(dir: &Path, round: Hash64, close: Hash64, saved: Option<[u8; 3]>) -> io::Result<Vec<(usize, Vec<u8>)>> {
    let mut records = Vec::new();
    let mut unavailable = None;
    for seat in 0..4 {
        if saved.is_some_and(|seats| !seats.contains(&(seat as u8))) {
            continue;
        }
        match read(&dir.join(name(round, close, seat))) {
            Ok(Some(raw)) => records.push((seat, raw)),
            Ok(None) => (),
            Err(error) => unavailable = Some(error),
        }
    }
    if records.len() < 3
        && let Some(error) = unavailable
    {
        return Err(error);
    }
    Ok(records)
}

pub(super) fn batch(
    root: &Path,
    native: &dyn ConsensusApi,
    view: (Hash64, u64),
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    gate: Close,
) -> io::Result<Option<Vec<u8>>> {
    let close = gate.block;
    let round = epoch.round_ref(purpose);
    let dir = directory(root, epoch.assignment);
    let ballot = format!("release-batch-{round}.seats");
    let saved = super::handover_votes::read_record::<3>(&dir.join(&ballot))?;
    let records = batch_records(&dir, round, close, saved)?;
    if records.len() < 3 || (gate.certificate.is_none() && !native.palw_tb1_batch_parent_stable(view.0, view.0, close, purpose)?) {
        return Ok(None);
    }
    // Reconstruct the same retained batch on every retry even if a fourth share arrives later.
    // A faulty point cannot suppress reconstruction from the other three seats.
    let order = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
    let mut rejected = None;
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

pub(super) fn reference(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    gate: Close,
    cursor: &mut Option<Hash64>,
) -> io::Result<Option<Vec<u8>>> {
    use kaspa_consensus_core::{
        palw_tb1::{
            publication::{ExecCertificateReference, PanelCertificateReference},
            release_batch_carrier::{COMMON_BATCH_TAG, common_batch_packets, matches_common_batch},
        },
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    let round = epoch.round_ref(purpose);
    let close = gate.block;
    let mut at = match *cursor {
        Some(block) if native.is_chain_ancestor_of(block, tip).map_err(io::Error::other)? => block,
        _ => tip,
    };
    for _ in 0..64 {
        if at == close {
            *cursor = None;
            return Ok(None);
        }
        let block = native.get_block(at).map_err(io::Error::other)?;
        if block.hash() != at {
            return Err(io::Error::other("missing selected release batch body"));
        }
        if block.header.daa_score < epoch.plan.rounds[purpose.ordinal() as usize].release_from_daa
            && (purpose == RecoveryPurpose::Role || !native.palw_tb1_event_service(tip, epoch.assignment)?)
        {
            *cursor = None;
            return Ok(None);
        }
        for tx in block.transactions.iter().filter(|tx| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && !tx.inputs.is_empty() && tx.payload.starts_with(COMMON_BATCH_TAG)
        }) {
            if !matches_common_batch(&block, at, &tx.payload) {
                continue;
            }
            let Ok(rows) = common_batch_packets(&tx.payload) else { continue };
            // Each authenticated release starts with the 4-byte length and the round reference.
            if rows.iter().any(|p| p.get(4..68) != Some(round.as_byte_slice().as_slice())) {
                continue;
            }
            let pre_batch = native.get_selected_parent_hash(at).map_err(io::Error::other)?;
            let ready = match gate.certificate {
                Some(certificate) => {
                    certificate == pre_batch || native.is_chain_ancestor_of(certificate, pre_batch).map_err(io::Error::other)?
                }
                None => native.palw_tb1_batch_parent_stable(tip, pre_batch, close, purpose)?,
            };
            if !ready {
                continue;
            }
            match native.palw_tb1_reopen_release_batch(tip, purpose, close, &rows, at) {
                Ok(payload) if payload == tx.payload => (),
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
                Err(e) => return Err(e),
            }
            if !misaka_palw_remote::tb1_exposure::worker::certificate::batch_was_paid(native, tip, at, tx.id())? {
                continue;
            }
            *cursor = Some(at);
            return Ok(Some(match purpose {
                RecoveryPurpose::Exec => ExecCertificateReference { close, batch: at }.encode(),
                RecoveryPurpose::Panel => PanelCertificateReference { close, batch: at }.encode(),
                RecoveryPurpose::Role => {
                    let Some((freeze, _)) = native.palw_tb1_open_role_freeze(tip, round)? else { return Ok(None) };
                    if freeze.block != close || freeze.round != round {
                        return Err(io::Error::other("selected ROLE freeze differs"));
                    }
                    [b"TB1CRA01".as_slice(), freeze.ready_cut.as_byte_slice(), at.as_byte_slice()].concat()
                }
            }));
        }
        let prior = native.get_selected_parent_hash(at).map_err(io::Error::other)?;
        if native.get_header_blue_score(prior).map_err(io::Error::other)? >= block.header.blue_score {
            return Err(io::Error::other("release history stalled"));
        }
        at = prior;
    }
    *cursor = Some(at);
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_role_resets_only_its_own_partial_turn() {
        let a = Hash64::from_u64_word(1);
        let b = Hash64::from_u64_word(2);
        let c = Hash64::from_u64_word(3);
        let sent = Some(Instant::now());
        let mut relay = Exchange { next: 10, last_send: sent, held_collector: true, ..Exchange::default() };
        relay.observe_role_source(a, b);
        assert_eq!(relay.next, 8);
        assert!(!relay.held_collector);
        relay.held_collector = true;
        relay.next = 11;
        relay.observe_role_source(a, b);
        assert_eq!(relay.next, 11);
        assert!(relay.held_collector);
        relay.observe_role_source(a, c);
        assert!(!relay.held_collector);
        assert_eq!(relay.next, 8);
        relay.next = 5;
        relay.observe_role_source(b, c);
        assert_eq!(relay.next, 5);
        assert_eq!(relay.last_send, sent);
    }

    #[test]
    fn damaged_fourth_share_does_not_block_three_candidates_or_replace_a_pinned_seat() {
        let root = tempfile::tempdir().unwrap();
        let round = Hash64::from_u64_word(1);
        let close = Hash64::from_u64_word(2);
        let path = |seat| root.path().join(name(round, close, seat));
        let candidates = |saved| batch_records(root.path(), round, close, saved);
        std::fs::write(path(1), vec![0; MAX_SUCCESSOR_PACKET_BYTES + 1]).unwrap();
        for seat in [0, 2, 3] {
            std::fs::write(path(seat), [seat as u8]).unwrap();
        }
        let expected = vec![(0, vec![0]), (2, vec![2]), (3, vec![3])];
        assert_eq!(candidates(None).unwrap(), expected);
        assert_eq!(candidates(Some([0, 2, 3])).unwrap(), expected);
        assert!(candidates(Some([0, 1, 2])).is_err());
        std::fs::remove_file(path(3)).unwrap();
        assert!(candidates(None).is_err());
        std::fs::write(path(1), [1]).unwrap();
        assert_eq!(candidates(Some([0, 2, 3])).unwrap().len(), 2);
        assert_eq!(candidates(None).unwrap().len(), 3);
    }
}
