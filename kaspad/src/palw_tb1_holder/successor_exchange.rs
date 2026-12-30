//! The lower seat opens each bounded exchange. A receiver may request a
//! delivery again after restart; custody verifies the original private record.
mod dealer_routes;
mod conversations;
pub(super) mod dial;
mod ingress;
mod enrollment_routes;
mod channel_recovery;
mod response;
mod route_progress;
mod edge_review;
mod selected_close;
mod ready_pairs;
pub(super) use dealer_routes::after_transfer;
mod freeze_votes;
pub(in crate::palw_tb1_holder) mod funding;
pub(super) use funding::SendPermit;
mod gc2;
mod fast_cycle;
mod minimal_review;
mod resident_mining;
mod successor_scope;
mod duty_keys;
pub(crate) use duty_keys::transfer::DutyTransfer;
pub(super) use duty_keys::key_relay::KeyRelay;
mod schedule;
mod release_packets;
mod handover_votes;
mod epoch_start;
pub(super) use epoch_start::StartDispatch;
pub(super) use handover_votes::current as current_view;
mod timing;

use super::{read_configuration, read_key, vss_exchange::TimedStream};
#[cfg(test)]
use super::vss_exchange::write_checked_frame;
use dealer_routes::{IngressTurn, IngressTurns};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    palw_tb1::{common_role::handover::authorization::OPENING_BYTES, rebootstrap::RecoveryPurpose},
};
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_65;
use misaka_palw_remote::tb1_exposure::successor_dealer::SuccessorReleaseJournals;
use timing::PollTiming;
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener},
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
    #[serde(default)]
    require_enrollment_tcp: bool,
    #[serde(default)]
    recover_channel_openings: bool,
    #[serde(skip)]
    missing_channels: std::sync::Mutex<channel_recovery::Queue>,
    // Transport hints only. The selected binding authenticates each channel.
    endpoints: std::collections::BTreeMap<Hash64, SocketAddr>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Settings {
    Pinned(PinnedSettings),
    Follow(CommonPeers),
}

pub(super) fn c1_payment_needed(native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,payload:&[u8])->io::Result<bool>{
    use kaspa_consensus_core::palw_gc2::certificate::{CertificateEnvelope,MAGIC};
    if !payload.starts_with(MAGIC){return Ok(true);}
    handover_votes::current(native,tip,epoch)?;
    let Some(profile)=params.isolated_gc2_profile().filter(|p|p.manifest().version==2) else{return Ok(false)};
    let frame=CertificateEnvelope::read(profile,payload).map_err(|_|io::Error::new(io::ErrorKind::InvalidData,"invalid funded C1 frame"))?;
    let mut needed=None;
    native.palw_tb1_read_schedule_state(tip,tip,&mut |state|{
        if needed.is_some(){return Err(io::Error::other("C1 wallet repeated selected state callback"));}
        needed=Some(state.gc2_c1_carrier_needed_v2(tip,&frame)?);Ok(())
    })?;
    handover_votes::current(native,tip,epoch)?;
    needed.ok_or_else(||io::Error::new(io::ErrorKind::WouldBlock,"C1 wallet selected receipt lookup unavailable"))
}

fn check_peers(peers: &[SocketAddr; 4]) -> io::Result<()> {
    if peers.iter().enumerate().any(|(i, p)| p.port() == 0 || peers[..i].contains(p)) {
        return Err(io::Error::other("expected four distinct successor endpoints"));
    }
    Ok(())
}

impl Settings {
    fn check_enrollment_routes(&self, local: Hash64) -> io::Result<()> {
        let Self::Follow(peers) = self else {
            return Err(io::Error::other("ROLE enrollment requires rotating peer routes"));
        };
        peers.check_standby(local)?;
        if peers.endpoints.iter().any(|(&id, addr)| {
            id == Hash64::default() || (id != local && (addr.ip().is_unspecified() || addr.ip().is_multicast()))
        }) {
            return Err(io::Error::other("invalid candidate endpoint or missing operational identity"));
        }
        Ok(())
    }

    fn standby(&self, worker: &duty_keys::Worker) -> io::Result<()> {
        if !worker.isolated_generation() { return Ok(()); }
        match self {
            Self::Follow(peers) => peers.check_standby(worker.endpoint_id()),
            Self::Pinned(_) => Err(io::Error::other("isolated standby needs rotating TB1 peers")),
        }
    }
}

impl CommonPeers {
    // A standby may not yet know its seat. Check all possible routes before
    // allowing a new binding. The directory never confers a ROLE seat.
    fn check_standby(&self, local: Hash64) -> io::Result<()> {
        let mut addresses = std::collections::BTreeSet::from([self.listen]);
        for (&key, &address) in &self.endpoints {
            let conflict = if key == local { address != self.listen } else { !addresses.insert(address) };
            if address.port() == 0 || conflict {
                return Err(io::Error::other("conflicting TB1 standby endpoints"));
            }
        }
        if self.listen.port() == 0 || addresses.len() < 4 {
            return Err(io::Error::other("incomplete TB1 standby endpoints"));
        }
        Ok(())
    }

    fn route(&self, keys: &[[u8; 2592]; 4], local: &[u8]) -> io::Result<Option<(usize, [SocketAddr; 4])>> {
        use kaspa_consensus_core::palw_tb1::common_keys::channel_commitment;
        let Some(slot) = keys.iter().position(|key| key.as_slice() == local) else { return Ok(None) };
        if keys.iter().enumerate().any(|(i, key)| keys[..i].contains(key)) {
            return Err(io::Error::other("repeated operational key in selected TB1 seats"));
        }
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
    activation: Hash64,
    assignment: Hash64,
    tip: Hash64,
    import_epoch: u64,
    observed: Instant,
}

impl AssignmentStart {
    fn matches(self, assignment: Hash64, activation: Hash64, import_epoch: u64) -> bool {
        self.assignment == assignment && self.activation == activation && self.import_epoch == import_epoch
    }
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

struct AdditionalSuccessor {
    journal: PathBuf,
    pending: Option<duty_keys::deferred::Pending>,
    active: Option<(duty_keys::Worker, funding::Fees)>,
}

impl AdditionalSuccessor {
    fn restore(&mut self, root: &Path, params: &Params) -> io::Result<()> {
        let worker = duty_keys::Worker::open_in(root, &self.journal, params)?
            .ok_or_else(|| io::Error::other("additional successor duty record is missing"))?;
        let fees = funding::Fees::open_in(root, &self.journal, params.genesis.hash, false, Some(worker.initial_fee_scope()))?
            .ok_or_else(|| io::Error::other("additional successor fee mandate is missing"))?;
        self.active = Some((worker, fees));
        self.pending = None;
        Ok(())
    }
}

// The bootstrap listener is restricted to carriage frames until the
// regular Holder has its ordinary startup authorizations.
pub(super) struct Early {
    _listener: ingress::Listener,
}

impl Early {
    pub(super) fn bind(listen: SocketAddr, rx: super::carriage_signing::wire::Rx) -> io::Result<Self> {
        let listener = ingress::Listener::start(TcpListener::bind(listen)?, None, None, rx.wake.clone(), false)?;
        listener.carriage.set(rx).map_err(|_| io::Error::other("TB1 carriage channel already mounted"))?;
        Ok(Self { _listener: listener })
    }
}

pub(super) struct Exchange {
    pub(super) carriage: Option<super::carriage_signing::Session>,
    settings: Settings,
    fees: Option<funding::Fees>,
    // A reconnect notice is valid only on this same selected view. Keep
    // its sponsor's debit locks and journal, never the sponsor signing key.
    edge_payer: Option<funding::autonomy_policy::Policy>,
    schedule: schedule::Worker,
    gc2: gc2::Worker,
    fast_cycle: Option<fast_cycle::Worker>,
    minimal_review: Option<minimal_review::Worker>,
    resident_mining: Option<resident_mining::Worker>,
    // A payer or endpoint belongs to its own duty. No success under the
    // incumbent's policy can clear a blocked successor (or vice versa).
    start_stores: Option<epoch_start::replicas::Stores>,
    start_probes: std::collections::BTreeMap<Hash64, Instant>,
    standby_probes: std::collections::BTreeMap<Hash64, ((Hash64, Hash64, u64, bool), Option<Instant>)>,
    enrollment_routes: std::collections::BTreeMap<Hash64, enrollment_routes::Probe>,
    incumbent_first: bool,
    duty_keys: Option<duty_keys::Worker>,
    deferred_duty: Option<duty_keys::deferred::Pending>,
    additional_successor: Option<AdditionalSuccessor>,
    new_payload_admission: bool,
    root: PathBuf,
    listener: ingress::Listener,
    openings: channel_recovery::Worker,
    current_assignment: Option<AssignmentStart>,
    edge_outbox: Vec<misaka_palw_remote::tb1_exposure::successor_dealer::common::edge::Publication>,
    edge_scope: Option<(Hash64, Option<Hash64>)>,
    selected_seat: Option<usize>,
    mining_cursor: Option<Hash64>,
    resume_original: Option<Hash64>,
    // Two finite transport lanes even if many original journals survive.
    release_dials: [dial::Dials<dial::Push>; 2],
    pushes: response::Pushes,
    selected_cursors: std::collections::BTreeMap<(Hash64, u64), selected_close::Cursor<Hash64>>,
    close_cursors: std::collections::BTreeMap<(Hash64, u64), Hash64>,
    last_ballot_tip: Option<(Hash64, u64, u64)>,
    ballot: Option<handover_votes::Ballot>,
    vote_exchange: handover_votes::Exchange,
    freeze_exchange: freeze_votes::Exchange,
    release_exchange: release_packets::Exchange,
    original_release: std::collections::BTreeMap<Hash64, release_packets::Exchange>,
    network: Hash64,
    capacity_policy: Option<Hash64>,
    short_freeze_policy: Option<Hash64>,
    authenticated_policy: Option<Hash64>,
    written_mining: std::collections::BTreeSet<(Hash64, Hash64)>,
    route_anchor: Option<route_progress::Anchor>,
    routes: dealer_routes::Outbound,
    pub(super) dial_ready: dial::Wake,
    local_work_due: bool,
    done: [bool; 120],
    transfer_history: [TransferHistory; 3],
    ingress_turns: IngressTurns,
    previous_timed_poll: Option<Instant>,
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

fn allows_fee_extension(params: &Params) -> bool {
    params.isolated_gc2_profile().is_some_and(|p| p.public_activation_id().is_some())
        || params.isolated_court_schedule_active_at(kaspa_consensus_core::palw_gc2::court_schedule::FROM_DAA)
}

impl Exchange {
    pub(super) fn carriage_routes(root: &Path, params: &Params, seat: usize) -> io::Result<[SocketAddr; 4]> {
        let (settings, listen) = Self::read_settings(root, params)?.ok_or(io::ErrorKind::NotFound)?;
        let config = kaspa_consensus_core::palw_tb1::direct::Config::selected(params)?;
        let local = config.seats.get(seat).ok_or(io::ErrorKind::InvalidData)?.keys[0];
        settings.check_enrollment_routes(local)?;
        let Settings::Follow(p) = settings else { return Err(io::ErrorKind::PermissionDenied.into()) };
        if !p.require_enrollment_tcp || p.endpoints.get(&local) != Some(&listen) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut peers = [listen; 4];
        for (i, spec) in config.seats.iter().enumerate() {
            peers[i] = *p.endpoints.get(&spec.keys[0]).ok_or(io::ErrorKind::NotFound)?;
        }
        check_peers(&peers)?;
        Ok(peers)
    }

    pub(super) fn carriage_root(&self) -> &Path { &self.root }
    pub(super) fn ordinary_waiting(&self) -> bool { self.listener.waiting() }

    pub(super) fn attach_carriage(&mut self, session: super::carriage_signing::Session) -> io::Result<()> {
        let Settings::Follow(p) = &self.settings else { return Err(io::ErrorKind::PermissionDenied.into()) };
        if p.listen != session.rx.listen() || !session.rx.routes_match(&p.endpoints) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.listener.carriage.set(session.rx.clone()).map_err(|_| io::Error::other("TB1 carriage channel already mounted"))?;
        self.carriage = Some(session);
        Ok(())
    }

    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<(Settings, SocketAddr)>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("successor-peers.json"))
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let legacy = params.genesis.hash == PALW_T12_GENESIS.hash
            && params.palw_tb1_bootstrap_plan_at(u64::MAX) == Some(Params::palw_t12_public_tb1_plan_id_v1());
        let devnet = params.is_paid_devnet();
        if !file.metadata()?.is_file()
            || file.metadata()?.len() > 65536
            || !params.uses_activated_holder_terms()
            || (!legacy && params.palw_tb1_common_roles_cut().is_none() && params.mainnet_paid_tb1_profile().is_none())
        {
            return Err(io::Error::other("invalid public TB1 successor configuration"));
        }
        let settings: Settings = serde_json::from_reader(file.take(65537))?;
        if devnet && !matches!(&settings, Settings::Follow(p) if p.legacy_journal_slot.is_none()
            && p.listen.ip().is_loopback() && p.endpoints.values().all(|a| a.ip().is_loopback() && a.port() != 0)) {
            return Err(io::Error::other("paid Devnet custody requires common duties and loopback peers"));
        }
        let listen = match &settings {
            Settings::Pinned(p) if legacy && p.slot < 4 => { check_peers(&p.peers)?; p.peers[p.slot] }
            Settings::Follow(p) if p.listen.port() != 0 && p.legacy_journal_slot.is_none_or(|s| legacy && s < 4) => {
                if p.legacy_journal_slot.is_none() && root.join("testnet12-successor-custody").try_exists()? {
                    return Err(io::Error::other("existing successor custody needs its original legacy_journal_slot"));
                }
                p.listen
            }
            _ => return Err(io::Error::other("invalid successor listener or pinned seat")),
        };
        Ok(Some((settings, listen)))
    }

    pub(super) fn publication(
        root: &Path, params: &Params,
    ) -> io::Result<Option<(misaka_palw_remote::tb1_exposure::resident_authority::ResidentMiningSettingsV2, Hash64)>> {
        Ok(resident_mining::Worker::read_settings(root, params)?.map(|(settings, id, _)| (settings, id)))
    }

    pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let configured = Self::read_settings(root, params)?.is_some();
        if configured {
            epoch_start::replicas::Stores::open(root, params.genesis.hash, false)?;
            fast_cycle::preflight(root, params)?;
        }
        Ok(configured)
    }

    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some((settings, listen)) = Self::read_settings(root, params)? else { return Ok(None) };
        let listener = TcpListener::bind(listen)?;

        let deferred_duty = duty_keys::deferred::Pending::open(root, params)?;
        let additional_successor = duty_keys::deferred::Pending::open_additional(root, params)?
            .map(|(journal, pending)| -> io::Result<_> {
                let mut additional = AdditionalSuccessor { journal, pending, active: None };
                if additional.pending.is_none() {
                    additional.restore(root, params)?;
                }
                Ok(additional)
            }).transpose()?;
        let duty_keys = duty_keys::Worker::open(root, params)?;
        for worker in duty_keys.iter().chain(additional_successor.iter().filter_map(|s| s.active.as_ref().map(|(w, _)| w))) {
            if worker.isolated_generation() {
                let checked = settings.standby(worker);
                if let Err(error) = &checked {
                    // Existing signed packets and mining closes must still drain.
                    kaspa_core::warn!("[palw-tb1-holder] fresh duty binding disabled: {error}");
                } else {
                    kaspa_core::info!("[palw-tb1-holder] standby listener bound policy={} listen={listen}", worker.id());
                }
            }
        }
        let v7 = duty_keys.as_ref().filter(|worker| worker.uses_v7_fee_pools()).map(|worker| worker.initial_fee_scope());
        let initial_fees = match &deferred_duty {
            Some(pending) => pending.has_initial_fee_entries()?,
            None => true,
        };
        let mut fees = if initial_fees {
            funding::Fees::open(root, params.genesis.hash, allows_fee_extension(params), v7)?
        } else {
            None
        };
        if params.mainnet_paid_tb1_profile().is_some() && let Some(plan) = &mut fees {
            plan.restore_public_reservations()?;
        }
        let dial_ready = dial::Wake::default();
        let recover_channels = settings.recovers_channels();
        let gc2 = gc2::Worker::new(params, dial_ready.clone());
        let push_policy = gc2.push_policy();
        let minimal_review = minimal_review::Worker::open(root, params)?;
        let limits = minimal_review.as_ref().map(minimal_review::Worker::limits);
        Ok(Some(Self {
            settings,
            start_stores: epoch_start::replicas::Stores::open(root, params.genesis.hash, true)?,
            start_probes: Default::default(),
            schedule: schedule::Worker::new(params.palw_winner_schedule_policy(), dial_ready.clone()),
            gc2,
            fast_cycle: fast_cycle::Worker::open(root, params)?,
            minimal_review,
            resident_mining: resident_mining::Worker::open(root, params)?,
            standby_probes: Default::default(),
            enrollment_routes: Default::default(),
            incumbent_first: false,
            edge_payer: None,
            duty_keys,
            deferred_duty,
            additional_successor,
            new_payload_admission: false,
            fees,
            root: root.into(),
            carriage: None,
            listener: ingress::Listener::start(listener, Some(push_policy), limits, dial_ready.clone(), recover_channels)?,
            openings: Default::default(),
            current_assignment: None,
            edge_outbox: Vec::new(),
            edge_scope: None,
            route_anchor: None,
            selected_seat: None,
            mining_cursor: None,
            resume_original: None,
            release_dials: Default::default(),
            pushes: Default::default(),
            selected_cursors: Default::default(),
            close_cursors: Default::default(),
            last_ballot_tip: None,
            ballot: None,
            vote_exchange: Default::default(),
            freeze_exchange: Default::default(),
            release_exchange: Default::default(),
            original_release: Default::default(),
            network: params.genesis.hash,
            authenticated_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze && p.authenticated_handover).map(|p| p.id()),
            capacity_policy: params.palw_tb1_stage_capacity_policy().map(|p| p.id()),
            short_freeze_policy: params.palw_tb1_stage_capacity_policy().filter(|p| p.short_freeze).map(|p| p.id()),
            written_mining: Default::default(),
            routes: Default::default(),
            dial_ready,
            local_work_due: false,
            done: [false; 120],
            transfer_history: Default::default(),
            ingress_turns: IngressTurns::default(),
            previous_timed_poll: None,
            last_warning: None,
            common_public_cuts: Default::default(),
            ready_cuts: [[None; 4]; 3],
            release_journals: SuccessorReleaseJournals::default(),
            common_journals: misaka_palw_remote::tb1_exposure::successor_dealer::common::release::CommonRoleJournals::new(
                params.is_paid_devnet() && params.palw_tb1_generation.is_some()),
            released: [None; 3],
        }))
    }

    // A common-seat change alone does not retire independent duties.
    // Loss of the entire native view invalidates all private conversations.
    pub(super) fn cancel_sessions(&mut self) {
        self.standby();
        self.pushes = Default::default();
        self.release_dials[1] = Default::default();
        self.freeze_exchange.cancel_original();
        self.resume_original = None;
        self.schedule.cancel_sessions();
        self.openings.cancel(&self.settings);
        if let Some(worker) = &mut self.minimal_review { worker.receipts = Default::default(); }
        self.gc2.cancel_sessions();
        if let Some(worker) = &mut self.fast_cycle { worker.cancel_sessions(); }
    }

    fn standby(&mut self) {
        self.routes.dials = Default::default();
        self.routes.conversations = Default::default();
        self.pushes.standby();
        self.vote_exchange.cancel_dials();
        self.freeze_exchange.cancel_current();
        self.release_dials[0] = Default::default();
        self.route_anchor = None;
        self.edge_outbox.clear();
        self.selected_seat = None;
        self.last_ballot_tip = None;
        self.ballot = None;
    }

    fn begin_assignment(&mut self, assignment: Hash64, activation: Hash64, tip: Hash64, import_epoch: u64, seat: usize, keep_routes: bool) {
        if self.selected_seat == Some(seat)
            && self.current_assignment.is_some_and(|start| start.matches(assignment, activation, import_epoch)) {
            return;
        }
        let interrupted = self.current_assignment.is_some_and(|start| start.assignment == assignment);
        self.standby();
        self.selected_seat = Some(seat);
        self.current_assignment = Some(AssignmentStart { assignment, activation, tip, import_epoch, observed: Instant::now() });
        // standby() discarded the previous ballot and sockets. Keep the
        // transport rate limit across seat changes and branch switches.
        if !keep_routes {
            self.routes = Default::default();
            self.done.fill(false);
        }
        self.transfer_history = [TransferHistory { last_tip: None, interrupted }; 3];
        self.ready_cuts = [[None; 4]; 3];
        self.released = [None; 3];
        self.common_public_cuts = Default::default();
    }

    pub(super) fn attach_archive_controller(&mut self, controller: Option<std::sync::Arc<std::sync::Mutex<super::managed_gc::Controller>>>) {
        if let Some(worker) = &mut self.resident_mining {
            worker.archive_controller = controller;
        }
    }

    pub(super) fn set_new_payload_admission(&mut self, allowed: bool) {
        self.new_payload_admission = allowed;
        if let Some(worker) = &mut self.fast_cycle { worker.set_new_payload_admission(allowed); }
        if let Some(worker) = &mut self.resident_mining { worker.set_new_payload_admission(allowed); }
    }

    // The resident service also polls unsigned successor scopes and separate
    // Bond owners here. Only the operational Holder needs a payer for KEY02 or KEY06.
    // A directory enables polling only. serve_owner checks both pins and the
    // signed policy, and funded still requires fees before preparing a spend.
    pub(super) fn has_funding(&self) -> bool {
        self.fees.is_some() || self.deferred_duty.is_some() || self.additional_successor.is_some()
            || std::fs::symlink_metadata(self.root.join("resident-duty-owner")).is_ok_and(|meta| meta.is_dir())
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi, measure_transfer: bool) -> Option<Duration> {
        // Inactive rounds may stop calling their individual handlers.
        // Reap their unclaimed public sockets too, without any key access.
        self.gc2.reap();
        self.schedule.reap();
        if let Some(worker) = &mut self.fast_cycle { worker.reap(); }
        self.vote_exchange.reap();
        self.freeze_exchange.reap();
        for dials in &mut self.release_dials { dials.reap(); }
        let sample = measure_transfer.then(|| (self.done, Instant::now()));
        let mut timing = PollTiming::start(&mut self.previous_timed_poll);
        for index in self.routes.conversations.pause() {
            self.routes.timed_out(index, Instant::now());
        }
        self.pushes.pause();
        self.schedule.pause_sessions();
        self.openings.pause();
        if let Some(worker) = &mut self.minimal_review { worker.receipts.pause_writes(); }
        self.gc2.pause_sessions();
        if let Some(worker) = &mut self.fast_cycle { worker.pause_sessions(); }
        let result = self.tick(native, &mut timing);
        if native.is_consensus_in_transitional_ibd_state() {
            // IBD can begin during history reads. Do not revive a private
            // dialogue or a cached predecessor ballot on a later stable tick.
            self.cancel_sessions();
        }
        self.routes.conversations.resume();
        let cycle_pending = self.fast_cycle.as_mut().is_some_and(fast_cycle::Worker::resume_sessions);
        let schedule_pending = self.schedule.resume_sessions();
        let gc2_pending = self.gc2.resume_sessions();
        let receipts = self.minimal_review.as_mut().is_some_and(|w| w.receipts.resume_writes());
        let pushes_pending = self.pushes.resume();
        let opening_pending = self.openings.resume();
        if opening_pending || self.routes.conversations.pending() || cycle_pending || schedule_pending || gc2_pending || receipts || pushes_pending {
            // Share the existing coalesced wake. The service sleeps outside
            // the consensus session and the fee lane keeps its normal turn.
            self.dial_ready.notify_one();
        }
        let completed = sample.and_then(|(before, started)| {
            self.done.iter().zip(before).any(|(&now, old)| now && !old).then(|| started.elapsed())
        });
        if let Some(timing) = timing {
            timing.finish(result.is_ok());
        }
        if let Err(e) = result {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] successor dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
            return None;
        }
        completed
    }

    /// The preparation fixes the exact close blue score. A skipped score has no close.
    /// The journal independently verifies the funded duty, qualification and release gate.
    fn scheduled_mining_close(&mut self, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, purpose: RecoveryPurpose) -> io::Result<Option<Hash64>> {
        if native.get_sink() != tip { return Err(io::ErrorKind::WouldBlock.into()); }
        let key = (assignment, purpose.ordinal());
        let Some(epoch) = native.palw_tb1_prepared_mining_epoch(tip, assignment)? else {
            self.selected_cursors.remove(&key);
            self.close_cursors.remove(&key);
            return Ok(None);
        };
        let plan = &epoch.plan.rounds[purpose.ordinal() as usize];
        let mut head = native.get_header(tip).map_err(io::Error::other)?;
        if head.hash != tip { return Err(io::ErrorKind::WouldBlock.into()); }
        if head.daa_score >= plan.deadline_exclusive_daa
            || head.daa_score < plan.release_from_daa && (purpose == RecoveryPurpose::Role || !native.palw_tb1_event_service(tip, assignment)?) {
            self.selected_cursors.remove(&key);
            self.close_cursors.remove(&key);
            return Ok(None);
        }
        if epoch.has_selected_joint() {
            self.close_cursors.remove(&key);
            return selected_close::advance(&mut self.selected_cursors, key, |prior| {
                selected_close::find(native, tip, &epoch, purpose, prior)
            });
        }
        self.selected_cursors.remove(&key);
        if let Some([_, close, _]) = native.palw_tb1_short_freeze(tip, epoch.round_ref(purpose))? {
            return Ok(Some(close));
        }
        let target = plan.vss_and_freeze_blue[5];
        if head.blue_score < target { return Ok(None); }
        if let Some(at) = self.close_cursors.remove(&key)
            && native.is_chain_ancestor_of(at, tip).map_err(io::Error::other)?
        {
            head = native.get_header(at).map_err(io::Error::other)?;
        }
        // Reconstruct cold cursors in bounded slices even if DAA has stalled.
        for _ in 0..64 {
            if head.blue_score <= target { break; }
            let parent = native.get_selected_parent_hash(head.hash).map_err(io::Error::other)?;
            let prior = native.get_header(parent).map_err(io::Error::other)?;
            if prior.hash != parent || prior.blue_score >= head.blue_score {
                return Err(io::Error::other("invalid TB1 close ancestry"));
            }
            // Preserve the child that actually skipped the score. Its ancestry
            // must still hold before reusing this negative observation.
            if prior.blue_score < target { break; }
            head = prior;
        }
        if native.get_sink() != tip { return Err(io::ErrorKind::WouldBlock.into()); }
        self.close_cursors.insert(key, head.hash);
        Ok((head.blue_score == target).then_some(head.hash))
    }

    fn publication_close(
        &mut self, native: &dyn ConsensusApi, tip: Hash64,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        purpose: RecoveryPurpose,
    ) -> io::Result<Option<release_packets::Close>> {
        if !epoch.permits_scheduled_purpose(purpose) { return Ok(None); }
        let schedule = &epoch.plan.rounds[purpose.ordinal() as usize];
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if head.daa_score >= schedule.deadline_exclusive_daa || head.daa_score < schedule.release_from_daa
            && (purpose == RecoveryPurpose::Role || !native.palw_tb1_event_service(tip, epoch.assignment)?) {
            return Ok(None);
        }
        if epoch.capacity_policy.is_some() {
            if epoch.capacity_policy != self.capacity_policy {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown TB1 publication policy"));
            }
            if epoch.capacity_policy == self.short_freeze_policy {
                // A short certificate remains in history after ROLE publication.
                // Recheck the live assignment on every branch before relaying.
                if purpose == RecoveryPurpose::Role && native.palw_tb1_open_role_freeze(tip, epoch.round_ref(purpose))?.is_none() {
                    return Ok(None);
                }
                return Ok(native.palw_tb1_short_freeze(tip, epoch.round_ref(purpose))?
                    .map(|[certificate, block, _]| release_packets::Close { block, certificate: Some(certificate) }));
            }
        }
        let close = match purpose {
            RecoveryPurpose::Role => native.palw_tb1_open_role_freeze(tip, epoch.round_ref(purpose))?.map(|(freeze, _)| freeze.block),
            _ => self.scheduled_mining_close(native, tip, epoch.assignment, purpose)?,
        };
        let Some(block) = close else { return Ok(None) };
        if native.get_sink() != tip
            || !native.is_chain_ancestor_of(block, head.pruning_point).map_err(io::Error::other)?
            || !native.palw_tb1_recovery_anchor(tip, block)?.1 {
            return Ok(None);
        }
        Ok(Some(release_packets::Close { block, certificate: None }))
    }

    fn relay_closes(
        &mut self, native: &dyn ConsensusApi, (tip, import): (Hash64, u64),
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch, original: bool,
    ) -> io::Result<release_packets::Closes> {
        let generation = native.palw_producer_read_generation_v1();
        release_packets::available_closes(original, |purpose| self.publication_close(native, tip, epoch, purpose), || {
            handover_votes::current(native, tip, import)?;
            if generation.is_none() || native.palw_producer_read_generation_v1() != generation
                || native.is_consensus_in_transitional_ibd_state()
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        })
    }

    fn serve_mining_requests(&mut self, native: &dyn ConsensusApi, import: u64) -> io::Result<()> {
        let cohort = match self.resume_original.take() {
            Some(id) => self.common_journals.mining_cohort(id),
            None => self.common_journals.next_mining_cohort(self.mining_cursor),
        };
        let Some((assignment, seat, rounds)) = cohort else { return Ok(()) };
        self.mining_cursor = Some(assignment);
        // Check the original assignment, not the current cohort. Neither a
        // cached close nor a local release-request can change its contract.
        let tip = native.get_sink();
        let Some(original) = native.palw_tb1_prepared_mining_epoch(tip, assignment)? else { return Ok(()) };
        let selected = original.has_selected_joint();
        if original.assignment != assignment || self.common_journals.mining_seat(&original) != Some(seat)
            || !selected && !edge_review::legacy(native, tip, assignment)? {
            return Ok(());
        }
        if self.settings.recovers_channels() && handover_votes::current(native, tip, import).is_ok() {
            self.settings.observe_common_channels(&original, import, true);
        }
        let directory = self.root.join(format!("common-tb1-{assignment}"));
        let mut result = Ok(());
        for (purpose, round) in [RecoveryPurpose::Exec, RecoveryPurpose::Panel].into_iter().zip(rounds) {
            let mut process = || -> io::Result<Option<(Hash64, Hash64)>> {
                let close = match self.scheduled_mining_close(native, tip, assignment, purpose)? {
                    Some(close) => close,
                    None if selected => return Ok(None),
                    None => match read_configuration::<Hash64>(&directory.join(format!("release-request-{round}"))) {
                        Ok(close) => close,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                        Err(e) => return Err(e),
                    },
                };
                if self.written_mining.contains(&(round, close)) { return Ok(None); }
                if round != original.round_ref(purpose) || native.get_sink() != tip { return Ok(None); }
                if selected && !native.palw_tb1_funded_mining_duty(tip, assignment, seat, close, purpose)?
                    .is_some_and(|(epoch, joint)| epoch.has_selected_joint() && epoch.assignment == assignment
                        && joint.matches_common(&original) && joint.matches_common(&epoch)) {
                    return Ok(None);
                }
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

    fn receive_original_packet(&mut self, native: &dyn ConsensusApi, view: (Hash64, u64), stream: &mut TimedStream, freeze: bool) -> io::Result<()> {
        let mut assignment = [0; 64];
        stream.read_exact(&mut assignment)?;
        let assignment = Hash64::from_bytes(assignment);
        let Some(epoch) = native.palw_tb1_prepared_mining_epoch(view.0, assignment)? else { return Ok(()) };
        let Some(seat) = self.common_journals.mining_seat(&epoch) else { return Ok(()) };
        if freeze {
            self.freeze_exchange.receive(stream, &self.root, view, assignment, seat, &epoch.keys,
                |p| Self::handover_view(native, view.0, view.1, epoch.plan.rounds[p.ordinal() as usize].deadline_exclusive_daa))
        } else {
            let root = self.root.clone();
            release_packets::receive(stream, &root, native, view, &epoch, seat, true,
                |purpose| self.publication_close(native, view.0, &epoch, purpose))
        }
    }

    fn relay_original_release(
        &mut self, native: &dyn ConsensusApi, view: (Hash64, u64), daa: u64, current: Option<Hash64>,
        resume_only: bool,
    ) -> io::Result<()> {
        // The journal walker selects one original assignment per tick.
        let Some(id) = self.mining_cursor.filter(|id| Some(*id) != current) else { return Ok(()) };
        let Some(epoch) = native.palw_tb1_prepared_mining_epoch(view.0, id)? else {
            self.original_release.remove(&id);
            return Ok(());
        };
        let ordinary_window = epoch.plan.rounds[..2].iter().any(|round| (round.release_from_daa..round.deadline_exclusive_daa).contains(&daa));
        if !ordinary_window && (!epoch.plan.rounds[..2].iter().any(|r| daa < r.deadline_exclusive_daa)
            || !native.palw_tb1_event_service(view.0, id)?) {
            self.original_release.remove(&id);
            return Ok(());
        }
        let Some(seat) = self.common_journals.mining_seat(&epoch) else { return Ok(()) };
        let peers = match &self.settings {
            Settings::Pinned(settings) if settings.successor == id && settings.slot == seat => settings.peers,
            Settings::Follow(directory) => {
                let Some((_, peers)) = directory.route(&epoch.keys, &epoch.keys[seat])? else { return Ok(()) };
                peers
            }
            _ => return Ok(()),
        };
        let freeze = self.freeze_exchange.poll(&self.root, native, view, &epoch, seat, &peers, true,
            resume_only, &self.dial_ready, &mut self.pushes.freeze[1]);
        let closes = self.relay_closes(native, view, &epoch, true)?;
        let shares = self.original_release.entry(id).or_default().poll(
            &self.root, native, view, &epoch, seat, &peers, true, &mut self.release_dials[1], resume_only,
            &self.dial_ready, &closes.ready, &mut self.pushes.release[1],
        );
        // A long list of retained cohorts need not rotate before we can
        // finish a dial. The single continuation cannot start another one.
        if !resume_only && (self.freeze_exchange.original_pending() || self.release_dials[1].pending()) {
            self.resume_original = Some(id);
        }
        freeze.and(shares)
    }

    // The native ballot is evaluated at the selected parent. Recheck the
    // candidate before using it, including when a cached vote is relayed.
    fn handover_view(native: &dyn ConsensusApi, tip: Hash64, import: u64, end: u64) -> io::Result<()> {
        handover_votes::current(native, tip, import)?;
        let before = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (_, candidate) = native.palw_tb1_candidate_clock(tip)?;
        duty_keys::Worker::binding_open(Some(end), native.get_virtual_daa_score(), candidate)?;
        handover_votes::current(native, tip, import)?;
        if native.palw_producer_read_generation_v1() != Some(before) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    fn ballot_current(native: &dyn ConsensusApi, tip: Hash64, import: u64, generation: u64, end: u64) -> io::Result<()> {
        Self::handover_view(native, tip, import, end)?;
        if native.palw_producer_read_generation_v1() != Some(generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    fn ballot_visible(&self, native: &dyn ConsensusApi, tip: Hash64, import: u64) -> bool {
        self.last_ballot_tip.is_some_and(|(parent, epoch, generation)| {
            parent == tip && epoch == import && native.palw_producer_read_generation_v1() == Some(generation)
        })
    }

    fn prepare_handover_vote(
        &self, native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64, generation: u64,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch, seat: usize, key: &ml_dsa_87::MLDSA87KeyPair,
    ) -> io::Result<Option<handover_votes::Ballot>> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::DOMAIN;
        // The inline ballot and the extracted local_vote both use the
        // same leaf gate. Keep the inline ballot's spelling local here.
        mod ml_dsa_87 {
            #[allow(unused_imports)]
            pub(super) use kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf as sign;
        }
        let first = initial_handover_opening(&self.root, epoch.epoch_number)?;
        let Some((statement, opening)) = native.palw_tb1_handover_ballot(
            tip, epoch.assignment, seat, first.as_ref().map(|bytes| bytes.as_slice()),
        )? else { return Ok(None) };
        let current = || {
            kaspa_consensus::model::stores::gc2_bootstrap::trust::require_local_issuer()?;
            Self::ballot_current(native, tip, import_epoch, generation, statement.deadline_exclusive_daa)
        };
        use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::VOTE_BYTES;
        use misaka_palw_remote::tb1_exposure::successor_dealer::common::release::successor_vote_intent;
        let directory = handover_votes::directory(&self.root, &statement)?;
        let name = handover_votes::name(&statement, seat);
        let vote = handover_votes::local_vote(
            current,
            || Ok(handover_votes::read_record::<VOTE_BYTES>(&directory.join(&name))?.map(|bytes| bytes.to_vec())),
            |signed| successor_vote_intent(&self.root, epoch, &statement, signed),
            || {
                let sig = timing::timed("handover_vote_sign_us", ||
                    crate::gc2_bootstrap::sign_leaf(&key.signing_key, &statement.message(), DOMAIN, [0; 32]))
                    .map_err(|_| io::Error::other("TB1 handover signing failed"))?;
                let mut vote = vec![seat as u8];
                vote.extend_from_slice(sig.as_slice());
                Ok(vote)
            },
            |vote| statement.verify_vote(&epoch.keys, seat, vote),
            |vote| {
                retain_once(&directory, &name, vote)?;
                kaspa_core::info!("[palw-tb1-holder] predecessor vote assignment={} seat={seat} state=SignedOriginal endDaa={}",
                    statement.freeze, statement.deadline_exclusive_daa);
                Ok(())
            },
        )?;
        Ok(Some(handover_votes::Ballot { directory, statement, opening, own_vote: vote }))
    }

    fn tick(&mut self, native: &dyn ConsensusApi, timing: &mut Option<PollTiming>) -> io::Result<()> {
        let (status, stable) = native.pruning_import_status().map_err(|e| {
            self.cancel_sessions();
            io::Error::other(e)
        })?;
        if native.is_consensus_in_transitional_ibd_state() || !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            self.cancel_sessions();
            return Ok(());
        }
        let tip = native.get_sink();
        PollTiming::view(timing, tip, status.epoch);
        self.gc2.drain_receipts(native, (tip, status.epoch));
        if self.settings.recovers_channels() {
            PollTiming::mark(timing, "channel-opening-recovery");
            if let Err(e) = self.openings.poll(native, tip, status.epoch, &self.root, &self.settings, &self.dial_ready) {
                // An unavailable opening affects only the original route.
                kaspa_core::debug!("[palw-tb1-holder] public channel recovery deferred: {e}");
            }
        }
        self.pushes.progress(native);
        self.schedule.progress_writes(native);
        if let Some(worker) = &mut self.minimal_review { worker.receipts.progress(native); }
        if let Some(worker) = &mut self.fast_cycle { worker.progress_writes(native); }
        let mut incoming = None;
        // Resident leases and independent rounds can be live before a new
        // local ROLE seat exists. The late listener below requires that seat.
        // An accepted socket still reserves the following local turn.
        let resident = self.fast_cycle.as_ref().is_some_and(fast_cycle::Worker::active);
        let early = self.schedule.enabled() || self.gc2.active() || resident || self.listener.waiting();
        let ingress_turn = self.ingress_turns.next(early);
        if ingress_turn == IngressTurn::LocalFirst {
            PollTiming::mark(timing, "reserved-local-turn");
        }
        if ingress_turn == IngressTurn::Early {
            PollTiming::mark(timing, "early-ingress");
            match self.ingress_turns.accept_early(self.listener.accept())? {
                Some((stream, header, material)) => {
                    if let Some(body) = material {
                        PollTiming::mark(timing, "review-ingress");
                        return self.minimal_review.as_mut().ok_or(io::ErrorKind::PermissionDenied)?
                            .receive(native, tip, status.epoch, &header, stream, body);
                    } else if &header == channel_recovery::TAG {
                        PollTiming::mark(timing, "channel-opening-ingress");
                        return self.openings.serve(native, tip, status.epoch, &self.root, &self.settings, stream);
                    } else if &header == fast_cycle::LEASE_TAG {
                        PollTiming::mark(timing, "lease-ingress");
                        return self.fast_cycle.as_mut().ok_or_else(||io::Error::new(io::ErrorKind::WouldBlock,"resident lease worker is not configured"))?
                            .receive_lease(native,tip,status.epoch,stream);
                    } else if &header == fast_cycle::TAG {
                        PollTiming::mark(timing, "cycle-ingress");
                        return self.fast_cycle.as_mut().ok_or_else(||io::Error::new(io::ErrorKind::WouldBlock,"resident cycle is not configured"))?
                            .receive(native,tip,status.epoch,&self.settings,stream);
                    } else if self.schedule.enabled() && &header == schedule::TAG {
                        PollTiming::mark(timing, "schedule-ingress");
                        // Reopen only the schedule view needed for this request.
                        return self.schedule.receive_early(native, tip, status.epoch, &self.root, &self.settings, stream);
                    } else if gc2::handles(&header) {
                        PollTiming::mark(timing, "gc2-ingress");
                        return self.gc2.receive(native, (tip, status.epoch), &self.root, &self.settings, &header, stream);
                    }
                    if header[0] > 2 && ![release_packets::TAG, release_packets::ORIGINAL_TAG, freeze_votes::TAG,
                        freeze_votes::ORIGINAL_TAG, handover_votes::TAG].contains(&&header)
                    {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    incoming = Some((stream, header));
                }
                None => (),
            }
        }
        // Independent ingress precedes any slow outbound work. Every
        // accepted early request already reserved the next local turn.
        // At most one continuation before another full local turn. An
        // inbound turn does not discharge this obligation. A continuously
        // reconnecting peer cannot suppress independent preparation.
        let pushes = self.vote_exchange.finished() || self.freeze_exchange.finished()
            || self.release_dials.iter().any(dial::Dials::finished);
        let continuing = self.routes.conversations.pending();
        let resume = incoming.is_none() && !self.local_work_due && (continuing || pushes || self.routes.dials.finished());
        if incoming.is_none() { self.local_work_due = resume; }
        let resume_vss = resume && (continuing || (!pushes && self.resume_original.is_none()));
        let direct_vss = resume_vss || incoming.as_ref().is_some_and(|(_, h)| h[0] <= 2);
        let direct_share = incoming.as_ref().is_some_and(|(_, h)| h == release_packets::TAG);
        // Finish a ready schedule socket before starting unrelated calls.
        // Alternate a full turn when multiple services signal together.
        if incoming.is_none() && (!resume || self.schedule.connecting_finished() && !resume_vss) {
            if self.schedule.enabled() {
                PollTiming::mark(timing, "schedule-poll");
                if let Err(e) = self.schedule.poll(native, tip, status.epoch, &self.root, &self.settings) {
                    if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                        kaspa_core::warn!("[palw-tb1] SCHEDULE round: {e}");
                        self.last_warning = Some(Instant::now());
                    }
                }
            }
        }
        if incoming.is_none() && (!resume || !resume_vss && self.fast_cycle.as_ref().is_some_and(fast_cycle::Worker::connecting_finished)) {
            if let Some(worker) = &mut self.fast_cycle {
                PollTiming::mark(timing, "resident-cycle");
                if let Err(error) = worker.poll(native, tip, status.epoch, &self.settings, &self.dial_ready)
                    && self.last_warning.is_none_or(|t|t.elapsed()>=Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-minimal-gc2] resident cycle: {error}");
                    self.last_warning = Some(Instant::now());
                }
            }
        }
        if incoming.is_none() && !resume {
            if let Some(worker) = &mut self.minimal_review {
                PollTiming::mark(timing, "court-confirmed-relay");
                if let Err(error) = worker.poll_credit(native, tip, status.epoch)
                    && self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-minimal-gc2] Court-confirmed relay: {error}");
                    self.last_warning = Some(Instant::now());
                }
            }
            PollTiming::mark(timing, "gc2-poll");
            if let Err(e) = self.gc2.poll(native, (tip, status.epoch), &self.root, &self.settings)
                && self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
            {
                kaspa_core::warn!("[palw-tb1-holder] GC2 dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
            if self.settings.recovers_channels() {
                PollTiming::mark(timing, "channel-opening-prefetch");
                let additional = self.additional_successor.as_ref().and_then(|s| s.active.as_ref().map(|(worker, _)| worker));
                if let Err(e) = self.openings.prefetch_channel(native, tip, status.epoch, &self.root, &self.settings, self.duty_keys.as_ref(), additional) {
                    kaspa_core::debug!("[palw-tb1-holder] public channel prefetch deferred: {e}");
                }
            }
        }
        PollTiming::mark(timing, "retained-mining-duty");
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
        if incoming.as_ref().is_some_and(|(_, h)| h == release_packets::ORIGINAL_TAG || h == freeze_votes::ORIGINAL_TAG) {
            let (mut stream, header) = incoming.take().unwrap();
            return self.receive_original_packet(native, (tip, status.epoch), &mut stream, &header == freeze_votes::ORIGINAL_TAG);
        }
        // Service accepted mining closes even when this node has no seat in the new cohort.
        // A stale request must not interrupt the current epoch's VSS or ROLE work.
        let resume_only = self.resume_original.is_some();
        if incoming.is_none() && !resume_vss && let Err(e) = self.serve_mining_requests(native, status.epoch) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] original common mining duty: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
        use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
        let active = native.palw_tb1_role_source(tip)?;
        if !matches!(&active, Some(RoleSource::Common(epoch)) if self.current_assignment
            .is_some_and(|start| start.matches(epoch.assignment, epoch.activated_at, status.epoch))) {
            self.standby();
        }
        let current = match &active { Some(RoleSource::Common(epoch)) => Some(epoch.assignment), _ => None };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if incoming.is_none() && !resume_vss && let Err(e) = self.relay_original_release(native, (tip, status.epoch), head.daa_score, current, resume_only) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] original mining share relay: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
        PollTiming::mark(timing, "selected-common-duty");
        let Some(RoleSource::Common(ref epoch)) = active else { return Ok(()) };
        // This dispatch precedes the operational key, custody preparation,
        // signed VSS, handover ballot and release paths for this assignment.
        let edge = match edge_review::live(native, tip, status.epoch, epoch) {
            Ok(value) => value,
            Err(error) => {
                // A moving historical view revokes all authority immediately.
                // Only the scheduler may resume after full reauthentication.
                let previous = self.route_anchor;
                self.standby();
                if error.kind() == io::ErrorKind::WouldBlock {
                    self.route_anchor = previous;
                }
                return Err(error);
            }
        };
        // Selected-child identity can change even when the handover block
        // and assignment are unchanged. Never carry completion bits across it.
        let scope = edge.as_ref().map(|projection| -> io::Result<_> {
            let paid = matches!(projection.progress().paid, Ok(Some(_)));
            Ok((projection.round(RecoveryPurpose::Role)?,
                paid.then(|| projection.round(RecoveryPurpose::Exec)).transpose()?))
        }).transpose()?;
        if self.edge_scope != scope {
            self.standby();
            self.edge_scope = scope;
        }
        let ready = if epoch.uses_authenticated_policy(self.authenticated_policy)? {
            epoch.authenticated_at(native, tip)?
        } else {
            native.is_chain_ancestor_of(epoch.activated_at, native.finality_point()).map_err(io::Error::other)?
        };
        if !ready {
            self.standby();
            return Ok(());
        }
        let key = ml_dsa_87::generate_key_pair(read_key(&self.root.join("common-87-keys/common-signing-87.seed"))?);
        let (slot, peers) = match &self.settings {
            Settings::Pinned(p) if p.successor == epoch.assignment => (p.slot, p.peers),
            Settings::Pinned(_) => return Ok(()),
            Settings::Follow(directory) => match directory.route(&epoch.keys, key.verification_key.as_slice())? {
                Some(route) => route,
                None => { self.standby(); return Ok(()); },
            },
        };
        if key.verification_key.as_slice() != epoch.keys[slot].as_slice() {
            return Err(io::Error::other("operational key differs from selected common duty"));
        }
        if let Some(worker) = self.duty_keys.as_ref().filter(|worker| worker.isolated_generation())
            && !worker.matches_operational_keys(&epoch.keys[slot], &epoch.channels[slot]) {
            self.standby();
            return Err(io::Error::other("selected TB1 seat differs from isolated custody keys"));
        }
        handover_votes::current(native, tip, status.epoch)?;
        self.settings.observe_common_channels(epoch, status.epoch, false);
        let storage = read_key(&self.root.join("common-87-keys/storage.key"))?;
        use misaka_palw_remote::tb1_exposure::successor_dealer::common;
        let beginning = self.selected_seat != Some(slot)
            || !self.current_assignment.is_some_and(|s| s.matches(epoch.assignment, epoch.activated_at, status.epoch));
        // A new process can reuse custody, but cannot measure the original
        // start of an already provisioned assignment with its own clock.
        let resumed = edge.is_none() && beginning && !matches!(std::fs::symlink_metadata(common::directory(&self.root, epoch)),
            Err(e) if e.kind() == io::ErrorKind::NotFound);
        let exchange = if let Some(projection) = &edge {
            PollTiming::mark(timing, "selected-edge-exchange");
            Some(common::edge::Exchange::open(&self.root, native, epoch, projection, slot, &storage, self.short_freeze_policy)?)
        } else {
            common::prepare(&self.root, epoch, slot, &storage, head.blue_score, self.short_freeze_policy)?;
            None
        };
        handover_votes::current(native, tip, status.epoch)?;
        if beginning && self.duty_keys.as_ref().is_some_and(|w| w.isolated_generation()) {
            kaspa_core::info!("[palw-tb1-holder] selected common duty prepared generation={} assignment={} activation={} seat={slot} tip={tip} import={}",
                epoch.epoch_number, epoch.assignment, epoch.activated_at, status.epoch);
        }
        let anchor = scope.map(|rounds| route_progress::Anchor {
            tip, import: status.epoch, assignment: epoch.assignment, activation: epoch.activated_at,
            seat: slot, key_blocks: epoch.key_blocks, rounds,
        });
        let keep_routes = anchor.zip(self.route_anchor).is_some_and(|(next, prior)| {
            next.follows(prior, |a, b| matches!(native.is_chain_ancestor_of(a, b), Ok(true)))
        });
        if anchor.is_some() && !keep_routes && !beginning {
            // Same round may be visible on a different selected branch.
            self.standby();
        }
        handover_votes::current(native, tip, status.epoch)?;
        self.begin_assignment(epoch.assignment, epoch.activated_at, tip, status.epoch, slot, keep_routes);
        self.route_anchor = anchor;
        if resumed {
            for history in &mut self.transfer_history { history.interrupted = true; }
        }
        let cuts = epoch.plan.rounds.each_ref().map(|r| (r.vss_and_freeze_blue[0], r.release_from_daa));
        let current = || handover_votes::current(native, tip, status.epoch);
        let check_round = |p: RecoveryPurpose| {
            if !epoch.permits_scheduled_purpose(p) { return Err(io::ErrorKind::PermissionDenied.into()); }
            Self::handover_view(native, tip, status.epoch, epoch.plan.rounds[p.ordinal() as usize].deadline_exclusive_daa)
        };
        if direct_share {
            let (mut body, _) = incoming.take().ok_or(io::ErrorKind::WouldBlock)?;
            let root = self.root.clone();
            return release_packets::receive(&mut body, &root, native, (tip, status.epoch), epoch, slot, false, |purpose| {
                if exchange.is_some() && !epoch.has_selected_joint() && purpose != RecoveryPurpose::Role {
                    return Ok(None);
                }
                self.publication_close(native, tip, epoch, purpose)
            });
        }
        if !direct_vss && epoch.uses_authenticated_policy(self.authenticated_policy)?
            && let Some(generation) = native.palw_producer_read_generation_v1()
            && self.last_ballot_tip != Some((tip, status.epoch, generation))
        {
            self.ballot = None;
            match self.prepare_handover_vote(native, tip, status.epoch, generation, epoch, slot, &key) {
                Ok(ballot) => {
                    self.last_ballot_tip = Some((tip, status.epoch, generation));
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
        // Mask both inbound and outbound fixed-purpose routes. The
        // independent pairs are handled separately by the resident worker.
        let scheduled_windows = || {
            let mut open = dealer_routes::open_deadlines(cuts, head.blue_score, head.daa_score);
            for (window, purpose) in open.iter_mut().zip(RecoveryPurpose::ORDERED) {
                if !epoch.permits_scheduled_purpose(purpose) { *window = None; }
            }
            open
        };
        let (open, mut result) = if direct_vss {
            // No publication, unrelated sibling vote, or outbound RPC
            // between peer selection and the private handshake.
            let open = exchange.as_ref().map(|session| session.deadlines())
                .unwrap_or_else(scheduled_windows);
            (open, Ok(()))
        } else if let (Some(session), Some(projection)) = (&exchange, &edge) {
            // VSS phases use the authenticated selected-edge transcript only.
            let mut outcome = Ok(());
            // A detached cut invalidates its outbox and completion flags together.
            for purpose in RecoveryPurpose::ORDERED {
                let p = purpose.ordinal() as usize;
                let lane = match purpose {
                    RecoveryPurpose::Role => Some(&projection.progress().role),
                    _ => projection.progress().paid.as_ref().ok().and_then(|v|v.as_ref()).map(|pair| &pair[p]),
                };
                let active = lane.and_then(|v| v.publication()).map(|(i,h,_)|(i,Hash64::from_bytes(h.block)));
                for (i, flags) in self.common_public_cuts[p].iter_mut().enumerate()
                    .chain(std::iter::once((3,&mut self.ready_cuts[p]))) {
                    for flag in flags {
                        if flag.is_some_and(|id| active != Some((i,id))) { *flag = None; }
                    }
                }
            }
            let mut keep = self.edge_outbox.iter().map(|v| v.active(projection, slot)).collect::<io::Result<Vec<_>>>()?.into_iter();
            self.edge_outbox.retain(|_| keep.next().unwrap_or(false));
            for purpose in [RecoveryPurpose::Role, RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
                let p = purpose.ordinal() as usize;
                let step = session.publish(purpose, &key, &storage, &mut self.common_public_cuts[p], &mut self.ready_cuts[p], &mut self.edge_outbox);
                outcome = outcome.and(step);
            }
            (session.deadlines(), outcome.and(edge_review::observe(native, projection, status.epoch)))
        } else {
            let open = scheduled_windows();
            if self.duty_keys.as_ref().is_some_and(|w| w.isolated_generation())
                && let Some(start) = self.current_assignment
            {
                // First selected observation at or after each cut. Its elapsed
                // duration is an upper bound, even if no exchange ever finished.
                for (p, window) in open.iter().enumerate() {
                    if window.is_some() { continue; }
                    let Some(stats) = self.routes.observe_cut(p) else { continue };
                    let history = self.transfer_history[p];
                    let previous = history.last_tip.unwrap_or(start.tip);
                    let interrupted = history.interrupted
                        || (previous != tip && !matches!(native.is_chain_ancestor_of(previous, tip), Ok(true)))
                        || handover_votes::current(native, tip, status.epoch).is_err();
                    let completed = self.done.iter().enumerate().filter(|(i, done)| **done && (i % 24) / 8 == p).count();
                    kaspa_core::info!(
                        "[palw-tb1-holder] VSS window observed assignment={} seat={slot} purpose={} tip={tip} blue={} daa={} import={} elapsed_ms={} exchange_cut_blue={} release_from_daa={} completed={completed} attempted={} timeouts={} missing_rows={} interrupted={interrupted}",
                        start.assignment, RecoveryPurpose::ORDERED[p].name(), head.blue_score, head.daa_score, status.epoch,
                        start.observed.elapsed().as_millis(), cuts[p].0, cuts[p].1, stats.attempted, stats.timeouts, stats.missing_rows,
                    );
                }
            }
            PollTiming::mark(timing, "common-public-phases");
            let result = self.prepare_common_public_phases(native, tip, status.epoch, &head, epoch, slot, &key, &storage);
            (open, result)
        };
        let mut closes = release_packets::Closes::default();
        if !direct_vss {
            // The release journal reopens the applicable qualification domain.
            // Only ROLE is eligible for the new relay until joint acceptance.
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
            PollTiming::route_windows(timing, head.blue_score, head.daa_score, open);
            PollTiming::mark(timing, "common-freeze-vote-release-relay");
            let freeze = self.freeze_exchange.poll(&self.root, native, (tip, status.epoch), epoch, slot, &peers,
                false, false, &self.dial_ready, &mut self.pushes.freeze[0]);
            result = result.and(freeze);
            if let Some(ballot) = &self.ballot
                && let Some((parent, import, generation)) = self.last_ballot_tip
                && (parent, import) == (tip, status.epoch)
            {
                result = result.and(timing::timed("handover_vote_exchange_us", ||
                    self.vote_exchange.poll(ballot, slot, &peers, &epoch.keys, &self.dial_ready, native,
                        (parent, import, generation), &mut self.pushes.handover)));
            }
            closes = self.current_closes(native, (tip, status.epoch), epoch, exchange.is_some())?;
            result = result.and(self.release_exchange.poll(&self.root, native, (tip, status.epoch), epoch, slot, &peers,
                false, &mut self.release_dials[0], false, &self.dial_ready, &closes.ready, &mut self.pushes.release[0]));
        }
        // A pending incoming exchange takes this poll without charging an outbound turn.
        PollTiming::mark(timing, "common-route-selection");
        self.routes.conversations.retain(&peers, &open);
        let saved = if resume_vss { self.routes.conversations.take() } else { None };
        let mut socket = None;
        let mut can_accept = incoming.is_none() && saved.is_none();
        // Try the nonblocking listener at most once after local work. An
        // accepted connection uses the sole exchange slot even on failure.
        let mut accept = |next| -> io::Result<bool> {
            if !ingress_turn.accept_after_local(next) || !std::mem::take(&mut can_accept) {
                return Ok(false);
            }
            match self.listener.accept() {
                Ok(frame) => { socket = Some(frame); Ok(true) }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
                Err(e) => Err(e),
            }
        };
        let row_available = |p: usize, dealer: usize| match &exchange {
            Some(session) => session.cross_available(p, dealer, &storage),
            None => common::cross_row_available(&self.root, epoch, RecoveryPurpose::ORDERED[p], dealer, slot, &storage),
        };
        // The selector charged the purpose turn when opening the socket.
        // A completion resumes that route only; never advance its cursor
        // again, overwrite a fresh inbound request, or fabricate a done bit.
        self.routes.dials.retain(|(i, _), peer, addr| {
            peer > slot && i % 4 == peer && peers[peer] == addr && !self.done[i] && open[i % 24 / 8].is_some()
        });
        let connected = if incoming.is_none() && saved.is_none() { self.routes.dials.take(|_| true) } else { None };
        // A continuation whose original route was discarded must not
        // start a new dial on the turn borrowed from independent work.
        if resume_vss && connected.is_none() && saved.is_none() { return result; }
        let next = if saved.is_some() {
            None
        } else if let Some(dial) = &connected {
            Some(dial.key.0)
        } else if incoming.is_none() {
            self.routes.select(Instant::now(), slot, &self.done, open, row_available, || accept(None))?
        } else {
            None
        };
        accept(next)?;
        let timeout = dealer_routes::SOCKET_TIMEOUT;
        let mut progress = None;
        let mut written = 0;
        let resumed_route = saved.is_some();
        let (mut inbound, header, index) = if let Some(item) = saved {
            if item.tip != tip && !native.is_chain_ancestor_of(item.tip, tip).map_err(io::Error::other)? {
                return result;
            }
            written = item.written;
            progress = item.progress;
            (Some(item.stream), item.header, item.index)
        } else if let Some((stream,h)) = incoming {
            PollTiming::mark(timing, "common-ingress-pending");
            (Some(stream),h,None)
        } else if let Some((stream, h, material)) = socket {
            PollTiming::mark(timing, "common-ingress-late");
            if let Some(body) = material {
                return result.and(self.minimal_review.as_mut().ok_or(io::ErrorKind::PermissionDenied)?
                    .receive(native, tip, status.epoch, &h, stream, body));
            }
            (Some(stream), h, None)
        } else if let Some(i) = next {
            let peer = i % 4;
            let (sender, recipient) = if i % 8 < 4 { (slot, peer) } else { (peer, slot) };
            let h = [((i % 24) / 8) as u8, sender as u8, recipient as u8, (i / 24) as u8];
            (None, h, Some(i))
        } else {
            return result;
        };
        if &header == channel_recovery::TAG {
            let stream = inbound.take().ok_or(io::ErrorKind::WouldBlock)?;
            return result.and(self.openings.serve(native, tip, status.epoch, &self.root, &self.settings, stream));
        }
        if gc2::handles(&header) {
            let stream = inbound.take().ok_or(io::ErrorKind::WouldBlock)?;
            return result.and(self.gc2.receive(native, (tip, status.epoch), &self.root, &self.settings, &header, stream));
        }
        if self.schedule.enabled() && &header == schedule::TAG {
            let stream = inbound.take().ok_or(io::ErrorKind::WouldBlock)?;
            return result.and(self.schedule.receive(native, tip, status.epoch, &self.root, stream));
        }
        if &header == fast_cycle::TAG {
            let stream = inbound.take().ok_or(io::ErrorKind::WouldBlock)?;
            return self.fast_cycle.as_mut().ok_or_else(||io::Error::new(io::ErrorKind::WouldBlock,"resident cycle is not configured"))?
                .receive(native,tip,status.epoch,&self.settings,stream);
        }
        if &header == fast_cycle::LEASE_TAG {
            let stream = inbound.take().ok_or(io::ErrorKind::WouldBlock)?;
            return self.fast_cycle.as_mut().ok_or_else(||io::Error::new(io::ErrorKind::WouldBlock,"resident lease worker is not configured"))?
                .receive_lease(native,tip,status.epoch,stream);
        }
        if let Some(stream) = inbound.as_mut() {
            if &header == release_packets::ORIGINAL_TAG || &header == freeze_votes::ORIGINAL_TAG {
                return result.and(self.receive_original_packet(native, (tip, status.epoch), stream, &header == freeze_votes::ORIGINAL_TAG));
            }
            if &header == release_packets::TAG {
                return result.and(release_packets::receive(stream,&self.root,native,(tip,status.epoch),epoch,slot,false,|p| closes.get(p)));
            }
            if &header == freeze_votes::TAG {
                return result.and(self.freeze_exchange.receive(stream, &self.root, (tip,status.epoch), epoch.assignment, slot,
                    &epoch.keys, check_round));
            }
            if &header == handover_votes::TAG {
                let Some((parent, import, generation)) = self.last_ballot_tip else {
                    return Err(io::ErrorKind::WouldBlock.into());
                };
                let ballot = self.ballot.as_ref().filter(|_| (tip, status.epoch) == (parent, import))
                    .ok_or_else(|| io::Error::other("no current predecessor ballot"))?;
                return result.and(self.vote_exchange.handle_body(stream, ballot, slot, &epoch.keys, ||
                    Self::ballot_current(native, tip, status.epoch, generation, ballot.statement.deadline_exclusive_daa)));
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
            || open[p].is_none()
        {
            return Err(io::Error::other("invalid or closed successor dealer route"));
        }
        let peer = if sender == slot { r } else { sender };
        // An untrusted duplicate header must never evict a live session.
        if self.routes.conversations.busy(peer) { return result; }
        let purpose = RecoveryPurpose::ORDERED[p];
        if let Some(dial) = &connected {
            let (_, original_tip) = dial.key;
            if original_tip != tip && !native.is_chain_ancestor_of(original_tip, tip).map_err(io::Error::other)? {
                return Ok(());
            }
            if phase > 0 && sender == slot && phase - 1 != slot && !row_available(p, phase - 1)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        PollTiming::mark(timing, "vss-channel-opening");
        let opening = |seat| self.common_channel(native, epoch, purpose, seat, (tip, status.epoch), peers, slot);
        let keys = [opening(sender)?, opening(r)?];
        if let Some(i) = index && connected.is_none() && !resumed_route {
            // No work, key or journal goes to the connector. The next poll
            // opens a fresh session and independently resolves this route.
            current()?;
            PollTiming::mark(timing, "vss-outbound-connect");
            let peer = i % 4;
            self.routes.dials.start((i, tip), peer, peers[peer], timeout, self.dial_ready.clone())?;
            self.routes.connecting(p);
            return result;
        }
        let local = ml_dsa_87::generate_key_pair(read_key(&self.root.join(format!("common-87-keys/common-channel-{}-87.seed", purpose.name())))?);
        let Some(stream) = dealer_routes::current_stream(inbound, current, || {
            let dial = connected.ok_or(io::ErrorKind::NotConnected)?;
            self.routes.socket_result(index, dial.stream(timeout))
        })? else { return result };
        let mut stream = stream.cooperative();
        if index.is_some() {
            while written < header.len() {
                current()?;
                match self.routes.socket_result(index, stream.write(&header[written..])) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => written += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        self.routes.conversations.put(peer, conversations::Pending {
                            tip, address: peers[peer], header, index, written, stream, progress,
                        });
                        return result;
                    }
                    Err(e) => return Err(e),
                }
            }
            stream.request_sent();
            current()?;
        }
        PollTiming::mark(timing, match (index.is_some(), purpose) {
            (true, RecoveryPurpose::Exec) => "vss-exec-outbound",
            (true, RecoveryPurpose::Panel) => "vss-panel-outbound",
            (true, RecoveryPurpose::Role) => "vss-role-outbound",
            (false, RecoveryPurpose::Exec) => "vss-exec-inbound",
            (false, RecoveryPurpose::Panel) => "vss-panel-inbound",
            (false, RecoveryPurpose::Role) => "vss-role-inbound",
        });
        // A descendant may arrive while the peer is sending. Revalidate
        // the original assignment and both exclusive cuts on that branch.
        // A stale or closed observation cannot acknowledge a new receipt.
        let live_route = || {
            let now = native.get_sink();
            if now != tip {
                let header = native.get_header(now).map_err(io::Error::other)?;
                if header.hash != now || header.blue_score >= cuts[p].0 || header.daa_score >= cuts[p].1
                    || !native.is_chain_ancestor_of(tip, now).map_err(io::Error::other)?
                    || !matches!(native.palw_tb1_role_source(now)?, Some(RoleSource::Common(ref next))
                        if next.assignment == epoch.assignment && next.activated_at == epoch.activated_at)
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
            handover_votes::current(native, now, status.epoch)
        };
        let check = || if exchange.is_some() { current() } else { live_route() };
        let next = {
            let mut guarded = super::vss_exchange::Guarded { stream: &mut stream, current: &check };
            let mut socket = self.routes.socket(index, &mut guarded);
            if let Some(session) = &exchange {
                session.advance_transfer(p, phase.checked_sub(1), sender, r, keys, &local, &storage, &mut socket, progress)?
            } else {
                common::advance_transfer(
                    &self.root, epoch, purpose, phase.checked_sub(1), sender, r, slot, keys, &local, &storage,
                    &mut socket, &live_route, progress,
                )?
            }
        };
        if next.is_some() {
            self.routes.conversations.put(peer, conversations::Pending {
                tip, address: peers[peer], header, index, written, stream, progress: next,
            });
            return result;
        }
        check()?;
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
                let within_window = if exchange.is_some() {
                    completion_tip == tip && open[p].is_some()
                } else {
                    completion.blue_score < schedule.vss_and_freeze_blue[0] && completion.daa_score < schedule.release_from_daa
                };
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

    fn current_closes(
        &mut self, native: &dyn ConsensusApi, (tip, import): (Hash64, u64),
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        selected_edge: bool,
    ) -> io::Result<release_packets::Closes> {
        if epoch.direct_initial() || (selected_edge && !epoch.has_selected_joint()) {
            Ok(release_packets::Closes::role_only(self.publication_close(native, tip, epoch, RecoveryPurpose::Role)?))
        } else {
            self.relay_closes(native, (tip, import), epoch, false)
        }
    }

    fn common_channel(&self, native: &dyn ConsensusApi,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        purpose: RecoveryPurpose, seat: usize, view: (Hash64, u64), peers: [SocketAddr; 4], local: usize,
    ) -> io::Result<ml_dsa_87::MLDSA87VerificationKey> {
        use kaspa_consensus_core::{errors::consensus::ConsensusError, palw_tb1::common_keys::channel_commitment};
        let channels = epoch.channels.get(seat).ok_or(io::ErrorKind::InvalidInput)?;
        let commitment = channels[purpose.ordinal() as usize];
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
        let query = channel_recovery::Query {
            assignment: epoch.assignment, seat: seat as u8, purpose: purpose.ordinal() as u8, commitment,
            block: epoch.key_blocks[seat],
        };
        let Some(key) = channel_recovery::read_role(native, view.0, query, &epoch.keys[seat], channels)? else {
            if self.settings.recovers_channels() {
                handover_votes::current(native, view.0, view.1)?;
                if self.settings.request_channel(query, view.1, peers, local)? {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
            return Err(io::Error::other(ConsensusError::BlockNotFound(query.block)));
        };
        handover_votes::current(native, view.0, view.1)?;
        retain_once(&self.root, &cache, &key)?;
        handover_votes::current(native, view.0, view.1)?;
        Ok(ml_dsa_87::MLDSA87VerificationKey::new(key))
    }

    fn prepare_common_public_phases(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64, head: &kaspa_consensus_core::header::Header,
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch, slot: usize,
        key: &ml_dsa_87::MLDSA87KeyPair, storage: &[u8;32],
    ) -> io::Result<()> {
        use misaka_palw_remote::tb1_exposure::successor_dealer::common;
        let current = || handover_votes::current(native, tip, import_epoch);
        let mut error = None;
        for (i,purpose) in RecoveryPurpose::ORDERED.into_iter().enumerate() {
            if !epoch.permits_scheduled_purpose(purpose) { continue; }
            let scores = epoch.plan.rounds[i].vss_and_freeze_blue;
            if let Some(phase) = scores[..4].windows(2).position(|w| (w[0]..w[1]).contains(&head.blue_score)) {
                for dealer in 0..4 {
                    let prior = &mut self.common_public_cuts[i][phase][dealer];
                    if prior.is_some_and(|point| native.is_chain_ancestor_of(point, tip).unwrap_or(false)) { continue; }
                    match common::correction::prepare_packets_checked(native,tip,head.blue_score,&self.root,epoch,purpose,dealer,slot,key,storage,current) {
                        Ok(()) => *prior = Some(tip),
                        Err(e) => { error.get_or_insert(e); }
                    }
                }
                continue;
            }
            if !(scores[3]..scores[4]).contains(&head.blue_score) { continue; }
            let root = &self.root;
            let cuts = &mut self.ready_cuts[i];
            for first in [0, 2] {
                let mut pending = [false; 2];
                for (offset, run) in pending.iter_mut().enumerate() {
                    *run = match cuts[first + offset] {
                        Some(done) => !native.is_chain_ancestor_of(done, tip).map_err(io::Error::other)?,
                        None => true,
                    };
                }
                if !pending.contains(&true) { continue; }
                current()?;
                let pair = ready_pairs::prepare(pending, |offset| {
                    common::prepare_ready(native, tip, root, epoch, purpose, first + offset, slot, storage)
                });
                ready_pairs::publish(pair, current, |offset, result| {
                    let dealer = first + offset;
                    match result {
                        Ok(Some(ready)) => match ready.publish(key, current) {
                            Ok(()) => cuts[dealer] = Some(tip),
                            Err(e) => { error.get_or_insert(e); }
                        },
                        Ok(None) => (),
                        Err(e) => { error.get_or_insert(e); }
                    }
                    Ok(())
                })?;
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
    fn isolated_relay_rechecks_the_candidate_even_on_the_same_selected_parent() {
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Ledger { candidate: u64, moved: bool, generation: AtomicU64 }
        impl ConsensusApi for Ledger {
            fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(11) }
            fn pruning_import_status(&self) -> Result<(kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                    kaspa_consensus_core::errors::pruning::PruningImportError> {
                Ok((Default::default(), true))
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
            fn get_virtual_daa_score(&self) -> u64 { 315 }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.generation.load(Ordering::SeqCst)) }
            fn palw_tb1_candidate_clock(&self, _tip: Hash64) -> io::Result<(u64, u64)> {
                if self.moved { self.generation.fetch_add(1, Ordering::SeqCst); }
                Ok((600, self.candidate))
            }
        }
        for (candidate, moved, open) in [(315, false, true), (316, false, false), (315, true, false)] {
            let ledger = Ledger { candidate, moved, generation: AtomicU64::new(9) };
            let import = ledger.pruning_import_status().unwrap().0.epoch;
            let check = || Exchange::handover_view(&ledger, ledger.get_sink(), import, 316);
            let mut wire = Vec::new();
            assert_eq!(write_checked_frame(&mut wire, [b"SRP1".as_slice(), b"body"], check).is_ok(), open);
            if open { assert_eq!(wire.as_slice(), b"SRP1body"); } else { assert!(wire.is_empty()); }
        }
        // A different candidate above the same parent invalidates the cached
        // review, even when its DAA and import epoch are unchanged.
        let ledger = Ledger { candidate: 315, moved: false, generation: AtomicU64::new(9) };
        let import = ledger.pruning_import_status().unwrap().0.epoch;
        let check = || Exchange::ballot_current(&ledger, ledger.get_sink(), import, 9, 316);
        assert!(check().is_ok());
        ledger.generation.store(10, Ordering::SeqCst);
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn stable_import_does_not_authorize_a_handover_frame_during_transitional_ibd() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Ledger(AtomicBool);
        impl ConsensusApi for Ledger {
            fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(11) }
            fn pruning_import_status(&self) -> Result<(kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                    kaspa_consensus_core::errors::pruning::PruningImportError> {
                Ok((Default::default(), true))
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool { self.0.load(Ordering::SeqCst) }
            fn get_virtual_daa_score(&self) -> u64 { 315 }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(9) }
            fn palw_tb1_candidate_clock(&self, _tip: Hash64) -> io::Result<(u64, u64)> {
                self.0.store(true, Ordering::SeqCst);
                Ok((600, 315))
            }
        }
        let ledger = Ledger(AtomicBool::new(false));
        let import = ledger.pruning_import_status().unwrap().0.epoch;
        let check = || Exchange::ballot_current(&ledger, ledger.get_sink(), import, 9, 316);
        let mut wire = Vec::new();
        let error = write_checked_frame(&mut wire, [b"HCV1".as_slice(), b"body"], check).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(wire.is_empty());
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn enrollment_requires_three_distinct_remote_routes() {
        let id = Hash64::from_u64_word;
        let routes = |ip: [u8; 4], count: u16| Settings::Follow(CommonPeers {
            listen: SocketAddr::from(([0, 0, 0, 0], 9100)),
            legacy_journal_slot: None,
            require_enrollment_tcp: false,
            recover_channel_openings: false,
            missing_channels: Default::default(),
            endpoints: (1..=count).map(|n| (id(u64::from(n)), SocketAddr::from((ip, 9100 + n)))).collect(),
        });
        assert!(routes([127,0,0,1], 3).check_enrollment_routes(id(4)).is_ok());
        assert!(routes([127,0,0,1], 2).check_enrollment_routes(id(4)).is_err());
        assert!(routes([0,0,0,0], 3).check_enrollment_routes(id(4)).is_err());
        assert!(routes([224,0,0,1], 3).check_enrollment_routes(id(4)).is_err());
    }

    #[test]
    fn standby_routes_six_rotations_and_rejects_conflicting_endpoints() {
        let keys: [[u8; 2592]; 8] = std::array::from_fn(|i| [(i + 1) as u8; 2592]);
        let addresses: [SocketAddr; 8] = std::array::from_fn(|i| SocketAddr::from(([127, 0, 0, 1], 9100 + i as u16)));
        for (i, key) in keys.iter().enumerate() {
            let local = channel_commitment(key);
            let mut directory = CommonPeers {
                listen: addresses[i],
                legacy_journal_slot: None,
                require_enrollment_tcp: false,
                recover_channel_openings: false,
                missing_channels: Default::default(),
                endpoints: keys.iter().zip(addresses).map(|(key, addr)| (channel_commitment(key), addr)).collect(),
            };
            directory.check_standby(local).unwrap();
            for generation in 0..=6 {
                let seats: [usize; 4] = std::array::from_fn(|seat| (generation + seat) % keys.len());
                let expected = seats.iter().position(|&candidate| candidate == i)
                    .map(|seat| (seat, seats.map(|index| addresses[index])));
                assert_eq!(directory.route(&seats.map(|index| keys[index]), key).unwrap(), expected);
            }
            assert!(directory.route(&[*key; 4], key).is_err());
            directory.endpoints.insert(local, addresses[(i + 1) % keys.len()]);
            assert!(directory.check_standby(local).is_err());
            directory.endpoints.remove(&local);
            directory.check_standby(local).unwrap();
            directory.endpoints.insert(channel_commitment(&keys[(i + 1) % keys.len()]), directory.listen);
            assert!(directory.check_standby(local).is_err());
            directory.endpoints.clear();
            assert!(directory.check_standby(local).is_err());
        }
    }

    #[test]
    fn same_assignment_requires_same_activation_and_import_epoch() {
        let id = Hash64::from_u64_word;
        let start = AssignmentStart { assignment: id(1), activation: id(2), tip: id(3), import_epoch: 4, observed: Instant::now() };
        assert!(start.matches(id(1), id(2), 4));
        assert!(!start.matches(id(1), id(5), 4));
        assert!(!start.matches(id(1), id(2), 5));
        assert!(!start.matches(id(6), id(2), 4));
    }

    #[test]
    fn selected_key_follows_seat_rotation_and_new_peer() {
        let keys = [[1; 2592], [2; 2592], [3; 2592], [4; 2592], [5; 2592]];
        let addresses = [9101, 9102, 9103, 9104, 9105].map(|port| SocketAddr::from(([127, 0, 0, 1], port)));
        let peers = CommonPeers {
            listen: addresses[0],
            legacy_journal_slot: None,
            require_enrollment_tcp: false,
            recover_channel_openings: false,
            missing_channels: Default::default(),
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
        let start = super::AssignmentStart { activation: id(3), assignment: id(1), tip: id(2), import_epoch: 4, observed: super::Instant::now() };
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
