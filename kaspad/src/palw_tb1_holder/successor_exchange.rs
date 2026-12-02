//! The lower seat opens each bounded exchange. A receiver may request a
//! delivery again after restart; custody verifies the original private record.
use super::{read_configuration, read_key, vss_exchange::TimedStream};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    palw_tb1::rebootstrap::{HolderLease, RecoveryPurpose, RecoveryReceipt},
};
use libcrux_ml_dsa::ml_dsa_65::{self, MLDSA65VerificationKey};
use misaka_palw_remote::tb1_exposure::successor_dealer::{DealerChannel, SuccessorReleaseJournals};
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    slot: usize,
    peers: [SocketAddr; 4],
    successor: Hash64,
}

pub(super) struct Exchange {
    settings: Settings,
    root: PathBuf,
    listener: TcpListener,
    cursor: usize,
    done: [bool; 120],
    accept_first: bool,
    last_warning: Option<Instant>,
    correction_cuts: [Option<Hash64>; 3],
    consistency_cuts: [[Option<Hash64>; 4]; 3],
    ready_cuts: [[Option<Hash64>; 4]; 3],
    checked_joint: Option<Hash64>,
    last_joint_attempt: Option<(Hash64, Instant)>,
    release_journals: SuccessorReleaseJournals,
    released: [Option<Hash64>; 2],
}

impl Exchange {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("successor-peers.json"))
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() || file.metadata()?.len() > 4096 || params.genesis.hash != PALW_T12_GENESIS.hash {
            return Err(io::Error::other("invalid testnet-12 successor configuration"));
        }
        let settings: Settings = serde_json::from_reader(file.take(4097))?;
        if settings.slot >= 4 || settings.peers.iter().enumerate().any(|(i, p)| p.port() == 0 || settings.peers[..i].contains(p)) {
            return Err(io::Error::other("expected four distinct successor endpoints"));
        }
        let listener = TcpListener::bind(settings.peers[settings.slot])?;
        listener.set_nonblocking(true)?;
        Ok(Some(Self {
            settings,
            root: root.into(),
            listener,
            cursor: 0,
            done: [false; 120],
            accept_first: true,
            last_warning: None,
            correction_cuts: [None; 3],
            consistency_cuts: [[None; 4]; 3],
            ready_cuts: [[None; 4]; 3],
            checked_joint: None,
            last_joint_attempt: None,
            release_journals: SuccessorReleaseJournals::default(),
            released: [None, None],
        }))
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi) {
        if let Err(e) = self.tick(native) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] successor dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
    }

    fn tick(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            return Ok(());
        }
        let tip = native.get_sink();
        self.release_journals.observe(native, &self.root, self.settings.slot, || {
            let seed = read_key(&self.root.join("successor-signing.seed"))?;
            Ok(ml_dsa_65::generate_key_pair(seed).verification_key)
        })?;
        let Some(receipt) = native.palw_tb1_initial_recovery(tip)? else { return Ok(()) };
        if receipt.statement.successor != self.settings.successor
            || !native.is_chain_ancestor_of(receipt.block, native.finality_point()).map_err(io::Error::other)?
        {
            return Ok(());
        }
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let correction_result = self.prepare_corrections(native, tip, head.blue_score, &receipt).and(self.prepare_holder_phase(
            native,
            tip,
            head.blue_score,
            &receipt,
        ));
        let correction_result = correction_result.and(self.restore_joint_if_due(native, tip, &head, &receipt));
        let eligible = |p: usize| {
            head.blue_score < receipt.plan.rounds[p].vss_and_freeze_blue[0] && head.daa_score < receipt.plan.rounds[p].release_from_daa
        };
        if !(0..3).any(eligible) {
            correction_result?;
            return self.release_if_requested(native, &receipt, head.daa_score);
        }
        self.release_if_requested(native, &receipt, head.daa_score)?;
        let slot = self.settings.slot;
        // First try all dealer routes, then the same directed pairs for each of four dealers.
        let total = self.done.len();
        let next = (0..total).map(|n| (self.cursor + n) % total).find(|&i| i % 4 > slot && !self.done[i] && eligible((i % 24) / 8));
        let incoming = if self.accept_first || next.is_none() {
            match self.listener.accept() {
                Ok((s, _)) => Some(s),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        self.accept_first = !self.accept_first;
        let timeout = Duration::from_secs(2);
        let (mut stream, header, index) = if let Some(socket) = incoming {
            let mut stream = TimedStream::new(socket, timeout)?;
            let mut h = [0u8; 4];
            stream.read_exact(&mut h)?;
            (stream, h, None)
        } else if let Some(i) = next {
            self.cursor = (i + 1) % total;
            let peer = i % 4;
            let (sender, recipient) = if i % 8 < 4 { (slot, peer) } else { (peer, slot) };
            let h = [((i % 24) / 8) as u8, sender as u8, recipient as u8, (i / 24) as u8];
            let mut stream = TimedStream::new(TcpStream::connect_timeout(&self.settings.peers[peer], timeout)?, timeout)?;
            stream.write_all(&h)?;
            (stream, h, Some(i))
        } else {
            return correction_result;
        };
        let [p, sender, r, phase] = header.map(usize::from);

        if phase > 4
            || p >= 3
            || sender >= 4
            || r >= 4
            || sender == r
            || (sender != slot && r != slot)
            || (index.is_none() && sender.min(r) >= slot)
            || !eligible(p)
        {
            return Err(io::Error::other("invalid or closed successor dealer route"));
        }
        let (current, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable
            || current.active.is_some()
            || current.utxos_started
            || current.utxos_imported
            || current.epoch != status.epoch
            || native.get_sink() != tip
        {
            return Ok(());
        }
        self.transfer(&receipt, RecoveryPurpose::ORDERED[p], phase.checked_sub(1), sender, r, &mut stream)?;
        if let Some(i) = index {
            self.done[i] = true;
        }
        correction_result
    }

    fn release_if_requested(&mut self, native: &dyn ConsensusApi, receipt: &RecoveryReceipt, daa: u64) -> io::Result<()> {
        use misaka_palw_remote::tb1_exposure::successor_dealer::sign_successor_release;
        for (i, purpose) in [RecoveryPurpose::Exec, RecoveryPurpose::Panel].into_iter().enumerate() {
            let round = receipt.round_ref(purpose);
            let schedule = &receipt.plan.rounds[i];
            if !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&daa) { continue; }
            let directory = self.root.join("testnet12-successor-custody");
            let request = directory.join(format!("release-request-{round}"));
            let close: Hash64 = match read_configuration(&request) {
                Ok(close) => close,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if self.released[i] == Some(close) { continue; }
            let (slot, storage) = super::successor_seat(&self.root, receipt)?;
            if slot != self.settings.slot { return Err(io::Error::other("successor release slot differs")); }
            let journal = self.release_journals.for_release(receipt, purpose, slot)?;
            let key = ml_dsa_65::generate_key_pair(read_key(&self.root.join("successor-signing.seed"))?);
            let packet = sign_successor_release(native, &self.root, receipt, purpose, close, slot, &storage, &key, journal)?;
            retain_once(&directory, &format!("release-packet-{round}-{close}-{slot}"), &packet)?;
            self.released[i] = Some(close);
        }
        Ok(())
    }

    fn restore_joint_if_due(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, head: &kaspa_consensus_core::header::Header, receipt: &RecoveryReceipt,
    ) -> io::Result<()> {
        let [exec, panel, _] = &receipt.plan.rounds;
        if head.blue_score <= exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
            || head.daa_score >= exec.deadline_exclusive_daa.max(panel.deadline_exclusive_daa)
        {
            return Ok(());
        }
        if let Some(checked) = self.checked_joint {
            if native.is_chain_ancestor_of(checked, tip).map_err(io::Error::other)? { return Ok(()); }
            self.checked_joint = None;
        }
        let Some(joint) = native.palw_tb1_joint_ready(tip)? else { return Ok(()) };
        if self.last_joint_attempt.is_some_and(|(block, t)| block == joint.block && t.elapsed() < Duration::from_secs(30)) {
            return Ok(());
        }
        self.last_joint_attempt = Some((joint.block, Instant::now()));
        let (holder, storage) = super::successor_seat(&self.root, receipt)?;
        if holder != self.settings.slot {
            return Err(io::Error::other("successor exchange slot differs from the custody signer"));
        }
        misaka_palw_remote::tb1_exposure::successor_dealer::restore_joint_custody(native, &self.root, receipt, &joint, holder, &storage)?;
        if native.get_sink() == tip {
            self.checked_joint = Some(joint.block);
        }
        Ok(())
    }

    fn prepare_corrections(&mut self, native: &dyn ConsensusApi, tip: Hash64, blue: u64, receipt: &RecoveryReceipt) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::vss_public::successor_complaint_cut;
        let dealer = self.settings.slot;
        for purpose in RecoveryPurpose::ORDERED {
            let i = purpose.ordinal() as usize;
            let scores = receipt.plan.rounds[i].vss_and_freeze_blue;
            if blue < scores[1] || blue >= scores[2] {
                continue;
            }
            if let Some(cut) = self.correction_cuts[i]
                && native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other)?
            {
                continue;
            }
            let complaints = successor_complaint_cut(native, tip, purpose, dealer, scores[2] - scores[0])?;
            let bodies = misaka_palw_remote::tb1_exposure::successor_dealer::correction_messages(
                &self.root,
                receipt,
                purpose,
                dealer,
                &read_key(&self.root.join("storage.key"))?,
                &complaints,
            )?;
            if native.get_sink() != tip {
                return Ok(());
            }
            if !bodies.is_empty() {
                let digests: Vec<_> = bodies.iter().map(|body| blake2b_simd::blake2b(body).as_bytes().to_vec()).collect();
                self.store_draft(&format!("reveals-{}-{}-{dealer}", complaints.round(), complaints.cut()), &digests)?;
            }
            self.correction_cuts[i] = Some(complaints.cut());
        }
        Ok(())
    }

    fn store_draft(&self, name: &str, bodies: &[Vec<u8>]) -> io::Result<()> {
        retain_once(&self.root.join("testnet12-successor-custody"), &draft_filename(name), &borsh::to_vec(bodies)?)
    }

    fn prepare_holder_phase(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        blue: u64,
        receipt: &RecoveryReceipt,
    ) -> io::Result<()> {
        let mut phase_result = Ok(());
        for purpose in RecoveryPurpose::ORDERED {
            let i = purpose.ordinal() as usize;
            let scores = receipt.plan.rounds[i].vss_and_freeze_blue;
            let ready = blue >= scores[3];
            let boundary = if ready { 4 } else { 3 };
            if blue < scores[2] || blue >= scores[boundary] {
                continue;
            }
            use misaka_palw_remote::tb1_exposure::successor_dealer::{consistency_message, retained_ready_message};
            let prepare = if ready { retained_ready_message } else { consistency_message };
            let storage = read_key(&self.root.join("storage.key"))?;
            for dealer in 0..receipt.holders.len() {
                let prior = if ready { self.ready_cuts[i][dealer] } else { self.consistency_cuts[i][dealer] };
                if let Some(cut) = prior
                    && native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other)?
                {
                    continue;
                }
                let result = prepare(
                    native,
                    tip,
                    &self.root,
                    receipt,
                    purpose,
                    dealer,
                    self.settings.slot,
                    &storage,
                    scores[boundary] - scores[0],
                );
                let (cut, body) = match result {
                    Ok(value) => value,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    // Each dealer has its own VSS transcript. Keep an invalid
                    // opening pending while checking the other dealers at this cut.
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                        if phase_result.is_ok() {
                            phase_result = Err(io::Error::new(e.kind(), format!("{} dealer {dealer}: {e}", purpose.name())));
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if native.get_sink() != tip {
                    return phase_result;
                }
                if let Some(body) = body {
                    let phase = if ready { "ready" } else { "consistent" };
                    self.store_draft(&format!("{phase}-{}-{cut}-{dealer}", receipt.round_ref(purpose)), &[body])?;
                }
                if ready {
                    self.ready_cuts[i][dealer] = Some(cut);
                } else {
                    self.consistency_cuts[i][dealer] = Some(cut);
                }
            }
        }
        phase_result
    }

    fn transfer(
        &self,
        receipt: &RecoveryReceipt,
        purpose: RecoveryPurpose,
        cross_dealer: Option<usize>,
        sender: usize,
        r: usize,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        let lease = |s| read_configuration::<HolderLease>(&self.root.join(format!("lease-{s}.borsh")));
        let public = |s| -> io::Result<MLDSA65VerificationKey> {
            let bytes: [u8; 1952] = read_configuration(&self.root.join(format!("channel-{s}-{}.pub", purpose.name())))?;
            Ok(MLDSA65VerificationKey::new(bytes))
        };
        let (dl, rl) = (lease(sender)?, lease(r)?);
        let link = DealerChannel::open(receipt, purpose, cross_dealer, (sender, &dl, public(sender)?), (r, &rl, public(r)?))?;
        let key = ml_dsa_65::generate_key_pair(read_key(&self.root.join(format!("channel-{}.seed", purpose.name())))?);
        let storage = read_key(&self.root.join("storage.key"))?;
        if self.settings.slot == sender {
            link.send(stream, &key, &self.root, &storage)
        } else {
            link.receive(stream, &key, &self.root, &storage)
        }
    }
}

// A round and cut each occupy 128 hex characters. Keep both in the lookup
// digest so the stored filename fits a single filesystem component.
pub(super) fn draft_filename(name: &str) -> String {
    format!("unsigned-{}.borsh", blake2b_simd::blake2b(name.as_bytes()).to_hex())
}

/// Sync the record and directory before returning, including on identical retries.
pub(super) fn retain_once(directory: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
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
