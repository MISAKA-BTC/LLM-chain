//! The lower seat opens each bounded exchange. A receiver may request a
//! delivery again after restart; custody verifies the original private record.
mod freeze_votes;
mod handover_votes;

use super::{read_configuration, read_key, vss_exchange::TimedStream};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    palw_tb1::rebootstrap::{HolderLease, RecoveryPurpose, RecoveryReceipt},
};
use libcrux_ml_dsa::ml_dsa_87;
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
struct PinnedSettings {
    slot: usize,
    peers: [SocketAddr; 4],
    successor: Hash64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CommonPeers {
    listen: SocketAddr,
    legacy_journal_slot: Option<usize>,
    // Transport hints only. The selected binding authenticates each channel.
    endpoints: std::collections::BTreeMap<Hash64, SocketAddr>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Settings {
    Pinned(PinnedSettings),
    Follow(CommonPeers),
}

fn check_peers(peers: &[SocketAddr; 4]) -> io::Result<()> {
    if peers.iter().enumerate().any(|(i, p)| p.port() == 0 || peers[..i].contains(p)) {
        return Err(io::Error::other("expected four distinct successor endpoints"));
    }
    Ok(())
}

impl CommonPeers {
    fn route(&self, keys: &[[u8; 2592]; 4], local: &[u8]) -> io::Result<Option<(usize, [SocketAddr; 4])>> {
        use kaspa_consensus_core::palw_tb1::common_keys::channel_commitment;
        let Some(slot) = keys.iter().position(|key| key.as_slice() == local) else { return Ok(None) };
        let mut peers = [self.listen; 4];
        for (i, key) in keys.iter().enumerate().filter(|(i, _)| *i != slot) {
            peers[i] = *self.endpoints.get(&channel_commitment(key)).ok_or_else(|| io::Error::other("missing selected TB1 peer endpoint"))?;
        }
        check_peers(&peers)?;
        Ok(Some((slot, peers)))
    }
}

pub(super) struct Exchange {
    settings: Settings,
    root: PathBuf,
    listener: TcpListener,
    current_assignment: Option<Hash64>,
    mining_cursor: Option<Hash64>,
    last_ballot_tip: Option<(Hash64, u64)>,
    ballot: Option<handover_votes::Ballot>,
    vote_exchange: handover_votes::Exchange,
    freeze_exchange: freeze_votes::Exchange,
    short_freeze_policy: Option<Hash64>,
    authenticated_policy: Option<Hash64>,
    written_mining: std::collections::BTreeSet<(Hash64, Hash64)>,
    cursor: usize,
    done: [bool; 120],
    accept_first: bool,
    last_warning: Option<Instant>,
    common_public_cuts: [[[Option<Hash64>; 4]; 3]; 3],
    correction_cuts: [Option<Hash64>; 3],
    consistency_cuts: [[Option<Hash64>; 4]; 3],
    ready_cuts: [[Option<Hash64>; 4]; 3],
    checked_joint: Option<Hash64>,
    last_joint_attempt: Option<(Hash64, Instant)>,
    release_journals: SuccessorReleaseJournals,
    common_journals: misaka_palw_remote::tb1_exposure::successor_dealer::common::release::CommonRoleJournals,
    released: [Option<Hash64>; 3],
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
        if !file.metadata()?.is_file() || file.metadata()?.len() > 65536 || params.genesis.hash != PALW_T12_GENESIS.hash {
            return Err(io::Error::other("invalid testnet-12 successor configuration"));
        }
        let settings: Settings = serde_json::from_reader(file.take(65537))?;
        let listen = match &settings {
            Settings::Pinned(p) if p.slot < 4 => { check_peers(&p.peers)?; p.peers[p.slot] }
            Settings::Follow(p) if p.listen.port() != 0 && p.legacy_journal_slot.is_none_or(|s| s < 4) => {
                if p.legacy_journal_slot.is_none() && root.join("testnet12-successor-custody").try_exists()? {
                    return Err(io::Error::other("existing successor custody needs its original legacy_journal_slot"));
                }
                p.listen
            }
            _ => return Err(io::Error::other("invalid successor listener or pinned seat")),
        };
        let listener = TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        Ok(Some(Self {
            settings,
            root: root.into(),
            listener,
            current_assignment: None,
            mining_cursor: None,
            last_ballot_tip: None,
            ballot: None,
            vote_exchange: Default::default(),
            freeze_exchange: Default::default(),
            authenticated_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze && p.authenticated_handover).map(|p| p.id()),
            short_freeze_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze).map(|p| p.id()),
            written_mining: Default::default(),
            cursor: 0,
            done: [false; 120],
            accept_first: true,
            last_warning: None,
            common_public_cuts: Default::default(),
            correction_cuts: [None; 3],
            consistency_cuts: [[None; 4]; 3],
            ready_cuts: [[None; 4]; 3],
            checked_joint: None,
            last_joint_attempt: None,
            release_journals: SuccessorReleaseJournals::default(),
            common_journals: Default::default(),
            released: [None; 3],
        }))
    }

    fn pinned_slot(&self) -> io::Result<usize> {
        match &self.settings {
            Settings::Pinned(p) => Ok(p.slot),
            Settings::Follow(_) => Err(io::Error::other("legacy successor needs a pinned seat")),
        }
    }

    fn begin_assignment(&mut self, assignment: Hash64) {
        if self.current_assignment == Some(assignment) { return; }
        self.current_assignment = Some(assignment);
        self.last_ballot_tip = None;
        self.ballot = None;
        self.cursor = 0;
        self.done.fill(false);
        self.ready_cuts = [[None; 4]; 3];
        self.released = [None; 3];
        self.checked_joint = None;
        self.last_joint_attempt = None;
        self.common_public_cuts = Default::default();
        self.correction_cuts = [None; 3];
        self.consistency_cuts = [[None; 4]; 3];
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi) {
        if let Err(e) = self.tick(native) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] successor dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
    }

    fn serve_mining_requests(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        let Some((assignment, seat, rounds)) = self.common_journals.next_mining_cohort(self.mining_cursor)
            else { return Ok(()) };
        self.mining_cursor = Some(assignment);
        let directory = self.root.join(format!("common-tb1-{assignment}"));
        let mut result = Ok(());
        for (purpose, round) in [RecoveryPurpose::Exec, RecoveryPurpose::Panel].into_iter().zip(rounds) {
            let mut process = || -> io::Result<Option<(Hash64, Hash64)>> {
                let close = match read_configuration::<Hash64>(&directory.join(format!("release-request-{round}"))) {
                    Ok(close) => close,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(e) => return Err(e),
                };
                if self.written_mining.contains(&(round, close)) { return Ok(None); }
                let key = super::common_mining_signer(&self.root, &directory)?;
                let storage = read_key(&self.root.join("common-87-keys/storage.key"))?;
                let Some((signed_round, signed_close, packet)) = self.common_journals.release(
                    native, &self.root, assignment, purpose, close, seat, &key, &storage, self.short_freeze_policy, self.authenticated_policy,
                    |tip, import, statement, vote| self.freeze_exchange.reserved(tip, import, statement, vote))?
                    else { return Ok(None) };
                if (signed_round, signed_close) != (round, close) {
                    return Err(io::Error::other("original TB1 mining request differs from signed journal"));
                }
                let locator = format!("common-role-release-{round}-{close}-{seat}");
                let name = format!("release-packet-{}", blake2b_simd::blake2b(locator.as_bytes()).to_hex());
                retain_once(&directory, &name, &packet)?;
                Ok(Some((round, close)))
            };
            match process() {
                Ok(Some(done)) => { self.written_mining.insert(done); }
                Ok(None) => (),
                Err(e) => result = result.and(Err(e)),
            }
        }
        result
    }

    fn prepare_handover_vote(
        &self, native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch, seat: usize, key: &ml_dsa_87::MLDSA87KeyPair,
    ) -> io::Result<Option<handover_votes::Ballot>> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::{DOMAIN, OPENING_BYTES};
        let mut first = [0; OPENING_BYTES];
        let opening = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.root.join("initial-successor-schedule.borsh")) {
            Ok(mut f) => {
                let metadata = f.metadata()?;
                if !metadata.is_file() || metadata.len() != OPENING_BYTES as u64 {
                    return Err(io::Error::other("incorrect initial successor schedule size"));
                }
                f.read_exact(&mut first)?;
                Some(first.as_slice())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let Some((statement, opening)) = native.palw_tb1_handover_ballot(tip, epoch.assignment, seat, opening)? else { return Ok(None) };
        let current = || handover_votes::current(native, tip, import_epoch);
        let message = statement.message();
        current()?;
        misaka_palw_remote::tb1_exposure::successor_dealer::common::release::reserve_successor_vote(&self.root, epoch, &statement)?;
        current()?;
        let sig = ml_dsa_87::sign(&key.signing_key, &message, DOMAIN, [0; 32]).map_err(|_| io::Error::other("TB1 handover signing failed"))?;
        ml_dsa_87::verify(&key.verification_key, &message, DOMAIN, &sig).map_err(|_| io::Error::other("invalid TB1 handover signature"))?;
        current()?;
        let mut vote = vec![seat as u8];
        vote.extend_from_slice(sig.as_slice());
        let directory = handover_votes::directory(&self.root, &statement)?;
        retain_once(&directory, &handover_votes::name(&statement, seat), &vote)?;
        Ok(Some(handover_votes::Ballot { directory, statement, opening, own_vote: vote }))
    }

    fn tick(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            return Ok(());
        }
        let tip = native.get_sink();
        let common = self.common_journals.observe(native, &self.root);
        let previous_slot = match &self.settings {
            Settings::Pinned(p) => Some(p.slot),
            Settings::Follow(p) => p.legacy_journal_slot,
        };
        let legacy = previous_slot.map_or(Ok(()), |slot| {
            self.release_journals.observe(native, &self.root, slot, || {
                let seed = read_key(&self.root.join("successor-signing.seed"))?;
                Ok(ml_dsa_65::generate_key_pair(seed).verification_key)
            })
        });
        common.and(legacy)?;
        // Service accepted mining closes even when this node has no seat in the new cohort.
        // A stale request must not interrupt the current epoch's VSS or ROLE work.
        if let Err(e) = self.serve_mining_requests(native) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] original common mining duty: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
        use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
        let Some(source) = native.palw_tb1_role_source(tip)? else { return Ok(()) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let (plan, correction_result, slot, peers) = match &source {
            RoleSource::Common(epoch) => {
                let ready = if epoch.uses_authenticated_policy(self.authenticated_policy)? {
                    epoch.authenticated_at(native, tip)?
                } else {
                    native.is_chain_ancestor_of(epoch.activated_at, native.finality_point()).map_err(io::Error::other)?
                };
                if !ready {
                    return Ok(());
                }
                let key = ml_dsa_87::generate_key_pair(read_key(&self.root.join("common-87-keys/common-signing-87.seed"))?);
                let (slot, peers) = match &self.settings {
                    Settings::Pinned(p) if p.successor == epoch.assignment => (p.slot, p.peers),
                    Settings::Pinned(_) => return Ok(()),
                    Settings::Follow(directory) => match directory.route(&epoch.keys, key.verification_key.as_slice())? {
                        Some(route) => route,
                        None => return Ok(()),
                    },
                };
                self.begin_assignment(epoch.assignment);
                if key.verification_key.as_slice() != epoch.keys[slot].as_slice() {
                    return Err(io::Error::other("operational key differs from selected common duty"));
                }
                let storage = read_key(&self.root.join("common-87-keys/storage.key"))?;
                use misaka_palw_remote::tb1_exposure::successor_dealer::common;
                common::prepare(&self.root, epoch, slot, &storage, head.blue_score, self.short_freeze_policy)?;
                if epoch.uses_authenticated_policy(self.authenticated_policy)? && self.last_ballot_tip != Some((tip, status.epoch)) {
                    self.ballot = None;
                    match self.prepare_handover_vote(native, tip, status.epoch, epoch, slot, &key) {
                        Ok(ballot) => {
                            self.last_ballot_tip = Some((tip, status.epoch));
                            self.ballot = ballot;
                        }
                        Err(e) => {
                            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                                kaspa_core::warn!("[palw-tb1-holder] successor authorization: {e}");
                                self.last_warning = Some(Instant::now());
                            }
                        }
                    }
                }
                let result = self.prepare_common_public_phases(native, tip, &head, epoch, slot, &key, &storage);
                let directory = common::directory(&self.root, epoch);
                let purpose = RecoveryPurpose::Role;
                let index = purpose.ordinal() as usize;
                let schedule = &epoch.plan.rounds[index];
                let round = epoch.round_ref(purpose);
                if (schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&head.daa_score)
                    && let Some((freeze, _)) = native.palw_tb1_open_role_freeze(tip, round)?
                    && self.released[index] != Some(freeze.block)
                    && let Some((round, close, packet)) = self.common_journals.release(
                        native, &self.root, epoch.assignment, purpose, freeze.block, slot, &key, &storage, self.short_freeze_policy, self.authenticated_policy,
                    |tip, import, statement, vote| self.freeze_exchange.reserved(tip, import, statement, vote))?
                {
                    let locator = format!("common-role-release-{round}-{close}-{slot}");
                    let name = format!("release-packet-{}", blake2b_simd::blake2b(locator.as_bytes()).to_hex());
                    retain_once(&directory, &name, &packet)?;
                    self.released[index] = Some(close);
                }
                (&epoch.plan, result, slot, peers)
            }
            RoleSource::Legacy(receipt) => {
                let Settings::Pinned(p) = &self.settings else { return Ok(()) };
                let (slot, peers) = (p.slot, p.peers);
                if receipt.statement.successor != p.successor
                    || !native.is_chain_ancestor_of(receipt.block,native.finality_point()).map_err(io::Error::other)? {
                    return Ok(());
                }
                self.begin_assignment(receipt.statement.successor);
                let result = self.prepare_corrections(native, tip, head.blue_score, receipt)
                    .and(self.prepare_holder_phase(native, tip, head.blue_score, receipt))
                    .and(self.restore_joint_if_due(native, tip, &head, receipt));
                self.release_if_requested(native, receipt, head.daa_score)?;
                (&receipt.plan,result, slot, peers)
            }
        };
        let eligible = |p: usize| head.blue_score < plan.rounds[p].vss_and_freeze_blue[0]
            && head.daa_score < plan.rounds[p].release_from_daa;
        let current = || handover_votes::current(native, tip, status.epoch);
        let mut result = correction_result;
        if let RoleSource::Common(epoch) = &source {
            let freeze = self.freeze_exchange.poll(&self.root, (tip,status.epoch), epoch.assignment, slot, &peers, &epoch.keys, &current);
            result = result.and(freeze);
            if let Some(ballot) = &self.ballot && self.last_ballot_tip == Some((tip,status.epoch)) {
                result = result.and(self.vote_exchange.poll(ballot, slot, &peers, &epoch.keys, &current));
            }
        }
        let vss_open = (0..3).any(eligible);
        if !vss_open && !matches!(&source, RoleSource::Common(epoch) if epoch.capacity_policy.is_some() && epoch.capacity_policy == self.short_freeze_policy) {
            return result;
        }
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
            let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], timeout)?, timeout)?;
            stream.write_all(&h)?;
            (stream, h, Some(i))
        } else {
            return result;
        };
        if index.is_none() && let RoleSource::Common(epoch) = &source {
            if &header == freeze_votes::TAG {
                return result.and(self.freeze_exchange.receive(&mut stream, &self.root, (tip,status.epoch), epoch.assignment, slot,
                    &epoch.keys, current));
            }
            if &header == handover_votes::TAG {
                let ballot = self.ballot.as_ref().filter(|_| self.last_ballot_tip == Some((tip,status.epoch)))
                    .ok_or_else(|| io::Error::other("no current predecessor ballot"))?;
                return result.and(handover_votes::handle_body(&mut stream, ballot, slot, &epoch.keys, current));
            }
        }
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
        let purpose=RecoveryPurpose::ORDERED[p];
        match &source {
            RoleSource::Legacy(receipt) => self.transfer(receipt,purpose,phase.checked_sub(1),sender,r,&mut stream)?,
            RoleSource::Common(epoch) => {
                let public = |seat| self.common_channel(native, epoch, purpose, seat);
                let local = ml_dsa_87::generate_key_pair(read_key(&self.root.join(format!("common-87-keys/common-channel-{}-87.seed", purpose.name())))?);
                misaka_palw_remote::tb1_exposure::successor_dealer::common::transfer(&self.root,epoch,purpose,
                    phase.checked_sub(1),sender,r,slot,[public(sender)?,public(r)?],&local,
                    &read_key(&self.root.join("common-87-keys/storage.key"))?,&mut stream)?;
            }
        }
        if let Some(i) = index {
            self.done[i] = true;
        }
        result
    }

    fn common_channel(&self, native: &dyn ConsensusApi,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        purpose: RecoveryPurpose, seat: usize) -> io::Result<ml_dsa_87::MLDSA87VerificationKey> {
        use kaspa_consensus_core::{palw_tb1::common_keys::{CommonDutyKeyBinding, channel_commitment},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
        let commitment = epoch.channels[seat][purpose.ordinal() as usize];
        let cache = format!("channel-{commitment}.pub");
        let read = |name: &str| -> io::Result<Option<[u8; 2592]>> {
            match read_configuration(&self.root.join(name)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        };
        if let Some(key) = read(&cache)? {
            if channel_commitment(&key) != commitment {
                return Err(io::Error::other("stored TB1 channel opening differs from commitment"));
            }
            return Ok(ml_dsa_87::MLDSA87VerificationKey::new(key));
        }
        // Existing pinned directories can supply an opening even after pruning.
        if matches!(&self.settings, Settings::Pinned(_))
            && let Some(key) = read(&format!("common-channel-{seat}-{}-87.pub", purpose.name()))?
            && channel_commitment(&key) == commitment {
            return Ok(ml_dsa_87::MLDSA87VerificationKey::new(key));
        }
        let block = native.get_block(epoch.key_blocks[seat]).map_err(io::Error::other)?;
        if block.hash() != epoch.key_blocks[seat] {
            return Err(io::Error::other("missing selected TB1 key block"));
        }
        let key = block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
            .find_map(|tx| CommonDutyKeyBinding::open_selected_channel(&tx.payload, epoch.assignment, seat as u8, purpose, commitment))
            .ok_or_else(|| io::Error::other("selected TB1 channel opening unavailable"))?;
        retain_once(&self.root, &cache, &key)?;
        Ok(ml_dsa_87::MLDSA87VerificationKey::new(key))
    }

    fn prepare_common_public_phases(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, head: &kaspa_consensus_core::header::Header,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch, slot: usize,
        key: &ml_dsa_87::MLDSA87KeyPair, storage: &[u8;32],
    ) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::ready_carrier::COMMON_READY_CONTEXT;
        use misaka_palw_remote::tb1_exposure::successor_dealer::common;
        let dir = common::directory(&self.root,epoch);
        let mut error = None;
        for (i,purpose) in RecoveryPurpose::ORDERED.into_iter().enumerate() {
            let scores = epoch.plan.rounds[i].vss_and_freeze_blue;
            if let Some(phase) = scores[..4].windows(2).position(|w| (w[0]..w[1]).contains(&head.blue_score)) {
                for dealer in 0..4 {
                    let prior = &mut self.common_public_cuts[i][phase][dealer];
                    if prior.is_some_and(|point| native.is_chain_ancestor_of(point, tip).unwrap_or(false)) { continue; }
                    match common::correction::prepare_packets(native,tip,head.blue_score,&self.root,epoch,purpose,dealer,slot,key,storage) {
                        Ok(()) => *prior = Some(tip),
                        Err(e) => { error.get_or_insert(e); }
                    }
                }
                continue;
            }
            if !(scores[3]..scores[4]).contains(&head.blue_score) { continue; }
            let round = epoch.round_ref(purpose);
            for dealer in 0..4 {
                if let Some(done) = self.ready_cuts[i][dealer]
                    && native.is_chain_ancestor_of(done,tip).map_err(io::Error::other)? { continue; }
                let message = match common::retained_ready(native,tip,&self.root,epoch,purpose,dealer,slot,storage) {
                    Ok(Some(ready)) => ready,
                    Ok(None) => continue,
                    Err(e) => {error.get_or_insert(e); continue;}
                };
                if native.get_sink()!=tip { return Ok(()); }
                let id = format!("{round}-{dealer}-{slot}");
                let signature = ml_dsa_87::sign(&key.signing_key,&message,COMMON_READY_CONTEXT,[0;32])
                    .map_err(|_| io::Error::other("common duty Ready signing failed"))?;
                ml_dsa_87::verify(&key.verification_key,&message,COMMON_READY_CONTEXT,&signature)
                    .map_err(|_| io::Error::other("common duty Ready signature mismatch"))?;
                retain_once(&dir,&format!("ready-packet-{id}"),&[message.as_slice(),signature.as_slice()].concat())?;
                self.ready_cuts[i][dealer]=Some(tip);
            }
        }
        error.map_or(Ok(()),Err)
    }

    fn release_if_requested(&mut self, native: &dyn ConsensusApi, receipt: &RecoveryReceipt, daa: u64) -> io::Result<()> {
        use misaka_palw_remote::tb1_exposure::successor_dealer::sign_successor_release;
        for (i, purpose) in RecoveryPurpose::ORDERED.into_iter().enumerate() {
            let round = receipt.round_ref(purpose);
            let schedule = &receipt.plan.rounds[i];
            if !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&daa) { continue; }
            let directory = self.root.join("testnet12-successor-custody");
            let request = directory.join(format!("release-request-{round}"));
            let close: Hash64 = if matches!(purpose, RecoveryPurpose::Role) {
                let Some((freeze, _)) = native.palw_tb1_open_role_freeze(native.get_sink(), round)? else { continue };
                freeze.block
            } else {
                match read_configuration(&request) {
                    Ok(close) => close,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                }
            };
            if self.released[i] == Some(close) { continue; }
            let (slot, storage) = super::successor_seat(&self.root, receipt)?;
            if slot != self.pinned_slot()? { return Err(io::Error::other("successor release slot differs")); }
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
        if holder != self.pinned_slot()? {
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
        let dealer = self.pinned_slot()?;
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
                    self.pinned_slot()?,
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
        if self.pinned_slot()? == sender {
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

pub(super) use misaka_palw_remote::tb1_exposure::successor_dealer::common::retain_once;

#[cfg(test)]
mod common_peer_tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::common_keys::channel_commitment;

    #[test]
    fn selected_key_follows_seat_rotation_and_new_peer() {
        let keys = [[1; 2592], [2; 2592], [3; 2592], [4; 2592], [5; 2592]];
        let addresses = [9101, 9102, 9103, 9104, 9105].map(|port| SocketAddr::from(([127, 0, 0, 1], port)));
        let peers = CommonPeers {
            listen: addresses[0],
            legacy_journal_slot: None,
            endpoints: keys.iter().zip(addresses).skip(1).map(|(key, addr)| (channel_commitment(key), addr)).collect(),
        };
        let mut epoch = [keys[3], keys[0], keys[4], keys[1]];
        assert_eq!(peers.route(&epoch, &keys[0]).unwrap(), Some((1, [addresses[3], addresses[0], addresses[4], addresses[1]])));
        epoch[0] = [9; 2592];
        assert!(peers.route(&epoch, &keys[0]).is_err());
        assert!(peers.route(&epoch, &keys[2]).unwrap().is_none());
    }
}
