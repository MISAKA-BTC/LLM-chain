//! Common-duty private exchange: immutable encrypted records scoped to the assigned cohort and purpose.
use super::*;
pub mod edge;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{
        common_keys::channel_commitment,
        qualification::{Tb1Ready, Tb1VssEnd},
        ready_carrier::common_ready_message,
        vss_public::{common_ready_share, successor_ready::CommonVssEpoch},
    },
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87KeyPair, MLDSA87VerificationKey};

pub fn directory(root: &Path, epoch: &CommonVssEpoch) -> std::path::PathBuf {
    root.join(format!("common-tb1-{}", epoch.assignment))
}

fn entry(dir: &Path, round: Hash64, kind: &[u8], dealer: usize, holder: usize, peer: usize) -> Delivery {
    let mut aad = b"MISAKA/TB1/common-duty/custody/v2".to_vec();
    aad.extend(round.as_bytes());
    aad.extend(kind);
    aad.extend([dealer as u8, holder as u8, peer as u8]);
    let path = dir.join(blake2b_simd::blake2b(&aad).to_hex().as_str());
    Delivery { path, aad }
}

// Publish the discoverable marker only after the complete custody directory is durable.
// The temporary record travels inside the directory, so a restart can finish the same
// publication without sampling any new polynomial.
const PENDING_MARKER: &str = "pending-provision-marker";

fn verify_marker(path: &Path, expected: &[u8; 64]) -> io::Result<()> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("invalid common duty custody marker"));
    }
    let mut stored = Vec::new();
    file.take(65).read_to_end(&mut stored)?;
    if stored.as_slice() != expected {
        return Err(invalid("invalid common duty custody marker"));
    }
    Ok(())
}

fn finish_publication(root: &File, dir: &Path, marker: &Path, assignment: &[u8; 64]) -> io::Result<()> {
    let pending = dir.join(PENDING_MARKER);
    match verify_marker(&pending, assignment) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return verify_marker(marker, assignment),
        Err(e) => return Err(e),
    }
    root.sync_all()?;
    match std::fs::hard_link(&pending, marker) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => verify_marker(marker, assignment)?,
        Err(e) => return Err(e),
    }
    root.sync_all()?;
    std::fs::remove_file(pending)?;
    File::open(dir)?.sync_all()
}

/// Provision all three purpose-specific polynomials atomically once at assignment.
/// An incomplete existing directory or an incorrect storage key is an error.
pub fn prepare(
    root: &Path,
    epoch: &CommonVssEpoch,
    seat: usize,
    storage: &[u8; 32],
    blue: u64,
    short_policy: Option<Hash64>,
) -> io::Result<()> {
    if seat >= 4 {
        return Err(invalid("unknown common duty seat"));
    }
    let dir = directory(root, epoch);
    let marker = dir.with_extension("provisioned");
    let root_fd = lock_directory(root, true)?;
    let check = || -> io::Result<()> {
        for purpose in RecoveryPurpose::ORDERED {
            read_input::<4>(&dir, epoch.round_ref(purpose), "coeff", seat, seat, seat, storage)?;
        }
        finish_publication(&root_fd, &dir, &marker, &epoch.assignment.as_bytes())
    };
    match std::fs::symlink_metadata(&dir) {
        Ok(info) if info.is_dir() && info.mode() & 0o077 == 0 => return check(),
        Ok(_) => return Err(invalid("invalid common duty custody directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => return Err(invalid("previously provisioned common custody is missing")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    if epoch.plan.rounds.iter().any(|round| blue >= round.vss_and_freeze_blue[0]) {
        return Err(invalid("cannot provision common custody after the first exchange cutoff"));
    }
    let tmp = tempfile::tempdir_in(root)?;
    std::fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    for purpose in RecoveryPurpose::ORDERED {
        let bytes = fresh_dealer_coefficients()?;
        let record = entry(tmp.path(), epoch.round_ref(purpose), b"coeff", seat, seat, seat);
        save(&record, storage, &bytes, decode_fields::<4>(&bytes)?)?;
    }
    // A missing directory after publication must never silently create a fresh polynomial in an old round.
    release::provision(tmp.path(), epoch, seat, short_policy.is_some() && short_policy == epoch.capacity_policy)?;
    retain_once(tmp.path(), PENDING_MARKER, &epoch.assignment.as_bytes())?;
    std::fs::rename(tmp.path(), &dir)?;
    check()
}

// Include only public routing information in diagnostics. A missing cross
// during Ready is a different condition from a missing dealer row on send.
fn read_input<const N: usize>(
    dir: &Path,
    round: Hash64,
    kind: &'static str,
    dealer: usize,
    holder: usize,
    peer: usize,
    storage: &[u8; 32],
) -> io::Result<[Tb1Field; N]> {
    let record = entry(dir, round, kind.as_bytes(), dealer, holder, peer);
    let fields = match kind {
        "row" | "cross" => receipt::read(&record, storage),
        _ => record.read(storage),
    };
    fields.map_err(|e| io::Error::new(e.kind(), format!("VSS {kind} round={round} dealer={dealer} holder={holder} peer={peer}: {e}")))
}

/// Read-only scheduling hint for a cross-check sent by this seat. Only a
/// missing inbound row can be pending. Neither local custody errors nor
/// unauthenticated data authorize a transfer. The send path reopens the pair.
pub fn cross_row_available(
    root: &Path,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    dealer: usize,
    sender: usize,
    storage: &[u8; 32],
) -> io::Result<bool> {
    cross_row_available_at(&directory(root, epoch), epoch.round_ref(purpose), dealer, sender, storage)
}

fn cross_row_available_at(dir: &Path, round: Hash64, dealer: usize, sender: usize, storage: &[u8; 32]) -> io::Result<bool> {
    if dealer >= 4 || sender >= 4 {
        return Err(invalid("unknown common duty seat"));
    }
    // A missing local polynomial or custody directory is never pending.
    read_input::<4>(dir, round, "coeff", sender, sender, sender, storage)?;
    if dealer == sender {
        return Ok(true);
    }
    match read_input::<4>(dir, round, "row", dealer, sender, dealer, storage) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn pair(dir: &Path, round: Hash64, dealer: usize, holder: usize, storage: &[u8; 32]) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
    if dealer == holder {
        let coeff = read_input(dir, round, "coeff", dealer, holder, holder, storage)?;
        Ok(bootstrap_dealer_pair(coeff, Tb1BootstrapPlan::coordinates()[holder]))
    } else {
        let [a, b, c, d] = read_input(dir, round, "row", dealer, holder, dealer, storage)?;
        Ok(([a, b], [c, d]))
    }
}

#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub fn transfer(
    root: &Path,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    cross_dealer: Option<usize>,
    sender: usize,
    recipient: usize,
    local: usize,
    keys: [MLDSA87VerificationKey; 2],
    own: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
    current: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let dealer = cross_dealer.unwrap_or(sender);
    if dealer >= 4 || sender >= 4 || recipient >= 4 || sender == recipient || (local != sender && local != recipient) {
        return Err(invalid("invalid common duty private route"));
    }
    for (&seat, key) in [sender, recipient].iter().zip(&keys) {
        let bytes = key.as_slice().try_into().map_err(|_| invalid("invalid common channel key length"))?;
        if epoch.channels[seat][purpose.ordinal() as usize] != channel_commitment(bytes) {
            return Err(invalid("common duty channel differs from authorized binding"));
        }
    }
    let round = epoch.round_ref(purpose);
    transfer_checked(
        &directory(root, epoch),
        round,
        round,
        cross_dealer,
        sender,
        recipient,
        local,
        keys,
        own,
        storage,
        stream,
        Some(&current),
    )
}

fn transfer_bound(
    dir: &Path,
    round: Hash64,
    cross_dealer: Option<usize>,
    sender: usize,
    recipient: usize,
    local: usize,
    keys: [MLDSA87VerificationKey; 2],
    own: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
) -> io::Result<()> {
    transfer_bound_in_scope(dir, round, round, cross_dealer, sender, recipient, local, keys, own, storage, stream)
}

#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
fn transfer_bound_in_scope(
    dir: &Path,
    round: Hash64,
    wire_scope: Hash64,
    cross_dealer: Option<usize>,
    sender: usize,
    recipient: usize,
    local: usize,
    keys: [MLDSA87VerificationKey; 2],
    own: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
) -> io::Result<()> {
    transfer_checked(dir, round, wire_scope, cross_dealer, sender, recipient, local, keys, own, storage, stream, None)
}

#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
fn transfer_checked(
    dir: &Path,
    round: Hash64,
    wire_scope: Hash64,
    cross_dealer: Option<usize>,
    sender: usize,
    recipient: usize,
    local: usize,
    keys: [MLDSA87VerificationKey; 2],
    own: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
    common_view: Option<&dyn Fn() -> io::Result<()>>,
) -> io::Result<()> {
    let dealer = cross_dealer.unwrap_or(sender);
    if dealer >= 4 || sender >= 4 || recipient >= 4 || sender == recipient || (local != sender && local != recipient) {
        return Err(invalid("invalid private VSS route"));
    }
    if own.verification_key.as_slice() != keys[usize::from(local == recipient)].as_slice() {
        return Err(invalid("local channel key differs from selected seat"));
    }
    let cross = cross_dealer.is_some();
    let record = Record::new(
        wire_scope.as_bytes(),
        dealer as u32,
        sender as u32,
        recipient as u32,
        if cross { Phase::CrossCheck } else { Phase::Dealer },
        0,
        1,
    )?;
    if local == sender {
        let mut body = Zeroizing::new(Vec::new());
        if cross {
            for v in cross_values(pair(dir, round, dealer, sender, storage)?, recipient) {
                body.extend(v.to_bytes());
            }
        } else {
            let coeff = read_input(dir, round, "coeff", dealer, dealer, dealer, storage)?;
            let (row, col) = bootstrap_dealer_pair(coeff, Tb1BootstrapPlan::coordinates()[recipient]);
            for v in row.into_iter().chain(col) {
                body.extend(v.to_bytes());
            }
        }
        if let Some(current) = common_view {
            current()?;
        }
        record.send_common(stream, own, &keys[1], &body)
    } else {
        let out = entry(dir, round, if cross { b"cross" } else { b"row" }, dealer, recipient, sender);
        record.receive_common(stream, own, &keys[0], |body| {
            if let Some(current) = common_view {
                return receipt::accept(&out, storage, body, cross, current);
            }
            // Separate schedule and GC2 custody retain their existing
            // lifecycles and single-file storage format.
            if cross {
                save(&out, storage, body, decode_fields::<2>(body)?)
            } else {
                save(&out, storage, body, decode_fields::<4>(body)?)
            }
        })
    }
}

fn inputs(dir: &Path, round: Hash64, dealer: usize, holder: usize, storage: &[u8; 32]) -> io::Result<HolderInputs> {
    let local = pair(dir, round, dealer, holder, storage)?;
    let mut incoming = [None; 4];
    for (peer, fields) in incoming.iter_mut().enumerate().filter(|(peer, _)| *peer != holder) {
        *fields = Some(read_input(dir, round, "cross", dealer, holder, peer, storage)?);
    }
    Ok((local, incoming))
}

pub mod correction;
pub mod fast_cycle;
pub mod gc2;
pub mod schedule;
mod signing;
pub fn retained_ready(
    native: &dyn ConsensusApi,
    tip: Hash64,
    root: &Path,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &[u8; 32],
) -> io::Result<Option<Vec<u8>>> {
    prepare_ready(native, tip, root, epoch, purpose, dealer, holder, storage)?
        .map(PreparedReady::retain)
        .transpose()
        .map(Option::flatten)
}

/// Read-only result bound to its original branch, custody directory and key.
/// Only the holder's ordered commit path may reserve the message and save the share.
pub struct PreparedReady<'a> {
    native: &'a dyn ConsensusApi,
    tip: Hash64,
    dir: std::path::PathBuf,
    round: Hash64,
    dealer: usize,
    holder: usize,
    end: Tb1VssEnd,
    value: Tb1Field,
    storage: &'a [u8; 32],
    signer: MLDSA87VerificationKey,
}

impl PreparedReady<'_> {
    /// Publish only after checking the selected seat and reopening its exact
    /// end-bound share. A retained signature cannot authorize fresh custody.
    pub fn publish(self, key: &MLDSA87KeyPair, current: impl Fn() -> io::Result<()>) -> io::Result<()> {
        if key.verification_key.as_slice() != self.signer.as_slice() {
            return Err(invalid("common Ready signer differs from assigned seat"));
        }
        let message = ready_body(self.round, self.dealer, self.holder, self.end)?;
        let id = format!("{}-{}-{}", self.round, self.dealer, self.holder);
        let check = || {
            current()?;
            if self.native.get_sink() != self.tip {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        signing::Group::ready(&id, &message).publish(&self.dir, key, check, |signed| {
            check_ready_share(&self.dir, self.round, self.dealer, self.holder, self.end, self.value, self.storage, !signed)
        })
    }

    pub fn retain(self) -> io::Result<Option<Vec<u8>>> {
        if self.native.get_sink() != self.tip {
            return Ok(None);
        }
        retain_ready_output(&self.dir, self.round, self.dealer, self.holder, self.end, self.value, self.storage).map(Some)
    }
}

pub fn prepare_ready<'a>(
    native: &'a dyn ConsensusApi,
    tip: Hash64,
    root: &Path,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    storage: &'a [u8; 32],
) -> io::Result<Option<PreparedReady<'a>>> {
    if dealer >= 4 || holder >= 4 {
        return Err(invalid("unknown common duty seat"));
    }
    let round = epoch.round_ref(purpose);
    let scores = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let header = native.get_header(tip).map_err(io::Error::other)?;
    if !(scores[3]..scores[4]).contains(&header.blue_score) {
        return Ok(None);
    }
    let dir = directory(root, epoch);
    let ((row, column), incoming) = inputs(&dir, round, dealer, holder, storage)?;
    let span = scores[4].checked_sub(scores[0]).ok_or_else(|| invalid("invalid common duty deadline"))?;
    let (_, outcome) = common_ready_share(native, tip, epoch, purpose, dealer, holder, &row, &column, &incoming, span)?;
    let Some((end, value)) = outcome else { return Ok(None) };
    Ok(Some(PreparedReady {
        native,
        tip,
        dir,
        round,
        dealer,
        holder,
        end,
        value,
        storage,
        signer: MLDSA87VerificationKey::new(epoch.keys[holder]),
    }))
}

fn ready_output(dir: &Path, round: Hash64, dealer: usize, holder: usize, end: Tb1VssEnd) -> Delivery {
    let mut label = b"ready".to_vec();
    label.extend(end.end_anchor);
    label.extend(end.transcript_root);
    entry(dir, round, &label, dealer, holder, holder)
}

/// Reopen the exact release share without recreating a missing record or
/// exposing its value. The local publisher separately authenticates the packet.
pub fn check_local_ready_custody(root: &Path, assignment: Hash64, holder: usize, packet: &[u8]) -> io::Result<()> {
    let (round, dealer, end) = kaspa_consensus_core::palw_tb1::ready_carrier::common_ready_custody_target(packet, assignment, holder)
        .ok_or_else(|| invalid("different local common Ready assignment or seat"))?;
    let dir = root.join(format!("common-tb1-{assignment}"));
    let meta = std::fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.mode() & 0o077 != 0 {
        return Err(invalid("invalid common duty custody directory"));
    }
    let storage = Zeroizing::new(crate::tb1_exposure::common_keys::read_key(&root.join("common-87-keys/storage.key"))?);
    ready_output(&dir, round, dealer, holder, end)
        .read::<1>(&storage)
        .map_err(|e| io::Error::new(e.kind(), format!("common Ready custody for dealer {dealer}, holder {holder}: {e}")))?;
    Ok(())
}

fn retain_ready_output(
    dir: &Path,
    round: Hash64,
    dealer: usize,
    holder: usize,
    end: Tb1VssEnd,
    value: Tb1Field,
    storage: &[u8; 32],
) -> io::Result<Vec<u8>> {
    let message = ready_body(round, dealer, holder, end)?;
    // The reservation key excludes the fork-specific end.
    retain_once(dir, &format!("reserved-ready-{round}-{dealer}-{holder}"), &message)?;
    check_ready_share(dir, round, dealer, holder, end, value, storage, true)?;
    Ok(message)
}

fn ready_body(round: Hash64, dealer: usize, holder: usize, end: Tb1VssEnd) -> io::Result<Vec<u8>> {
    let raw = round.as_bytes();
    common_ready_message(&Tb1Ready { round_ref: &raw, dealer_slot: dealer, holder_slot: holder, end, signature: &[], position: 0 })
        .ok_or_else(|| invalid("invalid common duty Ready body"))
}

fn check_ready_share(
    dir: &Path,
    round: Hash64,
    dealer: usize,
    holder: usize,
    end: Tb1VssEnd,
    value: Tb1Field,
    storage: &[u8; 32],
    create: bool,
) -> io::Result<()> {
    let out = ready_output(dir, round, dealer, holder, end);
    if create {
        save_inner(&out, storage, &Zeroizing::new(value.to_bytes())[..], [value], SaveMode::CommonReady)?;
    }
    if out.read::<1>(storage)? != [value] {
        return Err(invalid("common duty Ready custody mismatch"));
    }
    Ok(())
}

/// Sync the record and directory before returning, including on identical retries.
pub fn retain_once(directory: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = directory.join(name);
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    pending.write_all(bytes)?;
    pending.as_file().sync_all()?;
    match pending.persist_noclobber(&path) {
        Ok(_) => (),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            let mut saved = Vec::new();
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)?
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut saved)?;
            if saved.as_slice() != bytes {
                return Err(io::Error::other("conflicting stored successor phase record"));
            }
        }
        Err(e) => return Err(e.error),
    }
    std::fs::File::open(directory)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_provisioning_publishes_only_the_staged_assignment() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("common-tb1-test");
        let root_fd = File::open(root.path()).unwrap();
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.with_extension("provisioned");
        let assignment = [7; 64];
        assert!(finish_publication(&root_fd, &dir, &marker, &assignment).is_err());
        for already_linked in [false, true] {
            retain_once(&dir, PENDING_MARKER, &assignment).unwrap();
            if already_linked {
                std::fs::hard_link(dir.join(PENDING_MARKER), &marker).unwrap();
            }
            assert!(finish_publication(&root_fd, &dir, &marker, &[8; 64]).is_err());
            finish_publication(&root_fd, &dir, &marker, &assignment).unwrap();
            assert!(!dir.join(PENDING_MARKER).exists());
            finish_publication(&root_fd, &dir, &marker, &assignment).unwrap();
            std::fs::remove_file(&marker).unwrap();
        }
    }

    #[test]
    fn busy_common_custody_yields_before_ack_or_ready_and_retries_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let round = Hash64::from_bytes([37; 64]);
        let storage = [91; 32];
        let end = Tb1VssEnd { end_anchor: [2; 64], transcript_root: [3; 64] };
        let row = entry(root, round, b"row", 2, 1, 2);
        let cross = entry(root, round, b"cross", 2, 1, 3);
        let ready = || check_ready_share(root, round, 2, 1, end, Tb1Field::from_bytes(&[0; 66]).unwrap(), &storage, true);
        let receive = || receipt::accept(&row, &storage, &[0; 264], false, || Ok(()));
        let receive_cross = || receipt::accept(&cross, &storage, &[0; 132], true, || Ok(()));
        let busy = || {
            let guard = lock_directory(root, true).unwrap();
            std::thread::scope(|scope| {
                let (send, recv) = std::sync::mpsc::channel();
                scope.spawn(move || {
                    let blocked = [lock_directory(root, true).map(drop), receive(), receive_cross(), ready()]
                        .map(|result| result.err().map(|error| error.kind()));
                    let _ = send.send(blocked);
                });
                // Drop the held lock before asserting, even if a regression
                // accidentally restores a blocking flock in the worker.
                let result = recv.recv_timeout(std::time::Duration::from_secs(5));
                drop(guard);
                assert_eq!(result.unwrap(), [Some(io::ErrorKind::WouldBlock); 4]);
            });
        };
        busy();
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
        receive().unwrap();
        receive_cross().unwrap();
        ready().unwrap();
        let original = std::fs::read(&row.path).unwrap();
        busy();
        receive().unwrap();
        receive_cross().unwrap();
        ready().unwrap();
        assert_eq!(std::fs::read(&row.path).unwrap(), original);
        assert!(inputs(root, round, 2, 1, &storage).is_err(), "one cross cannot stand for all peers");
        let mut other = [0; 264];
        other[20] = 1;
        assert!(receipt::accept(&row, &storage, &other, false, || Ok(())).is_err());
    }

    #[test]
    fn a_ready_reservation_survives_restart_before_the_share_and_refuses_another_end() {
        let dir = tempfile::tempdir().unwrap();
        let round = Hash64::from_bytes([31; 64]);
        let value = Tb1Field::from_bytes(&[0; 66]).unwrap();
        let key = [64; 32];
        let first = Tb1VssEnd { end_anchor: [2; 64], transcript_root: [3; 64] };
        let other = Tb1VssEnd { end_anchor: [5; 64], ..first };
        let message = common_ready_message(&Tb1Ready {
            round_ref: round.as_byte_slice(),
            dealer_slot: 1,
            holder_slot: 0,
            end: first,
            signature: &[],
            position: 0,
        })
        .unwrap();
        retain_once(dir.path(), &format!("reserved-ready-{round}-1-0"), &message).unwrap();
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        assert!(retain_ready_output(dir.path(), round, 1, 0, other, value, &key).is_err());
        assert_eq!(count(), 1);
        assert_eq!(retain_ready_output(dir.path(), round, 1, 0, first, value, &key).unwrap(), message);
        assert_eq!(retain_ready_output(dir.path(), round, 1, 0, first, value, &key).unwrap(), message);
        assert!(retain_ready_output(dir.path(), round, 1, 0, other, value, &key).is_err());
        assert_eq!(count(), 2);
    }

    #[test]
    fn common_ready_dispatch_reopens_only_the_original_release_share() {
        use kaspa_consensus_core::palw_tb1::{
            ready_carrier::COMMON_READY_PACKET_BYTES, vss_public::successor_ready::common_round_ref,
        };
        let root = tempfile::tempdir().unwrap();
        let assignment = Hash64::from_bytes([15; 64]);
        let dir = root.path().join(format!("common-tb1-{assignment}"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let keys = root.path().join("common-87-keys");
        std::fs::create_dir(&keys).unwrap();
        let storage = [21; 32];
        retain_once(&keys, "storage.key", &storage).unwrap();
        let value = Tb1Field::from_bytes(&[0; 66]).unwrap();
        let end = Tb1VssEnd { end_anchor: [2; 64], transcript_root: [3; 64] };
        let round = common_round_ref(assignment, RecoveryPurpose::Panel);
        // Only the custody lookup is under test. The local funding gate
        // authenticates the full signature before entering that lookup.
        let packet = |round: Hash64, dealer, end| {
            let mut bytes = common_ready_message(&Tb1Ready {
                round_ref: round.as_byte_slice(),
                dealer_slot: dealer,
                holder_slot: 1,
                end,
                signature: &[],
                position: 0,
            })
            .unwrap();
            bytes.resize(COMMON_READY_PACKET_BYTES, 0);
            bytes
        };
        let original = packet(round, 2, end);
        let check = |bytes: &[u8]| check_local_ready_custody(root.path(), assignment, 1, bytes);
        let record = ready_output(&dir, round, 2, 1, end).path;
        assert!(check(&original).is_err());
        assert!(!record.exists());
        retain_ready_output(&dir, round, 2, 1, end, value, &storage).unwrap();
        check(&original).unwrap();
        assert!(check_local_ready_custody(root.path(), assignment, 0, &original).is_err());
        assert!(check_local_ready_custody(root.path(), Hash64::from_bytes([16; 64]), 1, &original).is_err());
        assert!(check(&packet(common_round_ref(assignment, RecoveryPurpose::Exec), 2, end)).is_err());
        assert!(check(&packet(round, 3, end)).is_err());
        assert!(check(&packet(round, 2, Tb1VssEnd { end_anchor: [4; 64], ..end })).is_err());
        assert!(check(&packet(round, 2, Tb1VssEnd { transcript_root: [5; 64], ..end })).is_err());
        assert!(check(&original[..original.len() - 1]).is_err());
        let mut ciphertext = std::fs::read(&record).unwrap();
        ciphertext[32] ^= 1;
        std::fs::write(&record, &ciphertext).unwrap();
        assert!(check(&original).is_err());
        assert_eq!(std::fs::read(&record).unwrap(), ciphertext);
        std::fs::remove_file(&record).unwrap();
        assert_eq!(check(&original).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(!record.exists());
        assert!(dir.join(format!("reserved-ready-{round}-2-1")).exists());
    }

    #[test]
    fn cross_selection_waits_only_for_the_matching_dealer_row_and_reopens_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let round = Hash64::from_bytes([21; 64]);
        let storage = [92; 32];
        let body = [0; 4 * 66];
        let fields = decode_fields::<4>(&body).unwrap();
        let available = |dealer| cross_row_available_at(root, round, dealer, 1, &storage);
        assert!(available(1).is_err());
        assert!(available(2).is_err());
        assert!(available(4).is_err());
        let coeff = entry(root, round, b"coeff", 1, 1, 1);
        save(&coeff, &storage, &body, fields).unwrap();
        assert!(available(1).unwrap());
        assert!(!available(2).unwrap());
        let row = entry(root, round, b"row", 2, 1, 2);
        assert!(!row.path.exists());
        save(&row, &storage, &body, fields).unwrap();
        assert!(available(2).unwrap());
        assert!(!available(3).unwrap());
        assert!(cross_row_available_at(root, round, 2, 1, &[93; 32]).is_err());
        // A receipt for another dealer cannot be copied into this route.
        let other = entry(root, round, b"row", 3, 1, 3);
        std::fs::copy(&row.path, &other.path).unwrap();
        assert_eq!(available(3).unwrap_err().kind(), io::ErrorKind::InvalidData);
        std::fs::write(&row.path, b"torn").unwrap();
        assert_eq!(available(2).unwrap_err().kind(), io::ErrorKind::InvalidData);
        std::fs::remove_file(&coeff.path).unwrap();
        assert!(available(0).is_err());
    }

    #[test]
    fn a_received_cross_never_substitutes_for_a_row_or_another_peer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let round = Hash64::from_bytes([22; 64]);
        let storage = [93; 32];
        let four = [0; 4 * 66];
        let two = [0; 2 * 66];
        let get = || inputs(root, round, 2, 1, &storage);
        let cross = |peer| {
            save(&entry(root, round, b"cross", 2, 1, peer), &storage, &two, decode_fields::<2>(&two).unwrap()).unwrap();
        };
        cross(3);
        let missing = get().unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(missing.to_string().contains("VSS row"));
        save(&entry(root, round, b"row", 2, 1, 2), &storage, &four, decode_fields::<4>(&four).unwrap()).unwrap();
        cross(0);
        let missing = get().unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(missing.to_string().contains("dealer=2 holder=1 peer=2"));
        cross(2);
        assert!(get().is_ok());
    }

    #[test]
    fn private_deliveries_are_immutable_and_scoped_to_round_sender_and_receiver() {
        let temp = tempfile::tempdir().unwrap();
        let round = Hash64::from_bytes([1; 64]);
        let key = [11; 32];
        let mut fields = [0; 132];
        fields[65] = 4;
        fields[131] = 9;
        let values = decode_fields::<2>(&fields).unwrap();
        let record = entry(temp.path(), round, b"cross", 0, 1, 2);
        save(&record, &key, &fields, values).unwrap();
        save(&record, &key, &fields, values).unwrap();
        assert_eq!(record.read::<2>(&key).unwrap(), values);
        fields[131] = 8;
        assert!(save(&record, &key, &fields, decode_fields::<2>(&fields).unwrap()).is_err());
        for other in [
            entry(temp.path(), Hash64::from_bytes([2; 64]), b"cross", 0, 1, 2),
            entry(temp.path(), round, b"cross", 0, 2, 1),
            entry(temp.path(), round, b"row", 0, 1, 2),
        ] {
            std::fs::copy(&record.path, &other.path).unwrap();
            assert!(other.read::<2>(&key).is_err());
        }
    }
}

pub mod release;
