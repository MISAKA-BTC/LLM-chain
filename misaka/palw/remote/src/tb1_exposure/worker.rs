//! Resident release duty for already-enrolled, private bootstrap holders.
use super::{Tb1CustodyError, Tb1ExposureJournal, invalid, stable_import_epoch};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, freeze::Tb1MiningRound},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use ring::rand::{SecureRandom, SystemRandom};
use std::{io, path::Path};

pub mod certificate;
mod ready;

/// Additional blue blocks in a multi-parent template can advance the score
/// by more than one. The native template performs the exact scheduled test.
pub fn panel_close_due(native: &dyn ConsensusApi, plan: &Tb1BootstrapPlan, score: u64) -> bool {
    let target = plan.rounds[1][0];
    score > plan.rounds[0][0] && score < target && (score.checked_add(1) == Some(target) || native.get_virtual_parents_len() > 1)
}

pub struct BootstrapReleaseDuty {
    ready_ends: [Option<Hash64>; 4],
    round: Tb1MiningRound,
    journal: Tb1ExposureJournal,
    // Continue a bounded parent walk across ticks when starting far from the close.
    cursor: Option<Hash64>,
    batch_cursor: Option<Hash64>,
    delivered: bool,
}

impl BootstrapReleaseDuty {
    pub fn resume(params: &Params, plan: &Tb1BootstrapPlan, directory: &Path, key: &MLDSA87KeyPair) -> io::Result<[Self; 2]> {
        if kaspa_consensus_core::palw_tb1::bootstrap::holder_plan_at(params, u64::MAX) != Some(plan.id()) {
            return Err(invalid("TB1 worker plan differs from configured node schedule"));
        }
        let slot = plan
            .holder_keys
            .iter()
            .position(|k| k.as_slice() == key.verification_key.as_slice())
            .ok_or_else(|| invalid("TB1 worker key outside bootstrap roster"))?;
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let [exec, panel] = plan.rounds(domain.as_bytes())?;
        let open = |round: Tb1MiningRound| -> io::Result<Self> {
            // Resume the walk at the previously exposed close. Every publication still
            // observes finality and validates the cursor against the current selected parent.
            let (journal, cursor) =
                Tb1ExposureJournal::resume_with_anchor(directory, &round.id(), &key.verification_key, slot as u32)?;
            Ok(Self { round, journal, ready_ends: [None; 4], cursor, batch_cursor: None, delivered: false })
        };
        Ok([open(exec)?, open(panel)?])
    }

    /// Use the same exclusively leased round for VSS distribution and later
    /// release. Both transfer directions check the locally enrolled identity.
    pub fn transfer_vss(
        &mut self,
        link: &super::vss_link::BootstrapVssLink,
        stream: &mut (impl io::Read + io::Write),
        plan: &Tb1BootstrapPlan,
        params: &Params,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<()> {
        if self.advance_vss(link, None, stream, plan, params, key, storage)?.is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    /// The caller owns a single TCP connection until the result is None.
    /// Drop the returned continuation if that connection or assignment ends.
    pub fn advance_vss(
        &mut self, link: &super::vss_link::BootstrapVssLink,
        progress: Option<super::vss_link::BootstrapProgress>,
        stream: &mut (impl io::Read + io::Write),
        plan: &Tb1BootstrapPlan, params: &Params, key: &MLDSA87KeyPair, storage: &[u8; 32],
    ) -> io::Result<Option<super::vss_link::BootstrapProgress>> {
        link.advance_bootstrap(progress, stream, &mut self.journal, plan, params, key, storage)
    }

    /// The callback acknowledges only after durable delivery. Branch observation
    /// continues after delivery and expiry so observed finality withdrawal still
    /// latches the exclusively leased journal.
    pub fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        plan: &Tb1BootstrapPlan,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        deliver: impl FnOnce(&Tb1MiningRound, u32, Hash64, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.journal.observe_branch(native)?;
        if self.delivered {
            return Ok(());
        }
        let Some(hash) = self.selected_close(native)? else { return Ok(()) };
        let mut randomness = [0; 32];
        SystemRandom::new().fill(&mut randomness).map_err(|_| io::Error::other("TB1 release entropy unavailable"))?;
        let packet =
            self.journal.sign_stored_bootstrap_release(native, hash, self.round.purpose, plan, storage_key, key, randomness)?;
        deliver(&self.round, self.journal.slot, hash, &packet)?;
        self.delivered = true;
        Ok(())
    }

    /// Collect public releases using this node's selected branch and schedule.
    pub fn publication_batch(
        &mut self,
        native: &dyn ConsensusApi,
        directories: &[std::path::PathBuf; 4],
    ) -> io::Result<Option<super::delivery::HolderBatch>> {
        self.journal.observe_branch(native)?;
        let Some(close) = self.selected_close(native)? else { return Ok(None) };
        super::delivery::HolderBatch::from_selected_outboxes(native, close, self.round.purpose, directories)
    }

    fn selected_close(&mut self, native: &dyn ConsensusApi) -> io::Result<Option<Hash64>> {
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let head = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?;
        if head.daa_score < self.round.release_from_daa
            || head.daa_score >= self.round.deadline_exclusive_daa
            || head.blue_score < self.round.close_blue_score
        {
            return Ok(None);
        }
        self.locate_close(native, epoch, tip)
    }

    /// Recover the EXEC close even after its release window, when preparing
    /// the later PANEL cut. The node checks the certificate and complete intake
    /// against the actual candidate parent before the publisher submits it.
    pub fn panel_close_payload(
        &mut self,
        native: &dyn ConsensusApi,
        plan: &Tb1BootstrapPlan,
        policy: &kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy,
        assignments: &ReleaseOutbox,
    ) -> io::Result<Option<Vec<u8>>> {
        self.journal.observe_branch(native)?;
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let head = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?;
        if self.round.purpose != kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose::Exec
            || !panel_close_due(native, plan, head.blue_score)
            || head.daa_score >= plan.rounds[1][1]
        {
            return Ok(None);
        }
        let Some(close) = self.locate_close(native, epoch, tip)? else { return Ok(None) };
        assignments.panel_payload(close, policy).map(Some)
    }

    fn locate_close(&mut self, native: &dyn ConsensusApi, epoch: u64, tip: Hash64) -> io::Result<Option<Hash64>> {
        let mut hash = match self.cursor.take() {
            Some(prior) if native.is_chain_ancestor_of(prior, tip).map_err(Tb1CustodyError::NativeRead)? => prior,
            _ => tip,
        };
        for _ in 0..64 {
            let header = native.get_header(hash).map_err(Tb1CustodyError::NativeRead)?;
            if header.blue_score <= self.round.close_blue_score {
                self.cursor = Some(hash);
                if header.blue_score != self.round.close_blue_score {
                    self.cursor = None;
                    return Ok(None);
                }
                if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
                    return Err(Tb1CustodyError::ViewChanged { tip }.into());
                }
                return Ok(Some(hash));
            }
            let parent = native.get_ghostdag_data(hash).map_err(Tb1CustodyError::NativeRead)?.selected_parent;
            if parent == hash {
                return Err(invalid("TB1 selected-parent walk stalled"));
            }
            hash = parent;
        }
        self.cursor = Some(hash);
        Ok(None)
    }
}

/// Local handoff between a leased holder and a publisher. Packets are still
/// authenticated by the publisher against its own selected branch.
pub struct ReleaseOutbox(std::path::PathBuf);
impl ReleaseOutbox {
    pub fn open(directory: &Path) -> io::Result<Self> {
        let path = directory.canonicalize()?;
        if !path.is_dir() {
            return Err(invalid("TB1 outbox must be a directory"));
        }
        Ok(Self(path))
    }
    fn path(&self, round: &[u8; 64], slot: u32) -> std::path::PathBuf {
        self.0.join(format!("{}-{slot}.tb1rel", faster_hex::hex_string(round)))
    }
    /// The holder's journal lease serializes publications of this round/slot.
    pub fn publish(&self, round: &[u8; 64], slot: u32, packet: &[u8]) -> io::Result<()> {
        self.write(self.path(round, slot), packet)
    }
    /// A resident holder may sign the same release again after restart. Keep the
    /// first authenticated packet so its batch commitment survives redelivery.
    pub fn publish_signed_release(
        &self,
        round: &[u8; 64],
        slot: u32,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey,
        packet: &[u8],
    ) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::{
            release_batch_carrier::decode_release_batch,
            signatures::{RELEASE_CONTEXT, release_message},
        };
        let message = |bytes: &[u8]| {
            let rows = decode_release_batch(bytes, 1, packet.len()).map_err(|_| invalid("invalid TB1 release in outbox handoff"))?;
            let signed = rows[0].view(); // The decoder requires a nonempty batch.
            if signed.row.context.round_ref != round || signed.row.holder_slot != slot as usize {
                return Err(invalid("TB1 release differs from outbox round or slot"));
            }
            let preimage = release_message(&signed.row, packet.len()).ok_or_else(|| invalid("invalid TB1 release message"))?;
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(key, &preimage, RELEASE_CONTEXT, signed.signature)
                .map_err(|_| invalid("invalid outbox release signature"))?;
            Ok(preimage)
        };
        let outgoing = message(packet)?;
        match self.read(round, slot, packet.len()) {
            Ok(prior) => {
                if message(&prior)? != outgoing {
                    return Err(invalid("conflicting TB1 release in outbox"));
                }
                std::fs::File::open(&self.0)?.sync_all()
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.publish(round, slot, packet),
            Err(e) => Err(e),
        }
    }

    /// Preserve the first signed packet for this dealer. A randomized
    /// signature over the same Ready must not change a fee transaction on retry.
    pub fn publish_ready(
        &self,
        round: &[u8; 64],
        slot: u32,
        dealer: u32,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey,
        packet: &[u8],
    ) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::ready_carrier::verify_ready_packet;
        let row = verify_ready_packet(packet, round, slot, dealer, key).ok_or_else(|| invalid("invalid outgoing TB1 Ready"))?;
        match self.read_ready(round, slot, dealer, packet.len()) {
            Ok(prior) => {
                if verify_ready_packet(&prior, round, slot, dealer, key).is_none_or(|p| p.end != row.end) {
                    return Err(invalid("conflicting TB1 Ready in outbox"));
                }
                std::fs::File::open(&self.0)?.sync_all()
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.write(self.ready_path(round, slot, dealer), packet),
            Err(e) => Err(e),
        }
    }
    fn ready_path(&self, round: &[u8; 64], slot: u32, dealer: u32) -> std::path::PathBuf {
        self.0.join(format!("{}-{slot}-{dealer}.tb1ready", faster_hex::hex_string(round)))
    }
    pub fn read_ready(&self, round: &[u8; 64], slot: u32, dealer: u32, max_bytes: usize) -> io::Result<Vec<u8>> {
        Self::read_file(self.ready_path(round, slot, dealer), max_bytes)
    }
    fn write(&self, path: std::path::PathBuf, packet: &[u8]) -> io::Result<()> {
        use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};
        let pending = path.with_extension("pending");
        match fs::remove_file(&pending) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let mut staged = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
        staged.write_all(packet)?;
        staged.sync_all()?;
        fs::rename(pending, path)?;
        fs::File::open(&self.0)?.sync_all()
    }
    pub fn read(&self, round: &[u8; 64], slot: u32, max_bytes: usize) -> io::Result<Vec<u8>> {
        Self::read_file(self.path(round, slot), max_bytes)
    }
    fn panel_path(&self, close: Hash64) -> std::path::PathBuf {
        self.0.join(format!("{close}.tb1panel"))
    }

    /// A single material provider owns this outbox. The signature sequence is
    /// in the selected intake's slot/claim order, as required by the carrier.
    pub fn publish_panel_assignments(
        &self,
        close: Hash64,
        policy: &kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy,
        assignments: &[(Hash64, &libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature)],
    ) -> io::Result<()> {
        if assignments.len() > usize::from(policy.max_originals) {
            return Err(invalid("PANEL assignments exceed policy capacity"));
        }
        self.write(self.panel_path(close), &policy.carrier(close, assignments))
    }

    pub fn panel_payload(
        &self,
        close: Hash64,
        policy: &kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy,
    ) -> io::Result<Vec<u8>> {
        let prefix = policy.carrier(close, &[]);
        let width = 64 + std::mem::size_of::<libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature>();
        match Self::read_file(self.panel_path(close), prefix.len() + width * usize::from(policy.max_originals)) {
            Ok(packet) if packet.starts_with(&prefix) && (packet.len() - prefix.len()).is_multiple_of(width) => Ok(packet),
            Ok(_) => Err(invalid("invalid PANEL assignment envelope")),
            // Only the native candidate check can authorize an empty intake.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(prefix),
            Err(e) => Err(e),
        }
    }
    fn read_file(path: std::path::PathBuf, max_bytes: usize) -> io::Result<Vec<u8>> {
        use std::{io::Read, os::unix::fs::OpenOptionsExt};
        let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > max_bytes as u64 {
            return Err(invalid("invalid TB1 outbox packet size"));
        }
        let mut packet = Vec::new();
        file.take((max_bytes as u64).saturating_add(1)).read_to_end(&mut packet)?;
        if packet.len() as u64 != meta.len() {
            return Err(invalid("TB1 outbox packet size changed"));
        }
        Ok(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::{
        release_batch_carrier::{PublishedRelease, encode_release_batch},
        releases::{Tb1HolderRelease, Tb1ReleaseContext},
        signatures::{RELEASE_CONTEXT, release_message},
    };
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn release_redelivery_preserves_the_first_signature_and_rejects_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let key = ml_dsa_87::generate_key_pair([17; 32]);
        let round = [3; 64];
        let sign = |freeze, entropy| {
            let context = Tb1ReleaseContext { round_ref: &round, qual_root: [8; 64], freeze_id: [freeze; 64] };
            let row = Tb1HolderRelease { context, holder_slot: 1, shares: &[] };
            let message = release_message(&row, 4096).unwrap();
            let signature = ml_dsa_87::sign(&key.signing_key, &message, RELEASE_CONTEXT, [entropy; 32]).unwrap();
            encode_release_batch(&[PublishedRelease { row, signature: &signature }], 1, 4096).unwrap()
        };
        let first = sign(7, 2);
        ReleaseOutbox::open(dir.path()).unwrap().publish_signed_release(&round, 1, &key.verification_key, &first).unwrap();
        let outbox = ReleaseOutbox::open(dir.path()).unwrap();
        let retry = sign(7, 3);
        assert_ne!(first, retry);
        outbox.publish_signed_release(&round, 1, &key.verification_key, &retry).unwrap();
        assert!(outbox.publish_signed_release(&round, 1, &key.verification_key, &sign(9, 4)).is_err());
        assert!(outbox.publish_signed_release(&round, 0, &key.verification_key, &first).is_err());
        assert!(outbox.publish_signed_release(&[4; 64], 1, &key.verification_key, &first).is_err());
        assert_eq!(outbox.read(&round, 1, first.len()).unwrap(), first);
        let mut damaged = first;
        *damaged.last_mut().unwrap() ^= 1;
        std::fs::write(outbox.path(&round, 1), &damaged).unwrap();
        assert!(outbox.publish_signed_release(&round, 1, &key.verification_key, &retry).is_err());
        assert_eq!(outbox.read(&round, 1, retry.len()).unwrap(), damaged);
    }
}
