//! Live private VSS for selected-edge contracts. This type cannot publish a
//! legacy Ready, vote or release. Its purpose-specific custody is never opened
//! by the old assignment-only path.
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::Projection;
use std::path::PathBuf;

/// A packet can only be constructed by reopening a checked signing group.
/// A cache entry never replaces the durable original or a retained Ready share.
pub struct Publication {
    assignment: Hash64,
    purpose: RecoveryPurpose,
    round: Hash64,
    seat: usize,
    phase: usize,
    cut: Hash64,
    name: String,
    packet: Vec<u8>,
    records: std::sync::Arc<signing::Snapshot>,
    share: Option<(usize, Tb1VssEnd)>,
}

impl Publication {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn packet(&self) -> &[u8] {
        &self.packet
    }
    pub fn purpose(&self) -> RecoveryPurpose {
        self.purpose
    }

    pub fn active(&self, projection: &Projection, seat: usize) -> io::Result<bool> {
        if self.assignment != projection.receipt().selected.assignment || self.seat != seat {
            return Ok(false);
        }
        let progress = projection.progress();
        let lane = if self.purpose == RecoveryPurpose::Role {
            &progress.role
        } else if let Ok(Some(pair)) = &progress.paid {
            &pair[self.purpose.ordinal() as usize]
        } else {
            return Ok(false);
        };
        Ok(lane.publication().is_some_and(|(phase, cut, _)| phase == self.phase && cut.block == self.cut.as_bytes())
            && projection.round(self.purpose)? == self.round)
    }

    pub fn recheck(&self, root: &Path, duty: Option<(Hash64, usize)>) -> io::Result<()> {
        if duty != Some((self.assignment, self.seat)) {
            return Err(invalid("selected publication lost its seat"));
        }
        let dir = root.join(format!("edge-vss-{}", self.round));
        let meta = std::fs::symlink_metadata(&dir)?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(invalid("invalid selected publication directory"));
        }
        verify_marker(&dir.with_extension("provisioned"), &self.round.as_bytes())?;
        self.records.recheck(&dir)?;
        if let Some((dealer, end)) = self.share {
            let storage = Zeroizing::new(crate::tb1_exposure::common_keys::read_key(&root.join("common-87-keys/storage.key"))?);
            ready_output(&dir, self.round, dealer, self.seat, end).read::<1>(&storage)?;
        }
        Ok(())
    }
}

pub struct Exchange<'a> {
    root: PathBuf,
    epoch: &'a CommonVssEpoch,
    projection: &'a Projection,
    native: &'a dyn ConsensusApi,
    seat: usize,
    lanes: [Option<(PathBuf, Hash64, u64, u64)>; 3],
    failures: [Option<io::Error>; 3],
}

// A failed local directory closes only its own exchange. Common authority,
// chain view and booking checks still fail the whole session.
fn open_windows<W, T>(windows: [Option<W>; 3], mut open: impl FnMut(W) -> io::Result<T>) -> ([Option<T>; 3], [Option<io::Error>; 3]) {
    let mut lanes = std::array::from_fn(|_| None);
    let mut failures = std::array::from_fn(|_| None);
    for (i, window) in windows.into_iter().enumerate() {
        if let Some(value) = window {
            match open(value) {
                Ok(lane) => lanes[i] = Some(lane),
                Err(error) => failures[i] = Some(error),
            }
        }
    }
    (lanes, failures)
}

fn provision(
    root: &Path,
    dir: &Path,
    round: Hash64,
    seat: usize,
    storage: &[u8; 32],
    current: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let marker = dir.with_extension("provisioned");
    let root_fd = lock_directory(root, true)?;
    let check = || {
        read_input::<4>(dir, round, "coeff", seat, seat, seat, storage)?;
        finish_publication(&root_fd, dir, &marker, &round.as_bytes())?;
        current()
    };
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && meta.mode() & 0o077 == 0 => return check(),
        Ok(_) => return Err(invalid("invalid selected-edge custody directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => return Err(invalid("previously provisioned selected-edge custody is missing")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    current()?;
    let tmp = tempfile::tempdir_in(root)?;
    std::fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let bytes = fresh_dealer_coefficients()?;
    let record = entry(tmp.path(), round, b"coeff", seat, seat, seat);
    save(&record, storage, &bytes, decode_fields::<4>(&bytes)?)?;
    retain_once(tmp.path(), PENDING_MARKER, &round.as_bytes())?;
    current()?;
    std::fs::rename(tmp.path(), dir)?;
    check()
}

// Vote and exposure locks belong to the assignment, not to a fork.
// Create the common manifest before any edge polynomial, with no legacy
// coefficients. A lost manifest must never reset signing authority.
fn prepare_locks(
    root: &Path,
    epoch: &CommonVssEpoch,
    seat: usize,
    short: bool,
    first: Option<Hash64>,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let dir = directory(root, epoch);
    provision_journal(root, &dir, epoch.assignment, first, current, |tmp| release::provision(tmp, epoch, seat, short))
}

fn provision_journal(
    root: &Path,
    dir: &Path,
    assignment: Hash64,
    first: Option<Hash64>,
    current: impl Fn() -> io::Result<()>,
    initialize: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let marker = dir.with_extension("provisioned");
    let guard = lock_directory(root, true)?;
    match std::fs::symlink_metadata(&dir) {
        Ok(info) if info.is_dir() && info.mode() & 0o077 == 0 => {
            let manifest = std::fs::symlink_metadata(dir.join("role-journal"))?;
            if !manifest.is_file() || manifest.len() == 0 {
                return Err(invalid("missing selected release manifest"));
            }
            verify_marker(&dir.join("edge-journal"), &assignment.as_bytes())?;
            return finish_publication(&guard, &dir, &marker, &assignment.as_bytes());
        }
        Ok(_) => return Err(invalid("invalid selected journal directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let round = first.ok_or_else(|| invalid("missing selected journal after exchange"))?;
    let prior = root.join(format!("edge-vss-{round}"));
    for path in [marker.clone(), prior.with_extension("provisioned"), prior] {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(invalid("selected journal disappeared")),
        }
    }
    current()?;
    let tmp = tempfile::tempdir_in(root)?;
    std::fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    initialize(tmp.path())?;
    retain_once(tmp.path(), "edge-journal", &assignment.as_bytes())?;
    retain_once(tmp.path(), PENDING_MARKER, &assignment.as_bytes())?;
    current()?;
    std::fs::rename(tmp.path(), &dir)?;
    finish_publication(&guard, &dir, &marker, &assignment.as_bytes())
}

impl<'a> Exchange<'a> {
    pub fn open(
        root: &Path,
        native: &'a dyn ConsensusApi,
        epoch: &'a CommonVssEpoch,
        projection: &'a Projection,
        seat: usize,
        storage: &[u8; 32],
        short_policy: Option<Hash64>,
    ) -> io::Result<Self> {
        if seat >= 4 {
            return Err(invalid("unknown selected-edge seat"));
        }
        let windows = projection.exchange_windows(native, epoch)?;
        prepare_locks(
            root,
            epoch,
            seat,
            short_policy.is_some() && short_policy == epoch.capacity_policy,
            windows[2].map(|w| w.0),
            || projection.check_view(native),
        )?;
        let (lanes, failures) = open_windows(windows, |(round, cut, release)| {
            let dir = root.join(format!("edge-vss-{round}"));
            provision(root, &dir, round, seat, storage, || projection.check_view(native))?;
            Ok((dir, round, cut, release))
        });
        projection.check_view(native)?;
        Ok(Self { root: root.to_path_buf(), native, projection, epoch, seat, lanes, failures })
    }

    /// Prepare the phase currently open for the next selected child.
    /// One transcript read per purpose. Independent dealers still advance
    /// when one dealer's private row is unavailable.
    pub fn publish(
        &self,
        purpose: RecoveryPurpose,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        prior: &mut [[Option<Hash64>; 4]; 3],
        ready: &mut [Option<Hash64>; 4],
        outbox: &mut Vec<Publication>,
    ) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::edge_public::Phase;
        let p = purpose.ordinal() as usize;
        if let Some(error) = &self.failures[p] {
            return Err(io::Error::new(error.kind(), format!("VSS custody lane {p} unavailable: {error}")));
        }
        let progress = self.projection.progress();
        let lane = if purpose == RecoveryPurpose::Role {
            &progress.role
        } else if let Ok(Some(pair)) = &progress.paid {
            &pair[p]
        } else {
            return Ok(());
        };
        let Some((index, header, _)) = lane.publication() else { return Ok(()) };
        let cut = Hash64::from_bytes(header.block);
        let saved = if index == 3 { ready } else { &mut prior[index] };
        if saved.iter().all(|v| *v == Some(cut)) {
            return Ok(());
        }
        let signer = self.epoch.keys.get(self.seat).ok_or_else(|| invalid("unknown selected-edge seat"))?;
        if signer.as_slice() != key.verification_key.as_slice() {
            return Err(invalid("wrong selected-edge signing key"));
        }
        let generation = self.native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let current = || {
            self.projection.check_view(self.native)?;
            if self.native.palw_producer_read_generation_v1() != Some(generation) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        let Some(mut phase) = Phase::read(self.native, self.epoch, self.projection, purpose)? else { return Ok(()) };
        let round = phase.round();
        if phase.index() != index || phase.cut() != cut {
            return Err(invalid("selected phase changed"));
        }
        let dir = self.root.join(format!("edge-vss-{round}"));
        // A cut can only reopen existing custody, never provision a new dealer.
        verify_marker(&dir.with_extension("provisioned"), &round.as_bytes())?;
        read_input::<4>(&dir, round, "coeff", self.seat, self.seat, self.seat, storage)?;
        let mut error = None;
        for (dealer, done) in saved.iter_mut().enumerate() {
            if *done == Some(cut) {
                continue;
            }
            current()?;
            let seat = self.seat;
            let mut prepare = || -> io::Result<()> {
                let mut retain = |group: signing::Group<'_>, share: Option<(usize, Tb1VssEnd)>| -> io::Result<()> {
                    let packets = group.published(&dir, &key.verification_key)?;
                    current()?;
                    let records = std::sync::Arc::new(group.snapshot(&packets));
                    for (name, packet) in packets {
                        if let Some(prior) = outbox.iter().find(|v| v.name == name) {
                            if prior.packet != packet || prior.cut != cut || prior.share != share {
                                return Err(invalid("selected publication changed during replay"));
                            }
                            continue;
                        }
                        outbox.push(Publication {
                            assignment: self.epoch.assignment,
                            purpose,
                            round,
                            seat,
                            phase: index,
                            cut,
                            name,
                            packet,
                            records: records.clone(),
                            share,
                        });
                    }
                    Ok(())
                };
                let messages = match index {
                    0 => correction::complaints(round, cut, dealer, seat, inputs(&dir, round, dealer, seat, storage)?),
                    1 if seat == dealer => {
                        let complaints = phase.complaints(dealer)?;
                        let coeffs = entry(&dir, round, b"coeff", dealer, dealer, dealer).read(storage)?;
                        correction::dealer_reveals(round, dealer, cut, coeffs, complaints.rows())?
                    }
                    1 => return Ok(()),
                    2 => {
                        let ((row, col), incoming) = inputs(&dir, round, dealer, seat, storage)?;
                        phase.consistency(dealer, seat, &row, &col, &incoming)?.into_iter().collect()
                    }
                    3 => {
                        let ((row, col), incoming) = inputs(&dir, round, dealer, seat, storage)?;
                        let Some((end, value)) = phase.ready(dealer, seat, &row, &col, &incoming)? else { return Ok(()) };
                        PreparedReady {
                            native: self.native,
                            tip: self.projection.receipt().selected.state_block,
                            dir: dir.clone(),
                            round,
                            dealer,
                            holder: seat,
                            end,
                            value,
                            storage,
                            signer: MLDSA87VerificationKey::new(*signer),
                        }
                        .publish(key, current)?;
                        let message = ready_body(round, dealer, seat, end)?;
                        return retain(signing::Group::ready(&format!("{round}-{dealer}-{seat}"), &message), Some((dealer, end)));
                    }
                    _ => return Err(invalid("unknown selected-edge phase")),
                };
                let group = signing::Group::correction(format!("vss-{round}-{dealer}-{seat}-{index}"), &messages)?;
                group.publish(&dir, key, current, |_| Ok(()))?;
                if messages.is_empty() {
                    return Ok(());
                }
                retain(group, None)
            };
            match prepare() {
                Ok(()) => {
                    current()?;
                    *done = Some(cut);
                }
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    pub fn deadlines(&self) -> [Option<(u64, u64)>; 3] {
        self.lanes.each_ref().map(|lane| lane.as_ref().map(|(_, _, cut, release)| (*cut, *release)))
    }

    fn lane(&self, p: usize) -> io::Result<(&Path, Hash64)> {
        self.lanes
            .get(p)
            .and_then(Option::as_ref)
            .map(|(dir, id, _, _)| (dir.as_path(), *id))
            .ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    pub fn cross_available(&self, p: usize, dealer: usize, storage: &[u8; 32]) -> io::Result<bool> {
        let (dir, round) = self.lane(p)?;
        cross_row_available_at(dir, round, dealer, self.seat, storage)
    }

    pub fn transfer(
        &self,
        p: usize,
        cross_dealer: Option<usize>,
        sender: usize,
        recipient: usize,
        keys: [MLDSA87VerificationKey; 2],
        own: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        finished(self.advance_transfer(p, cross_dealer, sender, recipient, keys, own, storage, stream, None)?)
    }

    pub fn advance_transfer(
        &self,
        p: usize,
        cross_dealer: Option<usize>,
        sender: usize,
        recipient: usize,
        keys: [MLDSA87VerificationKey; 2],
        own: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
        progress: Option<CommonProgress>,
    ) -> io::Result<Option<CommonProgress>> {
        let (dir, round) = self.lane(p)?;
        for (seat, key) in [sender, recipient].into_iter().zip(&keys) {
            let bytes = key.as_slice().try_into().map_err(|_| invalid("invalid selected-edge key"))?;
            if self.epoch.channels.get(seat).map(|row| row[p]) != Some(channel_commitment(bytes)) {
                return Err(invalid("selected-edge channel differs from authorized binding"));
            }
        }
        let current = || self.projection.check_view(self.native);
        current()?;
        let next = advance_checked(dir, round, round, cross_dealer, sender, recipient, self.seat, keys, own, storage, stream, Some(&current), progress)?;
        current()?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_journal_survives_round_change_and_never_recreates_exposure_rights() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("assignment");
        let id = Hash64::from_u64_word;
        let attempt = |owner, first| {
            provision_journal(root.path(), &dir, owner, first, || Ok(()), |tmp| retain_once(tmp, "role-journal", b"original"))
        };
        assert!(attempt(id(1), None).is_err());
        attempt(id(1), Some(id(2))).unwrap();
        let reopen = |owner| provision_journal(root.path(), &dir, owner, Some(id(3)), || Ok(()), |_| panic!("journal reset"));
        reopen(id(1)).unwrap();
        assert!(reopen(id(4)).is_err());
        std::fs::remove_file(dir.join("role-journal")).unwrap();
        assert!(reopen(id(1)).is_err());
        std::fs::rename(&dir, root.path().join("saved")).unwrap();
        assert!(reopen(id(1)).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn lost_paid_custody_never_disables_an_independent_role_or_replaces_missing_keys() {
        let root = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let open = |index: u64| {
            let dir = root.path().join(index.to_string());
            provision(root.path(), &dir, id(index), 0, &[4; 32], || Ok(()))?;
            Ok(index)
        };
        open(1).unwrap();
        std::fs::rename(root.path().join("1"), root.path().join("retained")).unwrap();
        let (lanes, errors) = open_windows([Some(1), None, Some(3)], open);
        assert_eq!(lanes, [None, None, Some(3)]);
        assert_eq!(errors.map(|e| e.is_some()), [true, false, false]);
        assert!(!root.path().join("1").exists());
    }

    #[test]
    fn exchange_restart_never_replaces_a_lost_or_different_round() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("round");
        let id = Hash64::from_u64_word;
        let open = |round, key| provision(root.path(), &dir, id(round), 0, &[key; 32], || Ok(()));
        assert!(provision(root.path(), &dir, id(1), 0, &[2; 32], || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(!dir.exists());
        open(1, 2).unwrap();
        open(1, 2).unwrap();
        assert!(open(2, 2).is_err());
        assert!(open(1, 3).is_err());
        std::fs::rename(&dir, root.path().join("retained")).unwrap();
        assert!(open(1, 2).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn four_seats_exchange_all_rows_then_cross_checks_after_reopening() {
        use std::{os::unix::net::UnixStream, time::Duration};
        let root = tempfile::tempdir().unwrap();
        let round = Hash64::from_u64_word(39);
        let seats = [0usize, 1, 2, 3];
        let dirs = seats.map(|i| root.path().join(format!("seat-{i}")));
        let storage = seats.map(|i| [i as u8 + 17; 32]);
        let keys = seats.map(|i| libcrux_ml_dsa::ml_dsa_87::generate_key_pair([i as u8 + 33; 32]));
        let reopen = || {
            for i in seats {
                provision(root.path(), &dirs[i], round, i, &storage[i], || Ok(())).unwrap();
            }
        };
        let deliver = |sender: usize, recipient: usize, cross: Option<usize>| {
            let (mut a, mut b) = UnixStream::pair().unwrap();
            for socket in [&a, &b] {
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                socket.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            }
            let peer = |seat: usize, stream: &mut UnixStream| {
                let public =
                    [sender, recipient].map(|i| MLDSA87VerificationKey::new(keys[i].verification_key.as_slice().try_into().unwrap()));
                transfer_checked(
                    &dirs[seat],
                    round,
                    round,
                    cross,
                    sender,
                    recipient,
                    seat,
                    public,
                    &keys[seat],
                    &storage[seat],
                    stream,
                    Some(&|| Ok(())),
                )
            };
            std::thread::scope(|scope| {
                let sent = scope.spawn(|| peer(sender, &mut a));
                peer(recipient, &mut b).unwrap();
                sent.join().unwrap().unwrap();
            });
        };
        reopen();
        for sender in seats {
            for recipient in seats.into_iter().filter(|s| *s != sender) {
                deliver(sender, recipient, None);
            }
        }
        reopen();
        for dealer in seats {
            for sender in seats {
                assert!(cross_row_available_at(&dirs[sender], round, dealer, sender, &storage[sender]).unwrap());
                for recipient in seats.into_iter().filter(|s| *s != sender) {
                    deliver(sender, recipient, Some(dealer));
                }
            }
        }
        reopen();
        for dealer in seats {
            for holder in seats {
                let (local, incoming) = inputs(&dirs[holder], round, dealer, holder, &storage[holder]).unwrap();
                for peer in seats.into_iter().filter(|s| *s != holder) {
                    let [r, c] = incoming[peer].unwrap();
                    assert_eq!(cross_values(local, peer), [c, r]);
                }
            }
        }
    }
}
