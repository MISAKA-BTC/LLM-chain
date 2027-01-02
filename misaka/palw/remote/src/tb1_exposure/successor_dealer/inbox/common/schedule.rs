//! SCHEDULE uses a separate logical custody directory and independent encrypted polynomial.
use super::*;
use crate::tb1_exposure::{Tb1ExposureJournal, worker::ReleaseOutbox};
use kaspa_consensus_core::palw_tb1::{qualification::Tb1Roster, vss_holder::VssHolder, vss_public::VSS_PUBLIC_CONTEXT};
use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::{ScheduleRound, ScheduleTimingPlan};

pub fn custody(root: &Path, round: &ScheduleRound) -> std::path::PathBuf {
    use sha3::{Digest, Sha3_512};
    let key = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/SCHEDULE/custody/v1")
            .chain_update(round.network.as_byte_slice())
            .chain_update(round.generation.to_be_bytes())
            .chain_update(round.round.to_be_bytes())
            .finalize()
            .into(),
    );
    root.join(format!("schedule-{key}"))
}

pub fn prepare(
    root: &Path,
    round: &ScheduleRound,
    timing: &ScheduleTimingPlan,
    blue: u64,
    seat: usize,
    signer: &MLDSA87VerificationKey,
    storage: &[u8; 32],
) -> io::Result<()> {
    if seat >= 4 || timing.commitment()? != round.timing_plan {
        return Err(invalid("invalid SCHEDULE custody plan"));
    }
    let dir = custody(root, round);
    let marker = dir.with_extension("provisioned");
    let root_fd = File::open(root)?;
    // SAFETY: root_fd is held until rename, marker publication and directory sync complete.
    if unsafe { libc::flock(root_fd.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let id = round.round_ref();
    let check = || {
        entry(&dir, id, b"coeff", seat, seat, seat).read::<4>(storage)?;
        finish_publication(&root_fd, &dir, &marker, &id.as_bytes())
    };
    match std::fs::symlink_metadata(&dir) {
        Ok(info) if info.is_dir() && info.mode() & 0o077 == 0 => return check(),
        Ok(_) => return Err(invalid("invalid SCHEDULE custody directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => return Err(invalid("previously provisioned SCHEDULE custody is missing")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    if blue >= timing.exchange_through {
        return Err(invalid("missing SCHEDULE custody or expired exchange"));
    }
    let tmp = tempfile::tempdir_in(root)?;
    std::fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let bytes = fresh_dealer_coefficients()?;
    save(&entry(tmp.path(), id, b"coeff", seat, seat, seat), storage, &bytes, decode_fields::<4>(&bytes)?)?;
    Tb1ExposureJournal::provision(tmp.path(), id.as_byte_slice(), signer, seat as u32)?;
    release::provision_schedule_vote(tmp.path(), round)?;
    release::provision_schedule_exposure(tmp.path(), round)?;
    retain_once(tmp.path(), PENDING_MARKER, id.as_byte_slice())?;
    std::fs::rename(tmp.path(), &dir)?;
    check()
}

pub fn transfer(
    root: &Path,
    round: &ScheduleRound,
    channel_keys: &[[u8; 2592]; 4],
    cross: Option<usize>,
    sender: usize,
    recipient: usize,
    seat: usize,
    channel: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
) -> io::Result<()> {
    finished(advance_transfer(root, round, channel_keys, cross, sender, recipient, seat, channel, storage, stream, None)?)
}

pub fn advance_transfer(
    root: &Path,
    round: &ScheduleRound,
    channel_keys: &[[u8; 2592]; 4],
    cross: Option<usize>,
    sender: usize,
    recipient: usize,
    seat: usize,
    channel: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
    progress: Option<CommonProgress>,
) -> io::Result<Option<CommonProgress>> {
    let source = channel_keys.get(sender).ok_or_else(|| invalid("invalid SCHEDULE sender"))?;
    let dest = channel_keys.get(recipient).ok_or_else(|| invalid("invalid SCHEDULE recipient"))?;
    advance_checked(
        &custody(root, round),
        round.round_ref(),
        round.round_ref(),
        cross,
        sender,
        recipient,
        seat,
        [MLDSA87VerificationKey::new(*source), MLDSA87VerificationKey::new(*dest)],
        channel,
        storage,
        stream,
        None,
        progress,
    )
}

#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub fn public_packets(
    root: &Path,
    native: &dyn ConsensusApi,
    tip: Hash64,
    import: u64,
    blue: u64,
    round: &ScheduleRound,
    timing: &ScheduleTimingPlan,
    roster: Tb1Roster<'_>,
    seat: usize,
    dealer: usize,
    key: &MLDSA87KeyPair,
    storage: &[u8; 32],
    max_span: u64,
    max_entries: usize,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    if roster.holder_keys.get(seat).is_none_or(|k| k.as_slice() != key.verification_key.as_slice())
        || roster.root().map_err(|_| invalid("invalid SCHEDULE roster"))? != round.roster.as_bytes()
        || timing.commitment()? != round.timing_plan
    {
        return Err(invalid("SCHEDULE signer or plan differs"));
    }
    let boundaries =
        [timing.exchange_through, timing.complaints_through, timing.reveals_through, timing.ready_after, timing.ready_through];
    let Some(phase) = boundaries.windows(2).position(|w| (w[0]..w[1]).contains(&blue)) else { return Ok(Vec::new()) };
    let dir = custody(root, round);
    let id = round.round_ref();
    let ((row, column), incoming) = inputs(&dir, id, dealer, seat, storage)?;
    let mut holder = VssHolder::new(roster, id.as_bytes(), dealer as u32, seat as u32, &row, &column)?;
    for (peer, values) in incoming.into_iter().enumerate() {
        if let Some([a, b]) = values {
            holder.receive_cross_check(peer as u32, (a, b))?;
        }
    }
    if phase == 3 {
        let mut journal = Tb1ExposureJournal::resume(&dir, id.as_byte_slice(), &key.verification_key, seat as u32)?;
        let outbox = ReleaseOutbox::open(&dir)?;
        let packet = journal.publish_schedule_ready(
            native,
            tip,
            import,
            &holder,
            round,
            timing,
            key,
            storage,
            max_span,
            max_entries,
            &outbox,
        )?;
        return Ok(packet.into_iter().map(|bytes| (format!("schedule-ready-{id}-{dealer}-{seat}"), bytes)).collect());
    }
    let coeff = (seat == dealer && phase == 1).then(|| entry(&dir, id, b"coeff", seat, seat, seat).read::<4>(storage)).transpose()?;
    let messages = holder.schedule_messages(native, tip, timing, max_span, max_entries, coeff)?;
    let prefix = format!("schedule-vss-{id}-{dealer}-{seat}-{phase}");
    let digests: Vec<[u8; 64]> = messages.iter().map(|m| *blake2b_simd::blake2b(m).as_array()).collect();
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != import {
        return Err(invalid("SCHEDULE VSS branch changed"));
    }
    retain_once(&dir, &format!("reserved-{prefix}"), &borsh::to_vec(&digests)?)?;
    let mut packets = Vec::new();
    for (index, message) in messages.into_iter().enumerate() {
        let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &message, VSS_PUBLIC_CONTEXT, [0; 32])
            .map_err(|_| invalid("SCHEDULE VSS signing failed"))?;
        let payload = [message.as_slice(), sig.as_slice()].concat();
        let name = format!("{prefix}-{index}.packet");
        retain_once(&dir, &name, &payload)?;
        packets.push((name, payload));
    }
    Ok(packets)
}

pub fn shares(
    root: &Path,
    round: &ScheduleRound,
    seat: usize,
    dealers: &[usize],
    key: &MLDSA87VerificationKey,
    storage: &[u8; 32],
) -> io::Result<Vec<(usize, Tb1Field)>> {
    use kaspa_consensus_core::palw_tb1::ready_carrier::{READY_PACKET_BYTES, verify_ready_packet};
    let dir = custody(root, round);
    let id = round.round_ref().as_bytes();
    let journal = Tb1ExposureJournal::resume(&dir, &id, key, seat as u32)?;
    let outbox = ReleaseOutbox::open(&dir)?;
    dealers
        .iter()
        .map(|&dealer| {
            let bytes = outbox.read_ready(&id, seat as u32, dealer as u32, READY_PACKET_BYTES)?;
            let ready = verify_ready_packet(&bytes, &id, seat as u32, dealer as u32, key)
                .ok_or_else(|| invalid("incorrect SCHEDULE custody Ready"))?;
            Ok((dealer, journal.recover_ready_share(&ready, storage)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custody_remains_bound_to_first_profile_after_restart_and_rollback() {
        let root = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let timing = ScheduleTimingPlan {
            governing_plan: id(5),
            resources: id(6),
            exchange_through: 10,
            complaints_through: 12,
            reveals_through: 14,
            ready_after: 16,
            ready_through: 18,
            release_from: 28,
            deadline_exclusive: 40,
        };
        let mut round = ScheduleRound {
            network: id(1),
            generation: 2,
            round: 3,
            suite: id(4),
            roster: id(7),
            timing_plan: timing.commitment().unwrap(),
        };
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([5; 32]).verification_key;
        let storage = [11; 32];
        prepare(root.path(), &round, &timing, 1, 0, &key, &storage).unwrap();
        let path = custody(root.path(), &round);
        assert!(prepare(root.path(), &round, &timing, 20, 0, &key, &storage).is_ok());
        round.suite = id(9);
        assert_eq!(custody(root.path(), &round), path);
        assert!(prepare(root.path(), &round, &timing, 1, 0, &key, &storage).is_err());
        std::fs::remove_dir_all(&path).unwrap();
        assert!(prepare(root.path(), &round, &timing, 1, 0, &key, &storage).is_err());
        assert!(!path.exists());
    }
}
