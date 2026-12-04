//! The lower seat opens each bounded exchange. A receiver may request a
//! delivery again after restart; custody verifies the original private record.
mod freeze_votes;
mod funding;
mod schedule;
mod release_packets;
mod handover_votes;

use super::{read_configuration, read_key, vss_exchange::TimedStream};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    palw_tb1::{common_role::handover::authorization::OPENING_BYTES, rebootstrap::RecoveryPurpose},
};
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_65;
use misaka_palw_remote::tb1_exposure::successor_dealer::SuccessorReleaseJournals;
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

#[derive(Clone, Copy)]
struct AssignmentStart {
    assignment: Hash64,
    tip: Hash64,
    import_epoch: u64,
    observed: Instant,
}

/// Continuity of the first successful transfer on each directed route for one purpose.
#[derive(Default, Clone, Copy)]
struct TransferHistory {
    last_tip: Option<Hash64>,
    interrupted: bool,
}

impl TransferHistory {
    fn record(&mut self, start: AssignmentStart, tip: Hash64, import_epoch: u64,
        on_chain: impl FnOnce(Hash64, Hash64) -> bool) {
        let previous = self.last_tip.unwrap_or(start.tip);
        self.interrupted |= import_epoch != start.import_epoch || (previous != tip && !on_chain(previous, tip));
        self.last_tip = Some(tip);
    }
}

pub(super) struct Exchange {
    settings: Settings,
    fees: Option<funding::Fees>,
    schedule: schedule::Worker,
    root: PathBuf,
    listener: TcpListener,
    current_assignment: Option<AssignmentStart>,
    selected_seat: Option<usize>,
    batch_cursor: [Option<Hash64>; 3],
    mining_cursor: Option<Hash64>,
    last_ballot_tip: Option<(Hash64, u64)>,
    ballot: Option<handover_votes::Ballot>,
    vote_exchange: handover_votes::Exchange,
    freeze_exchange: freeze_votes::Exchange,
    release_exchange: release_packets::Exchange,
    network: Hash64,
    short_freeze_policy: Option<Hash64>,
    authenticated_policy: Option<Hash64>,
    written_mining: std::collections::BTreeSet<(Hash64, Hash64)>,
    cursor: usize,
    done: [bool; 120],
    transfer_history: [TransferHistory; 3],
    accept_first: bool,
    last_warning: Option<Instant>,
    common_public_cuts: [[[Option<Hash64>; 4]; 3]; 3],
    ready_cuts: [[Option<Hash64>; 4]; 3],
    release_journals: SuccessorReleaseJournals,
    common_journals: misaka_palw_remote::tb1_exposure::successor_dealer::common::release::CommonRoleJournals,
    released: [Option<Hash64>; 3],
}

fn local_route_index(seat: usize, purpose: usize, sender: usize, recipient: usize, phase: usize) -> usize {
    let peer = if sender == seat { recipient } else { sender };
    phase * 24 + purpose * 8 + usize::from(sender > recipient) * 4 + peer
}

/// Only the first common generation needs the preimage committed at recovery.
/// Later schedules are derived from the selected predecessor handover receipt.
fn initial_handover_opening(root: &Path, generation: u64) -> io::Result<Option<[u8; OPENING_BYTES]>> {
    if generation != 1 {
        return Ok(None);
    }
    handover_votes::read_record(&root.join("initial-successor-schedule.borsh"))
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
        let mainnet = params.mainnet_paid_tb1_profile().is_some();
        let devnet = params.is_paid_devnet();
        if !file.metadata()?.is_file() || file.metadata()?.len() > 65536 || (!mainnet && !devnet && params.genesis.hash != PALW_T12_GENESIS.hash) {
            return Err(io::Error::other("invalid public TB1 successor configuration"));
        }
        let settings: Settings = serde_json::from_reader(file.take(65537))?;
        if devnet && !matches!(&settings, Settings::Follow(p) if p.legacy_journal_slot.is_none()
            && p.listen.ip().is_loopback() && p.endpoints.values().all(|a| a.ip().is_loopback() && a.port() != 0)) {
            return Err(io::Error::other("paid Devnet custody requires common duties and loopback peers"));
        }
        let listen = match &settings {
            Settings::Pinned(p) if !mainnet && p.slot < 4 => { check_peers(&p.peers)?; p.peers[p.slot] }
            Settings::Follow(p) if p.listen.port() != 0 && p.legacy_journal_slot.is_none_or(|s| !mainnet && s < 4) => {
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
            schedule: schedule::Worker::new(params.palw_winner_schedule_policy()),
            fees: funding::Fees::open(root, params.genesis.hash)?,
            root: root.into(),
            listener,
            current_assignment: None,
            selected_seat: None,
            batch_cursor: [None; 3],
            mining_cursor: None,
            last_ballot_tip: None,
            ballot: None,
            vote_exchange: Default::default(),
            freeze_exchange: Default::default(),
            release_exchange: Default::default(),
            network: params.genesis.hash,
            authenticated_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze && p.authenticated_handover).map(|p| p.id()),
            short_freeze_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze).map(|p| p.id()),
            written_mining: Default::default(),
            cursor: 0,
            done: [false; 120],
            transfer_history: Default::default(),
            accept_first: true,
            last_warning: None,
            common_public_cuts: Default::default(),
            ready_cuts: [[None; 4]; 3],
            release_journals: SuccessorReleaseJournals::default(),
            common_journals: Default::default(),
            released: [None; 3],
        }))
    }

    fn begin_assignment(&mut self, assignment: Hash64, tip: Hash64, import_epoch: u64) {
        if self.current_assignment.is_some_and(|start| start.assignment == assignment) { return; }
        self.current_assignment = Some(AssignmentStart { assignment, tip, import_epoch, observed: Instant::now() });
        self.last_ballot_tip = None;
        self.ballot = None;
        self.cursor = 0;
        self.done.fill(false);
        self.transfer_history = Default::default();
        self.ready_cuts = [[None; 4]; 3];
        self.released = [None; 3];
        self.batch_cursor = [None; 3];
        self.common_public_cuts = Default::default();
    }

    pub(super) fn has_funding(&self) -> bool { self.fees.is_some() }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi) {
        if let Err(e) = self.tick(native) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] successor dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
    }

    /// The preparation fixes the exact close blue score. A skipped score has no close.
    /// The journal independently verifies the funded duty, qualification and release gate.
    fn scheduled_mining_close(native: &dyn ConsensusApi, assignment: Hash64, purpose: RecoveryPurpose) -> io::Result<Option<Hash64>> {
        use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
        let tip = native.get_sink();
        let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
        if epoch.assignment != assignment { return Ok(None); }
        let plan = &epoch.plan.rounds[purpose.ordinal() as usize];
        let mut head = native.get_header(tip).map_err(io::Error::other)?;
        if head.hash != tip || !(plan.release_from_daa..plan.deadline_exclusive_daa).contains(&head.daa_score) { return Ok(None); }
        let target = plan.vss_and_freeze_blue[5];
        while head.blue_score > target {
            let parent = native.get_ghostdag_data(head.hash).map_err(io::Error::other)?.selected_parent;
            let prior = native.get_header(parent).map_err(io::Error::other)?;
            if prior.hash != parent || prior.blue_score >= head.blue_score {return Err(io::Error::other("invalid TB1 close ancestry"));}
            head = prior;
        }
        Ok((head.blue_score == target && native.get_sink() == tip).then_some(head.hash))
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
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        let Some(close) = Self::scheduled_mining_close(native,assignment,purpose)? else {return Ok(None)};
                        close
                    }
                    Err(e) => return Err(e),
                };
                if self.written_mining.contains(&(round, close)) { return Ok(None); }
                let key = super::common_mining_signer(&self.root, &directory)?;
                let storage = read_key(&self.root.join("common-87-keys/storage.key"))?;
                let Some((signed_round, signed_close, packet)) = self.common_journals.release(
                    native, &self.root, assignment, purpose, close, seat, &key, &storage, self.network, self.short_freeze_policy, self.authenticated_policy,
                    |tip, import, statement, vote| self.freeze_exchange.reserved(tip, import, statement, vote))?
                    else { return Ok(None) };
                if (signed_round, signed_close) != (round, close) {
                    return Err(io::Error::other("original TB1 mining request differs from signed journal"));
                }
                let name = release_packets::name(round, close, seat);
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
        use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::DOMAIN;
        let first = initial_handover_opening(&self.root, epoch.epoch_number)?;
        let Some((statement, opening)) = native.palw_tb1_handover_ballot(
            tip, epoch.assignment, seat, first.as_ref().map(|bytes| bytes.as_slice()),
        )? else { return Ok(None) };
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
        let mut incoming = None;
        if self.schedule.enabled() {
            if let Err(e) = self.schedule.poll(native, tip, status.epoch, &self.root, &self.settings) {
                if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-tb1] SCHEDULE round: {e}");
                    self.last_warning = Some(Instant::now());
                }
            }
            match self.listener.accept() {
                Ok((socket, _)) => {
                    let mut stream = TimedStream::new(socket, Duration::from_secs(2))?;
                    let mut header = [0; 4];
                    stream.read_exact(&mut header)?;
                    if &header == schedule::TAG {
                        return self.schedule.receive(native, tip, status.epoch, &self.root, &mut stream);
                    }
                    incoming = Some((stream, header));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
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
        let Some(RoleSource::Common(ref epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(()) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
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
        if key.verification_key.as_slice() != epoch.keys[slot].as_slice() {
            return Err(io::Error::other("operational key differs from selected common duty"));
        }
        self.begin_assignment(epoch.assignment, tip, status.epoch);
        self.selected_seat = Some(slot);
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
                native, &self.root, epoch.assignment, purpose, freeze.block, slot, &key, &storage, self.network, self.short_freeze_policy, self.authenticated_policy,
            |tip, import, statement, vote| self.freeze_exchange.reserved(tip, import, statement, vote))?
        {
            let name = release_packets::name(round, close, slot);
            retain_once(&directory, &name, &packet)?;
            self.released[index] = Some(close);
        }
        let eligible = |p: usize| head.blue_score < epoch.plan.rounds[p].vss_and_freeze_blue[0]
            && head.daa_score < epoch.plan.rounds[p].release_from_daa;
        let current = || handover_votes::current(native, tip, status.epoch);
        let freeze = self.freeze_exchange.poll(&self.root, (tip,status.epoch), epoch.assignment, slot, &peers, &epoch.keys, &current);
        let mut result = result.and(freeze);
        if let Some(ballot) = &self.ballot && self.last_ballot_tip == Some((tip,status.epoch)) {
            result = result.and(self.vote_exchange.poll(ballot, slot, &peers, &epoch.keys, &current));
        }
        if epoch.capacity_policy.is_some() && epoch.capacity_policy == self.short_freeze_policy {
            result = result.and(self.release_exchange.poll(&self.root, native, (tip,status.epoch), epoch, slot, &peers));
        }
        let vss_open = (0..3).any(eligible);
        if !vss_open && !(epoch.capacity_policy.is_some() && epoch.capacity_policy == self.short_freeze_policy) {
            return result;
        }
        // First try all dealer routes, then the same directed pairs for each of four dealers.
        let total = self.done.len();
        let next = (0..total).map(|n| (self.cursor + n) % total).find(|&i| i % 4 > slot && !self.done[i] && eligible((i % 24) / 8));
        let socket = if incoming.is_none() && (self.accept_first || next.is_none()) {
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
        let (mut stream, header, index) = if let Some((stream,h)) = incoming {
            (stream,h,None)
        } else if let Some(socket) = socket {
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
        if index.is_none() {
            if &header == release_packets::TAG {
                return result.and(release_packets::receive(&mut stream,&self.root,native,(tip,status.epoch),epoch,slot));
            }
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
        let purpose = RecoveryPurpose::ORDERED[p];
        let keys = [self.common_channel(native, epoch, purpose, sender)?, self.common_channel(native, epoch, purpose, r)?];
        let local = ml_dsa_87::generate_key_pair(read_key(&self.root.join(format!("common-87-keys/common-channel-{}-87.seed", purpose.name())))?);
        // Resolving a cold channel key may read its block and fsync its opening.
        // Recheck the tip that supplied both deadlines immediately before the private exchange.
        if let Err(e) = current() {
            return if e.kind() == io::ErrorKind::WouldBlock { result } else { Err(e) };
        }
        misaka_palw_remote::tb1_exposure::successor_dealer::common::transfer(
            &self.root, epoch, purpose, phase.checked_sub(1), sender, r, slot, keys, &local, &storage, &mut stream,
        )?;
        // Both endpoints observe the same directed transfer. Incoming peers
        // occupy lower peer indexes, which the outgoing scheduler never scans.
        let route = local_route_index(slot, p, sender, r, phase);
        debug_assert!(index.is_none_or(|outgoing| outgoing == route));
        if !std::mem::replace(&mut self.done[route], true) && let Some(start) = self.current_assignment {
            self.transfer_history[p].record(start, tip, status.epoch, |from, to| {
                matches!(native.is_chain_ancestor_of(from, to), Ok(true))
            });
            let completed = self.done.iter().enumerate().filter(|(i, done)| **done && (i % 24) / 8 == p).count();
            // Three peers, two directions, one dealer exchange and four cross-checks.
            if completed == 30 {
                let elapsed_ms = start.observed.elapsed().as_millis();
                let completion_tip = native.get_sink();
                let Ok(completion) = native.get_header(completion_tip) else {
                    kaspa_core::warn!("[palw-tb1-holder] VSS completion header unavailable assignment={} seat={slot} purpose={} completion_tip={completion_tip}", start.assignment, purpose.name());
                    return result;
                };
                let schedule = &epoch.plan.rounds[p];
                let on_branch = matches!(native.is_chain_ancestor_of(start.tip, tip), Ok(true))
                    && matches!(native.is_chain_ancestor_of(tip, completion_tip), Ok(true));
                // Sample validity is local telemetry. A late observation never
                // rolls back an acknowledged and persisted private transfer.
                let same_view = start.import_epoch == status.epoch
                    && handover_votes::current(native, completion_tip, status.epoch).is_ok();
                let within_window = completion.blue_score < schedule.vss_and_freeze_blue[0]
                    && completion.daa_score < schedule.release_from_daa;
                let transfers_contiguous = !self.transfer_history[p].interrupted;
                let sample_usable = transfers_contiguous && same_view && on_branch && within_window;
                kaspa_core::info!(
                    "[palw-tb1-holder] VSS exchange complete assignment={} seat={slot} purpose={} exchange_tip={tip} exchange_blue={} exchange_daa={} elapsed_ms={elapsed_ms} start_tip={} start_import_epoch={} exchange_import_epoch={} completion_tip={completion_tip} completion_blue={} completion_daa={} exchange_cut_blue={} release_from_daa={} sample_usable={sample_usable} transfers_contiguous={transfers_contiguous}",
                    start.assignment, purpose.name(), head.blue_score, head.daa_score, start.tip, start.import_epoch, status.epoch,
                    completion.blue_score, completion.daa_score, schedule.vss_and_freeze_blue[0], schedule.release_from_daa
                );
            }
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

#[cfg(test)]
mod route_tests {
    use super::local_route_index;
    use std::collections::BTreeSet;

    #[test]
    fn only_first_generation_reads_local_schedule() {
        let custody = tempfile::tempdir().unwrap();
        let file = custody.path().join("initial-successor-schedule.borsh");
        assert!(super::initial_handover_opening(custody.path(), 1).unwrap().is_none());
        let opening = [7; super::OPENING_BYTES];
        std::fs::write(&file, opening).unwrap();
        assert_eq!(super::initial_handover_opening(custody.path(), 1).unwrap(), Some(opening));
        std::fs::write(&file, [7]).unwrap();
        assert!(super::initial_handover_opening(custody.path(), 1).is_err());
        assert!(super::initial_handover_opening(custody.path(), 2).unwrap().is_none());
    }

    #[test]
    fn returning_to_the_original_branch_or_import_does_not_repair_a_sample() {
        let id = super::Hash64::from_u64_word;
        let start = super::AssignmentStart { assignment: id(1), tip: id(2), import_epoch: 4, observed: super::Instant::now() };
        for (epoch, same_branch) in [(4, false), (5, true), (4, true)] {
            let mut history = super::TransferHistory::default();
            history.record(start, id(3), 4, |from, to| (from, to) == (id(2), id(3)));
            history.record(start, id(4), epoch, |_, _| same_branch);
            history.record(start, id(5), 4, |_, _| true);
            assert_eq!(history.interrupted, epoch != 4 || !same_branch);
        }
    }

    #[test]
    fn each_seat_observes_thirty_distinct_transfers_per_purpose() {
        for seat in 0..4 {
            let mut all = BTreeSet::new();
            for purpose in 0..3 {
                for phase in 0..5 {
                    for peer in (0..4).filter(|p| *p != seat) {
                        for (sender, recipient) in [(seat, peer), (peer, seat)] {
                            let index = local_route_index(seat, purpose, sender, recipient, phase);
                            assert!(index < 120 && all.insert(index));
                            assert_eq!((index / 24, index % 24 / 8, index % 4), (phase, purpose, peer));
                            assert_eq!(index % 8 < 4, sender < recipient);
                        }
                    }
                }
                assert_eq!(all.len(), (purpose + 1) * 30);
            }
        }
    }
}
