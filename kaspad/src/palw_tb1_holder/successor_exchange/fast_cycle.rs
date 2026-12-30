//! The ordinary resident holder's finite repeated-cycle worker. Native accepted
//! leases, queues and cuts drive progress; no per-cycle process is launched.
mod authority;
mod clock;
mod dispatch;
mod continuation;
mod duty_window;
use duty_window::DutyWindow;
mod jobs;
mod leases;
pub(super) const LEASE_TAG: &[u8;4] = leases::TAG;
pub(super) use jobs::{JobPacket, ready as job_packet_ready};
pub(super) use leases::LeasePacket;
/// Select the observation source before deciding whether the contract
/// actually admits a Job. INDEPENDENT remains restricted to its manifest.
/// A future resident cut must be inspected on the child even when its
/// selected parent is still on an older contract.
pub(super) fn uses_intake_clock(params: &Params) -> bool {
    params.is_paid_devnet() || has_resident_cut(params)
}

// A scheduled V3 cut closes even a V1 Lease for new intake. This is
// independent of eligibility for Devnet-only V2 and of V1 journal encoding.
pub(super) fn has_resident_cut(params: &Params) -> bool {
    params.palw_resident_service_v3.is_some_and(|at| at != u64::MAX)
}

mod progress;
mod publication;
mod round_window;
mod round_route;
use round_window::Stage;
mod turns;
mod transfer_order;
use super::{Settings, TimedStream, channel_recovery::Query as ChannelQuery, funding::bounded_packet, read_configuration, read_key, retain_once};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    errors::consensus::ConsensusError,
    palw_fast_final600::cycle::CycleLeaseV1,
    palw_fast_worker_v1::{self as view, CycleSnapshotV1, FastCycleSnapshotV1, RoundSnapshotV1},
    palw_tb1::{
        common_keys::channel_commitment,
        fast_cycle_vss as crypto,
        rebootstrap::RecoveryPurpose,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair, MLDSA87VerificationKey};
use misaka_palw_remote::tb1_exposure::successor_dealer::common::fast_cycle::{DealerCustody, DealerPlan};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use misaka_palw_remote::tb1_exposure::resident_authority::successor_generation;
pub(super) const TAG: &[u8; 4] = b"FCP1";
pub(super) const CONSENT_LIMIT: usize = leases::MAX_CONSENT;
const ROUTE_BYTES: usize = 140;

/// Only framing. The ordinary receiver still checks the exact signed round
/// and the selected seat before processing either side of the exchange.
pub(super) fn request_extent(body: &[u8]) -> usize {
    ROUTE_BYTES + if body.get(ROUTE_BYTES - 1) == Some(&publication::SHORT_ROUTE) {
        publication::VOTE_BYTES
    } else { 0 }
}
// Only this public route contains a complete signed packet before
// any interaction. Ordinary dealer prefixes still need a live handshake.
pub(super) fn buffered_vote(body: &[u8]) -> bool {
    body.len() == ROUTE_BYTES + publication::VOTE_BYTES
        && body[ROUTE_BYTES - 1] == publication::SHORT_ROUTE
}

fn bad(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}
#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
struct Route {
    lease: Hash64,
    sequence: u64,
    purpose: u8,
    round: Hash64,
    sender: u8,
    recipient: u8,
    cross: u8,
}
impl Route {
    fn id(&self) -> io::Result<Hash64> {
        Ok(digest(&borsh::to_vec(self)?))
    }
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Pending {
    pub lease: Hash64,
    pub sequence: u64,
    pub round: Hash64,
    pub action: Hash64,
    pub name: String,
    pub payload: Vec<u8>,
}
// Only read_role's explicit absence permits a request. Keep independent
// scheduling separate from the result of the request itself.
fn resolve_channel(
    read: io::Result<Option<[u8; 2592]>>,
    query: ChannelQuery,
    independent: bool,
    defer: impl FnOnce(io::Error) -> io::Result<()>,
    request: impl FnOnce(ChannelQuery) -> io::Result<bool>,
) -> io::Result<Option<[u8; 2592]>> {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1;
    match read {
        Ok(Some(key)) => Ok(Some(key)),
        Ok(None) => {
            if request(query)? || independent {
                Ok(None)
            } else {
                Err(io::Error::other(ConsensusError::BlockNotFound(query.block)))
            }
        }
        Err(error) if independent && error.kind() == io::ErrorKind::WouldBlock => {
            if matches!(error.get_ref().and_then(|e| e.downcast_ref::<ConsensusError>()),
                Some(ConsensusError::History(HistoryReadV1::GenerationChanged, _))) {
                return Err(error);
            }
            defer(error)?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

struct ActiveWorker {
    params: Params,
    root: PathBuf,
    authority: authority::Authority,
    jobs: Option<jobs::JobSource>,
    leases: Option<leases::LeaseSource>,
    key: MLDSA87KeyPair,
    storage: zeroize::Zeroizing<[u8; 32]>,
    last_lease: Option<Hash64>,
    turns: turns::Turns,
    next_route: usize,
    last_packet: Option<Hash64>,
    outbox_count: usize,
    last_selection: Option<(Hash64, u64)>,
    pending: BTreeMap<Hash64, Pending>,
    private_attempts: BTreeMap<Hash64, Instant>,
    dials: super::dial::Dials<continuation::Private>,
    sessions: continuation::Sessions,
    wake: super::dial::Wake,
    short_replies: super::response::Replies<publication::ShortReply>,
}
/// Validate the declared public authorities, without installing mandates,
/// registering fee inputs or reading any private signing material.
pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<()> {
    let Some((authority, key)) = authority::Authority::read_policy(root, params)? else {
        for name in ["resident-job-template-v1.borsh", "resident-job-template-v2.borsh", "resident-job-order-v1.json", "resident-cycle-lease-policy-v1.json"] {
            if root.join(name).try_exists()? {
                return Err(bad("Job or Lease lacks a resident cycle authority"));
            }
        }
        return Ok(());
    };
    jobs::JobSource::read_authority(root, params, &authority)?;
    leases::LeaseSource::read_authority(root, params, &key)?;
    jobs::planned_sources(root, params)?;
    Ok(())
}

impl ActiveWorker {
    pub fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        if bounded_packet(&root.join("fast-cycle-worker-policy-v1.json"), 65536)?.is_none() {
            return Ok(None);
        }
        let key = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
        let mut authority =
            authority::Authority::open(root, params, &key.verification_key)?.ok_or_else(|| bad("missing cycle worker policy"))?;
        let jobs = jobs::JobSource::open(root, params, &mut authority)?;
        let leases = leases::LeaseSource::open(root, params, &key.verification_key)?;
        let storage = zeroize::Zeroizing::new(read_key(&root.join("common-87-keys/storage.key"))?);
        let mut worker = Self {
            params: params.clone(),
            root: root.into(),
            authority,
            jobs,
            leases,
            key,
            storage,
            last_lease: None,
            turns: Default::default(),
            next_route: 0,
            last_packet: None,
            outbox_count: 0,
            last_selection: None,
            pending: BTreeMap::new(),
            private_attempts: BTreeMap::new(),
            short_replies: Default::default(),
            dials: Default::default(),
            sessions: Default::default(),
            wake: Default::default(),
        };
        worker.restore_outbox()?;
        Ok(Some(worker))
    }
    fn seat(&self, snapshot: &FastCycleSnapshotV1) -> Option<usize> {
        snapshot.holder_keys.iter().position(|k| k.as_slice() == self.key.verification_key.as_slice())
    }
    fn peers(&self, settings: &Settings, snapshot: &FastCycleSnapshotV1, seat: usize) -> io::Result<[SocketAddr; 4]> {
        let peers = match settings {
            Settings::Pinned(p) if p.successor == snapshot.lease.lease.role_assignment && p.slot == seat => p.peers,
            Settings::Follow(p) => {
                p.route(&snapshot.holder_keys, self.key.verification_key.as_slice())?
                    .filter(|r| r.0 == seat)
                    .ok_or_else(|| bad("cycle peer route differs from original operational key"))?
                    .1
            }
            _ => return Err(bad("cycle lease has no authorized local peer route")),
        };
        super::check_peers(&peers)?;
        Ok(peers)
    }
    fn channels(
        &self, native: &dyn ConsensusApi, settings: &Settings, snapshot: &FastCycleSnapshotV1, purpose: usize,
    ) -> io::Result<Option<[[u8; 2592]; 4]>> {
        self.channels_from(native, settings, snapshot, purpose, turns::OpeningTurn::default(), Err)
    }
    fn channels_from(
        &self, native: &dyn ConsensusApi, settings: &Settings, snapshot: &FastCycleSnapshotV1, purpose: usize,
        turn: turns::OpeningTurn, mut defer: impl FnMut(io::Error) -> io::Result<()>,
    ) -> io::Result<Option<[[u8; 2592]; 4]>> {
        if purpose >= snapshot.channel_commitments[0].len() {
            return Err(bad("cycle channel purpose outside original lease"));
        }
        let keys = turn.load(|seat| {
            let commitment = snapshot.channel_commitments[seat][purpose];
            let cache = format!("channel-{commitment}.pub");
            let bytes = match read_configuration(&self.root.join(&cache)) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let query = ChannelQuery {
                        assignment: snapshot.lease.lease.role_assignment,
                        seat: seat as u8,
                        purpose: purpose as u8,
                        commitment,
                        block: snapshot.key_blocks[seat],
                    };
                    let read = super::channel_recovery::read_role(
                        native, snapshot.tip, query, &snapshot.holder_keys[seat], &snapshot.channel_commitments[seat],
                    );
                    let Some(key) = resolve_channel(read, query, snapshot.lease.lease.independent(), &mut defer, |q| {
                        // Only the lease's original roster supplies destinations.
                        let local = self.seat(snapshot).ok_or_else(|| bad("lost original cycle seat"))?;
                        let peers = self.peers(settings, snapshot, local)?;
                        view::current(native, snapshot.tip, snapshot.import_epoch)?;
                        settings.request_channel(q, snapshot.import_epoch, peers, local)
                    })? else {
                        kaspa_core::debug!("[palw-tb1-holder] waiting for channel opening {} seat={seat} purpose={purpose}", query.block);
                        return Ok(None);
                    };
                    view::current(native, snapshot.tip, snapshot.import_epoch)?;
                    retain_once(&self.root, &cache, &key)?;
                    key
                }
                Err(e) => return Err(e),
            };
            if channel_commitment(&bytes) != commitment {
                return Err(bad("new cycle channel differs from native consent"));
            }
            Ok(Some(bytes))
        })?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        Ok(keys)
    }
    fn custody<'a>(
        root: &Path,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &'a RoundSnapshotV1,
        seat: usize,
        roster: &'a [MLDSA87VerificationKey; 4],
        channels: &'a [[u8; 2592]; 4],
        storage: &[u8; 32],
    ) -> io::Result<DealerCustody<'a>> {
        let plan = DealerPlan {
            lease: snapshot.lease.id(),
            review_claim: cycle.review.as_ref().map(|s| s.claim),
            round: &round.round,
            phases_ms: cycle.phases_ms,
            roster_keys: roster,
            channel_keys: channels,
        };
        if snapshot.clock.0 <= cycle.phases_ms[1] {
            DealerCustody::prepare(root, &plan, seat, snapshot.clock, storage)
        } else {
            DealerCustody::resume(root, &plan, seat, storage)
        }
    }
    fn poll(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, settings: &Settings,
        discovered: Option<io::Result<Vec<kaspa_consensus_core::palw_state_v2::fast_cycle::FastCycleLeaseReceipt>>>,
    ) -> io::Result<()> {
        self.reconcile_selection(native, tip, epoch)?;
        // This cache only throttles retries. The durable route action debit
        // remains authoritative across handovers, restarts and branch changes.
        self.private_attempts.retain(|_, at| at.elapsed() < Duration::from_secs(2));
        let leases = match discovered {
            Some(result) => result?,
            None => view::discover(native, tip, epoch)?,
        };
        let candidate_daa = native.get_virtual_daa_score();
        view::current(native, tip, epoch)?;
        let authority = &self.authority.terms;
        let reserved = self.authority.reserved_leases();
        let selected: std::collections::BTreeSet<_> = leases
            .iter()
            .filter(|r| {
                round_window::service_turn(
                    candidate_daa,
                    r.lease.original_service_until_exclusive_daa,
                    r.lease.first_sequence..r.lease.end_sequence_exclusive,
                    authority.first_sequence..authority.end_sequence_exclusive,
                ) && r.profile.id() == authority.profile
                    && r.lease.operational_keys.contains(&kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment(
                        self.key.verification_key.as_ref(),
                    ))
            })
            .map(|row| row.id())
            .filter(|lease| reserved.len() < authority.maximum_leases as usize || reserved.contains(lease))
            .collect();
        self.turns.retain(&selected);
        // Retire stale replies without materializing a new history view.
        let _ = self.short_replies.take_if(|key| key.epoch != epoch || !selected.contains(&key.route.lease));
        self.dials.retain(|k, _, _| k.import == epoch && selected.contains(&k.route.lease));
        // Selection here is only a cheap eviction filter. A parked
        // resident connection still has to reopen its exact route and
        // establish ancestry before any bytes can move.
        self.sessions.retain_selected(Instant::now(), tip, epoch, &selected);
        // One existing conversation and one ordinary scheduling turn.
        // A slow peer never monopolizes subsequent cycle preparation.
        let resumed = match self.sessions.take(|k| k.import == epoch && selected.contains(&k.route.lease)) {
            Some(source) => self.resume_private(native, tip, epoch, settings, source, &mut continuation::DialTurn::default()),
            None => Ok(()),
        };
        let scheduled = if let Some(connected) = self.dials.take(|_| true) {
            let round = connected.key.route.round;
            let mut turn = continuation::DialTurn::default();
            let dial = self.resume_private(native, tip, epoch, settings, continuation::Source::Dial(connected), &mut turn);
            turn.finish(dial, || view::current(native, tip, epoch), || {
                self.poll_selected(native, tip, epoch, settings, &selected, Some(round))
            })
        } else {
            self.poll_selected(native, tip, epoch, settings, &selected, None).map(|_| ())
        };
        turns::combine([resumed, scheduled])
    }

    fn poll_selected(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        selected: &std::collections::BTreeSet<Hash64>,
        excluded: Option<Hash64>,
    ) -> io::Result<bool> {
        let mut last = self.last_lease;
        let mut reads = turns::LeaseReads::default();
        let mut windows = turns::LeaseReads::default();
        let mut acted = false;
        let result = turns::visit(selected, &mut last, |lease| {
            let snapshot = view::read_for_poll(native, &self.params, tip, epoch, lease);
            acted = reads.probe(snapshot, || view::current(native, tip, epoch), |snapshot| {
                self.poll_lease(native, settings, lease, snapshot.as_ref(), &mut windows, excluded)
            })?;
            // The dial already used one lookup. Give only one more lease
            // and one different round a chance, even if they are idle.
            Ok(acted || excluded.is_some())
        });
        self.last_lease = last;
        turns::combine([result, reads.finish(), windows.finish()])?;
        Ok(acted)
    }

    fn poll_lease(
        &mut self,
        native: &dyn ConsensusApi,
        settings: &Settings,
        lease: Hash64,
        snapshot: Option<&FastCycleSnapshotV1>,
        windows: &mut turns::LeaseReads,
        excluded: Option<Hash64>,
    ) -> io::Result<bool> {
        let Some((snapshot, seat)) = snapshot.and_then(|s| self.seat(s).map(|seat| (s, seat))) else {
            let _ = self.short_replies.take_if(|key| key.route.lease == lease);
            return Ok(false);
        };
        settings.observe_cycle_channels(snapshot);
        // Consume only replies for this selected lease; reuse its bounded
        // history read for both the vote and the normal publication turn.
        self.finish_short(native, snapshot, seat)?;
        // The dispatcher alone retires accepted or expired native packets.
        // Review publication continues beyond the Ready preparation boundary.
        let candidate_daa = native.get_virtual_daa_score();
        let rounds: Vec<_> = snapshot
            .cycles
            .iter()
            .flat_map(|c| c.rounds.iter().enumerate().map(move |(p, r)| (c, p, r)))
            // Starting a private exchange always needs a fresh attempt.
            // Already-connected work resumes separately against its debit.
            .filter(|(c, _, _)| snapshot.clock.0 > c.phases_ms[1] || candidate_daa < self.authority.terms.expires_daa)
            .filter(|(c, _, _)| c.review.is_none_or(|s| candidate_daa < s.original_deadline_daa))
            .filter(|(c, _, r)| Stage::selected(&self.authority, snapshot, c, r).is_some())
            .collect();
        let candidates = || rounds.iter().map(|(cycle, _, round)| {
            let obligation = round.freeze.is_some() || cycle.review.is_some() || cycle.queue.is_some() || !cycle.offers.is_empty();
            (round.round.id(), obligation)
        });
        let first = match excluded {
            Some(id) => self.turns.select_available(lease, candidates(), |i| rounds[i].2.round.id() != id),
            None => self.turns.select(lease, candidates()),
        };
        let Some(first) = first else { return Ok(false) };
        let peers = self.peers(settings, snapshot, seat)?;
        // An idle round must not take the sole transfer opportunity from a
        // different round. Probe at most one other candidate. No retry after
        // reserving a fresh duty, signing, sending or an ambiguous error.
        let mut candidate = first;
        for attempt in 0..2 {
            let (index, id, route) = candidate;
            let (cycle, purpose, round) = rounds[index];
            // A missing Original view is specific to this frozen PANEL.
            // Only a read wait before a peer request or a debit may yield.
            let mut missing_channels = false;
            let read = DutyWindow::read(native, snapshot, cycle, round, &self.authority);
            let current = || view::current(native, snapshot.tip, snapshot.import_epoch);
            let acted = windows.probe_with_reads(read, current, |window, reads| {
                if !window.open(native)? { return Ok(false); }
                let turn = if snapshot.lease.lease.independent() && settings.recovers_channels() {
                    self.turns.next_opening(lease, purpose)?
                } else {
                    turns::OpeningTurn::default()
                };
                let Some(keys) = self.channels_from(native, settings, snapshot, purpose, turn, |wait| reads.defer(wait, current))? else {
                    missing_channels = true;
                    return Ok(false);
                };
                self.next_route = route;
                let result = self.poll_round(native, snapshot, cycle, purpose, round, seat, &peers, &keys, *window);
                // Keep an independent routing cursor even on peer failure.
                self.turns.advance(lease, id, self.next_route);
                Ok(result? || !snapshot.lease.lease.independent())
            })?;
            if acted { return Ok(true); }
            if excluded.is_some() || attempt == 1 {
                break;
            }
            view::current(native, snapshot.tip, snapshot.import_epoch)?;
            // A missing channel applies to every round of that purpose.
            let Some(other) = self.turns.select_available(lease, candidates(), |i| {
                i != index && (!missing_channels || rounds[i].1 != purpose)
            }) else { break };
            candidate = other;
        }
        Ok(false)
    }

    fn poll_round(
        &mut self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        purpose: usize,
        round: &RoundSnapshotV1,
        seat: usize,
        peers: &[SocketAddr; 4],
        channels: &[[u8; 2592]; 4],
        window: DutyWindow,
    ) -> io::Result<bool> {
        let (tip, epoch, lease) = (snapshot.tip, snapshot.import_epoch, snapshot.lease.id());
        let claim = cycle.review.as_ref().map(|s| s.claim);
        let reserved = self.authority.has_round_slot(lease, claim, &round.round);
        let Some(daa) = window.candidate(native)? else { return Ok(false) };
        if snapshot.clock.0 <= cycle.phases_ms[1] && daa >= self.authority.terms.expires_daa { return Ok(false); }
        self.authority.round(&self.root, daa, lease, claim, &round.round)?;
        let roster = snapshot.holder_keys.map(MLDSA87VerificationKey::new);
        let custody = Self::custody(&self.root, snapshot, cycle, round, seat, &roster, channels, &self.storage)?;
        if snapshot.clock.0 <= cycle.phases_ms[1] {
            let mut routes = Vec::new();
            for phase in 0..5 {
                for peer in seat + 1..4 {
                    for incoming in [false, true] {
                        routes.push(Route {
                            lease,
                            sequence: cycle.sequence,
                            purpose: purpose as u8,
                            round: round.round.id(),
                            sender: if incoming { peer } else { seat } as u8,
                            recipient: if incoming { seat } else { peer } as u8,
                            cross: if phase == 0 { 255 } else { phase - 1 },
                        });
                    }
                }
            }
            let independent = snapshot.lease.lease.independent();
            let mut material = [None; 4];
            let resident_pair = snapshot.lease.lease.resident() && cycle.review.is_none()
                && cycle.plan.as_ref().is_some_and(|plan| plan.is_execution());
            let order = transfer_order::probes(self.next_route, 3 - seat, resident_pair, |i| {
                self.authority.private_route_unattempted(&borsh::to_vec(&routes[i])?)
            })?;
            for at in order {
                let route = &routes[at];
                let peer = usize::from(route.sender.max(route.recipient));
                if self.dials.busy(peer) || self.sessions.waiting_for_view(peer) || self.sessions.busy(route.purpose, peer) { continue; }
                let wire = borsh::to_vec(route)?;
                let id = digest(&wire);
                if let Some(sent) = bounded_packet(&self.root.join(format!("fast-cycle-transfer-{id}")), 256)? {
                    if sent != wire {
                        return Err(bad("retained private transfer changed its route"));
                    }
                    continue;
                }
                if self.private_attempts.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                    || independent && !self.authority.private_route_available(&wire)?
                {
                    continue;
                }
                if independent && route.sender as usize == seat && route.cross < 4 {
                    // One local opening per dealer per pass. Missing rows do
                    // not spend a route attempt or delay unrelated peers.
                    let dealer = route.cross as usize;
                    let ready = match material[dealer] {
                        Some(ready) => ready,
                        None => {
                            let ready = custody.cross_source_present(dealer, &self.storage)?;
                            material[dealer] = Some(ready);
                            ready
                        }
                    };
                    if !ready { continue; }
                }
                self.next_route = at + 1;
                // Key loading, history and the durable debit precede the
                // communication window. Recheck the selected view after I/O.
                let channel = ml_dsa_87::generate_key_pair(read_key(
                    &self.root.join(format!("common-87-keys/common-channel-{}-87.seed", RecoveryPurpose::ORDERED[purpose].name())),
                )?);
                if channel.verification_key.as_slice() != channels[seat].as_slice() {
                    return Err(bad("cycle channel seed differs from accepted operational key"));
                }
                window.check(native)?;
                self.dials.preflight(peer)?;
                self.authority.private_attempt(&self.root, window.debit_daa(native)?, &wire)?;
                window.check(native)?;
                self.private_attempts.insert(id, Instant::now());
                let key = continuation::Private {
                    route: *route, tip, import: epoch, claim, vote: None, resident: snapshot.lease.lease.resident(),
                };
                self.dials.start(key, peer, peers[peer], Duration::from_secs(2), self.wake.clone())?;
                return Ok(true);
            }
            // Seat 3 only responds to inbound connections. It still needs
            // its own first custody preparation before yielding this slot.
            Ok(!reserved)
        } else if cycle.accepted.as_ref().is_some_and(|r| r.ready().is_some()) {
            // A retained, idle publication may yield the existing second
            // probe. poll_lease still pins the view and excludes legacy work.
            let work = self.poll_publication(native, snapshot, cycle, round, purpose, seat, peers, &custody, window)?;
            Ok(work.consumed_turn(reserved))
        } else {
            let packets = custody.packets(native, snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
                self.authority.packet(&self.root, window.debit_daa(native)?, round.round.id(), name, message)
            })?;
            let acted = !reserved || !packets.is_empty();
            for (name, payload) in packets {
                let action = digest(&borsh::to_vec(&(lease, cycle.sequence, round.round.id(), &name))?);
                self.retain_pending(Pending { lease, sequence: cycle.sequence, round: round.round.id(), action, name, payload })?;
            }
            Ok(acted)
        }
    }
    pub fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        mut stream: TimedStream,
    ) -> io::Result<()> {
        let mut raw = [0; ROUTE_BYTES];
        stream.read_exact(&mut raw)?;
        let route: Route = borsh::from_slice(&raw)?;
        if route.purpose > 1
            || route.sender >= 4
            || route.recipient >= 4
            || route.sender == route.recipient
            || route.cross != 255 && route.cross != publication::SHORT_ROUTE && route.cross >= 4
        {
            return Err(bad("invalid cycle private request"));
        }
        // A short vote has a fixed, public signed frame. Drain it before
        // reading the selected history. Authenticated VSS exchanges still
        // require the native route before their interactive handshake.
        let short_vote = if route.cross == publication::SHORT_ROUTE {
            let mut vote = vec![0; publication::VOTE_BYTES];
            stream.read_exact(&mut vote)?;
            Some(vote)
        } else {
            None
        };
        let snapshot = view::read_for_route(native, &self.params, tip, epoch, route.lease, route.sequence, route.purpose, route.round)?
            .ok_or_else(|| bad("private request has no accepted native lease"))?;
        let seat = self.seat(&snapshot).ok_or_else(|| bad("private request has no original local operational key"))?;
        let peers = self.peers(settings, &snapshot, seat)?;
        if ![route.sender, route.recipient].contains(&(seat as u8)) || route.sender.min(route.recipient) as usize >= seat {
            return Err(bad("cycle private request is not the original lower-seat connection"));
        }
        let peer = usize::from(route.sender.min(route.recipient));
        if short_vote.is_none() && self.sessions.busy(route.purpose, peer) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (cycle, round) = route.selected_round(snapshot.lease.id(), &snapshot.cycles)?
            .ok_or_else(|| bad("private request leaves its selected lease or full round"))?;
        let expected = if route.cross == publication::SHORT_ROUTE { Stage::Publication } else { Stage::Exchange };
        if native.get_virtual_daa_score() >= snapshot.lease.lease.original_service_until_exclusive_daa
            || Stage::selected(&self.authority, &snapshot, cycle, round) != Some(expected)
            || (expected == Stage::Publication
                && (round.short_freeze.is_some()
                    || cycle.review.is_some_and(|s| s.bounds().map_or(true, |b| snapshot.clock.0 > b[6]))))
        {
            return Err(bad("cycle private request outside its original active duty"));
        }
        let window = DutyWindow::read(native, &snapshot, cycle, round, &self.authority)?;
        window.check(native)?;
        // Authenticate a complete public vote before it can charge a
        // finite route or reserve a local round. Private traffic still
        // requires the original interactive exchange.
        if let Some(packet) = &short_vote {
            if usize::from(route.recipient) != seat || route.sender >= route.recipient {
                return Err(bad("short-freeze route changes original peer order"));
            }
            publication::check_vote(&snapshot, round, usize::from(route.sender), packet)?;
            window.check(native)?;
            // A public peer vote only needs the original holder key. Publication
            // already requires a retained slot. Validate its full binding before
            // storage, even if the historical private channel is being recovered.
            self.authority.round(&self.root, window.debit_daa(native)?, route.lease, cycle.review.as_ref().map(|s| s.claim), &round.round)?;
            window.check(native)?;
            publication::retain_checked_vote(&self.root, &snapshot, round, usize::from(route.sender), packet)?;
            window.check(native)?;
            if stream.detached_body().is_some() {
                // No outgoing attempt or local vote is required to keep a
                // verified statement from a peer who has stopped waiting.
                super::timing::sample("public_reply_expired_count", 1);
                return Ok(());
            }
        }
        if !window.fresh(native)? { return Err(io::ErrorKind::WouldBlock.into()); }
        // Sending a response or beginning a private exchange still requires
        // all original channel openings, custody and the route budget.
        let channels = self.channels(native, settings, &snapshot, route.purpose as usize)?.ok_or(io::ErrorKind::WouldBlock)?;
        window.check(native)?;
        if short_vote.is_none() {
            self.authority.round(&self.root, window.debit_daa(native)?, route.lease, cycle.review.as_ref().map(|s| s.claim), &round.round)?;
            window.check(native)?;
        }
        let check_row = snapshot.lease.lease.independent() && route.sender as usize == seat && route.cross < 4;
        if check_row {
            self.authority.check_private_attempt(window.debit_daa(native)?, &raw)?;
        } else {
            self.authority.private_attempt(&self.root, window.debit_daa(native)?, &raw)?;
        }
        let roster = snapshot.holder_keys.map(MLDSA87VerificationKey::new);
        let custody = Self::custody(&self.root, &snapshot, cycle, round, seat, &roster, &channels, &self.storage)?;
        if check_row {
            if !custody.cross_source_present(route.cross as usize, &self.storage)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.authority.private_attempt(&self.root, window.debit_daa(native)?, &raw)?;
        }
        if short_vote.is_some() {
            return self.answer_short(native, &snapshot, cycle, round, seat, &custody, stream, window);
        }
        let channel = ml_dsa_87::generate_key_pair(read_key(
            &self
                .root
                .join(format!("common-87-keys/common-channel-{}-87.seed", RecoveryPurpose::ORDERED[route.purpose as usize].name())),
        )?);
        window.check(native)?;
        let key = continuation::Private {
            tip, import: epoch, route, claim: cycle.review.as_ref().map(|s| s.claim), vote: None, resident: snapshot.lease.lease.resident(),
        };
        let item = continuation::Conversation {
            key, peer, address: peers[peer], outgoing: false, stream: stream.cooperative(), written: 0, progress: None,
        };
        self.sessions.advance(item, &self.root, &custody, snapshot.clock, &channel, &self.storage, &raw,
            || window.check(native))
    }
}

/// Existing daemon entry. Missing adopted policy never permits a local clock,
/// target, candidate replacement, or provisional-credit assumption.
pub(super) struct Worker {
    params: Params,
    root: PathBuf,
    active: Option<ActiveWorker>,
    protected_sources: Vec<kaspa_consensus_core::tx::TransactionOutpoint>,
    job_inputs: crate::palw_tb1_holder::fee_scope::Lease,
    last_progress: Option<Hash64>,
    authority_wait: super::timing::Wait,
    new_payload_allowed: bool,
}
// Job and Original material can arrive together after initial Ready. Keep
// all earlier reservations and exclude the supplier's response stock from
// ordinary fee selection before installing the late Job source.
fn reserve_direct_stock(
    root: &Path,
    params: &Params,
    retained: &mut Vec<kaspa_consensus_core::tx::TransactionOutpoint>,
    lease: &mut crate::palw_tb1_holder::fee_scope::Lease,
) -> io::Result<()> {
    let next = jobs::planned_sources(root, params)?;
    lease.extend(next.iter().copied())?;
    retained.extend(next);
    retained.sort_by_key(|p| (p.transaction_id, p.index));
    retained.dedup();
    Ok(())
}

impl Worker {
    pub(super) fn protects_job_source(&self, point: kaspa_consensus_core::tx::TransactionOutpoint) -> bool {
        self.protected_sources.contains(&point)
            || self.active.as_ref().and_then(|a| a.jobs.as_ref()).is_some_and(|source| source.protects_source(point))
    }
    pub(super) fn protected_job_sources(&self) -> Vec<kaspa_consensus_core::tx::TransactionOutpoint> {
        let mut out=self.protected_sources.clone();
        if let Some(source)=self.active.as_ref().and_then(|a|a.jobs.as_ref()){out.extend(source.protected_sources());}
        out.sort_by_key(|p| (p.transaction_id, p.index));out.dedup();out
    }
    pub fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        if params.palw_fast_final600.is_none() {
            return Ok(None);
        }
        let protected_sources = jobs::planned_sources(root, params)?;
        let job_inputs = crate::palw_tb1_holder::fee_scope::Lease::ordinary(params.genesis.hash, protected_sources.iter().copied())?;
        Ok(Some(Self { params: params.clone(), root: root.into(), active: None, protected_sources, job_inputs,
            last_progress: None, authority_wait: Default::default(), new_payload_allowed: false }))
    }
    pub(super) fn cancel_sessions(&mut self) {
        if let Some(active) = &mut self.active {
            active.sessions = Default::default();
            active.dials = Default::default();
            active.short_replies = Default::default();
            if let Some(leases) = &mut active.leases {
                leases.dials = Default::default();
                leases.replies = Default::default();
            }
        }
    }
    pub(super) fn progress_writes(&mut self, native: &dyn ConsensusApi) {
        if let Some(active) = &mut self.active {
            active.short_replies.progress(native);
            if let Some(leases) = &mut active.leases { leases.replies.progress(native); }
        }
    }
    pub(super) fn pause_sessions(&mut self) {
        if let Some(active) = &mut self.active {
            active.sessions.pause();
            active.short_replies.pause_writes();
            if let Some(leases) = &mut active.leases { leases.replies.pause_writes(); }
        }
    }
    pub(super) fn resume_sessions(&mut self) -> bool {
        self.active.as_mut().is_some_and(|active| {
            active.sessions.resume();
            let short = active.short_replies.resume_writes();
            let lease = active.leases.as_mut().is_some_and(|l| l.replies.resume_writes());
            active.sessions.pending() || short || lease
        })
    }
    pub(super) fn reap(&mut self) {
        if let Some(active) = &mut self.active {
            active.dials.reap();
            active.sessions.retain_waiting(Instant::now(), |_| true);
            if let Some(source) = &mut active.leases { source.dials.reap(); }
        }
    }
    pub(super) fn connecting_finished(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.sessions.pending() || a.dials.finished() || a.leases.as_ref().is_some_and(|l| l.dials.finished()))
    }
    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }
    pub fn set_new_payload_admission(&mut self, allowed: bool) {
        self.new_payload_allowed = allowed;
    }
    fn ready(&mut self, tip: Hash64, epoch: u64) -> io::Result<bool> {
        let profile = self.params.palw_fast_final600.as_ref().ok_or_else(|| bad("resident fast profile disappeared"))?;
        let observation = match kaspa_consensus_core::palw_fast_final600::native_activation_ready(profile) {
            Ok(()) => {
                if self.active.is_none() {
                    let active = ActiveWorker::open(&self.root, &self.params)?;
                    // The signed Job template may become available after
                    // initial startup. Check it before installing the worker.
                    if let Some(jobs) = active.as_ref().and_then(|a| a.jobs.as_ref()) {
                        if self.params.is_paid_devnet() && self.params.palw_tb1_direct.is_some() {
                            reserve_direct_stock(&self.root, &self.params, &mut self.protected_sources, &mut self.job_inputs)?;
                        }
                        self.job_inputs.extend(jobs.protected_sources())?;
                    }
                    self.active = active;
                } else if self.params.is_paid_devnet()
                    && self.params.palw_tb1_direct.is_some()
                    && let Some(active) = self.active.as_mut()
                    && active.jobs.is_none()
                    && self.root.join("resident-job-template-v2.borsh").try_exists()?
                    && self.root.join("resident-job-order-v1.json").try_exists()?
                {
                    // G1 needs this same Holder running to reach Ready before
                    // the owners can authorize the first ordered Job. Use the
                    // cold-start verifier and reserve its inputs before intake.
                    let jobs = jobs::JobSource::open(&self.root, &self.params, &mut active.authority)?
                        .ok_or_else(|| bad("direct Job template disappeared during installation"))?;
                    reserve_direct_stock(&self.root, &self.params, &mut self.protected_sources, &mut self.job_inputs)?;
                    self.job_inputs.extend(jobs.protected_sources())?;
                    active.jobs = Some(jobs);
                }
                if self.active.is_some() {
                    self.authority_wait.finish("authority_wait_us");
                    return Ok(true);
                }
                self.authority_wait.begin();
                super::timing::sample("authority_missing", 1);
                progress::Observation::waiting(tip, epoch, false, "finite signed resident worker authority is absent")
            }
            Err(why) => progress::Observation::waiting(tip, epoch, true, why),
        };
        progress::save(&self.root, &observation.with_admission(self.new_payload_allowed), &mut self.last_progress)?;
        Ok(false)
    }
    pub fn poll(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, settings: &Settings, wake: &super::dial::Wake,
    ) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Ok(());
        }
        let active = self.active.as_mut().ok_or_else(|| bad("resident activation lost its authority"))?;
        // Obligations and Job supply share one finite action journal. Reserve
        // the former first and never poll those two writers concurrently.
        active.wake = wake.clone();
        let allowed = self.new_payload_allowed;
        // At cold start read the selected VSS work list while the independent
        // lease journal checks the original seats, funds and consent. No
        // action-journal entry or secret is shared with the reader. An error
        // after a lease debit must never cause a second poll in this turn.
        let mut discovered = None;
        let mut early = None;
        if allowed && active.authority.reserved_leases().is_empty()
            && let Some(source) = active.leases.as_mut().filter(|s| s.initial_discovery())
        {
            let (params, key) = (&active.params, &active.key);
            let (exchange, _) = turns::sources(
                true,
                || source.poll(native, params, tip, epoch, settings, key, allowed, wake),
                || {
                    discovered = Some(view::discover(native, tip, epoch));
                    Ok(())
                },
            );
            early = Some(exchange);
        }
        let obligations = active.poll(native, tip, epoch, settings, discovered);
        let ActiveWorker { leases, jobs, params, key, root, authority, .. } = active;
        let params = &*params;
        let (succession, intake) = turns::sources(
            early.is_none() && leases.is_some() && jobs.is_some() && allowed,
            || match (early, leases) {
                (Some(exchange), _) => exchange,
                (None, Some(source)) => source.poll(native, params, tip, epoch, settings, key, allowed, wake),
                (None, None) => Ok(()),
            },
            || match jobs {
                Some(source) if allowed => source.supply(root, params, authority, native, tip, epoch, None, &self.protected_sources).map(|_| ()),
                _ => Ok(()),
            },
        );
        turns::combine([obligations, succession, intake])
    }
    pub(super) fn fundable_lease(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
    ) -> io::Result<Option<leases::LeasePacket>> {
        view::current(native,tip,epoch)?;
        if !self.ready(tip,epoch)? {return Ok(None);}
        let active=self.active.as_mut().ok_or_else(||bad("lease dispatcher lost holder authority"))?;
        let Some(source)=&mut active.leases else{return Ok(None)};
        source.fundable(native,&active.params,tip,epoch)
    }
    pub(super) fn receive_lease(
        &mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,stream:TimedStream,
    )->io::Result<()> {
        view::current(native,tip,epoch)?;
        if !self.ready(tip,epoch)? {return Err(io::ErrorKind::WouldBlock.into());}
        let active=self.active.as_mut().ok_or_else(||bad("lease receiver lost holder authority"))?;
        let source=active.leases.as_mut().ok_or_else(||bad("lease receiver lacks its explicit owner policy"))?;
        source.receive(native,&active.params,tip,epoch,&active.key,self.new_payload_allowed,stream)
    }
    pub(super) fn follow_on_policy(
        &self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, demand: super::funding::Demand,
    ) -> Option<Hash64> {
        let active = self.active.as_ref()?;
        let source = active.jobs.as_ref()?;
        if !self.new_payload_allowed || !source.has_follow_on_room(demand.daa) { return None; }
        // Failure to prove current intake only drops this priority hint.
        // Ordinary Job rotation, including recovery, is unchanged.
        match source.current_follow_on_slot(&active.params, native, tip, epoch, demand) {
            Ok(true) => Some(active.authority.id()),
            Ok(false) => None,
            Err(e) => {
                kaspa_core::debug!("[palw-tb1-holder] claim={} Job priority awaits selected intake: {e}", demand.job.claim);
                None
            }
        }
    }

    pub(super) fn fundable_job(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, funding: &mut super::funding::JobFunding<'_>,
    ) -> io::Result<Option<(Hash64, jobs::JobPacket)>> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? { return Ok(None); }
        let active = self.active.as_mut().ok_or_else(|| bad("job dispatcher lost worker authority"))?;
        active.authority.check_dispatch(native.get_virtual_daa_score())?;
        let Some(source) = &mut active.jobs else { return Ok(None); };
        // Drain already signed offers while new-payload admission is paused.
        let packet = source.fundable(&active.root, &mut active.authority, native, &active.params, tip, epoch,
            funding, &self.protected_sources, self.new_payload_allowed)?;
        Ok(packet.map(|packet| (active.authority.id(), packet)))
    }
    /// The payer separately verifies the exact outer transaction. Reopen
    /// the owner's payload under one current candidate, including on reconnect.
    pub(in crate::palw_tb1_holder) fn check_job_send(
        &self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, tx: &kaspa_consensus_core::tx::Transaction,
    ) -> io::Result<()> {
        if !kaspa_consensus_core::palw_fast_final600::offer::is_payload(&tx.payload) {
            return Ok(());
        }
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !tx.id_is_current() || tx.inputs.len() != 1 {
            return Err(bad("retained Job carrier differs from the original lifecycle payment"));
        }
        view::current(native, tip, epoch)?;
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let clock = native.palw_tb1_candidate_clock(tip)?;
        let worker = self.active.as_ref().ok_or_else(|| bad("missing Job worker at dispatch"))?;
        let jobs = worker.jobs.as_ref().ok_or_else(|| bad("missing Job template at dispatch"))?;
        worker.authority.check_dispatch(clock.1.max(native.get_virtual_daa_score()))?;
        jobs.check_job_send(&worker.root, &worker.authority, &worker.params, native, tip, epoch, clock.1, &tx.payload)?;
        if native.palw_tb1_candidate_clock(tip)? != clock || native.palw_producer_read_generation_v1() != Some(generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        view::current(native, tip, epoch)
    }
    pub fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        stream: TimedStream,
    ) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "resident cycle awaits adopted policy"));
        }
        self.active
            .as_mut()
            .ok_or_else(|| bad("resident activation lost its authority"))?
            .receive(native, tip, epoch, settings, stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_late_original_stock_prevents_reuse_before_job_intake() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        use misaka_palw_remote::tb1_exposure::minimal_producer::{Supplier, template::*};
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
        let genesis = h(700_019);
        let input = |index| TransactionOutpoint::new(h(71), index);
        let mut held = vec![input(1)];
        let mut lease = crate::palw_tb1_holder::fee_scope::Lease::ordinary(genesis, held.iter().copied()).unwrap();
        let supplier = Supplier {
            bond: input(2), lot: 1, principal: 5, maximum_total_fee: 2, max_until_exclusive: 100,
            response_inputs: [input(3), input(4)], response_fees: [1, 1], reuse_response_change: false,
        };
        // Exclusion never grants a spend. Even pending, unsigned stock
        // cannot become the ordinary payer's next fee input.
        let plan = SignedOriginalTemplateV3 {
            terms: OriginalTemplateTermsV3 {
                version: 3, genesis, profile: h(2), base_authority: h(3), job_template: h(4),
                owner: h(5), producer: h(6), supplier: h(7),
                jobs: vec![TemplateJobV3 { ordinal: 0, prompt: vec![1], supplier }],
                maximum_total_supplier_principal_sompi: 5, maximum_total_supplier_fees_sompi: 2,
                maximum_total_response_fees_sompi: 2,
            },
            owner_signature: String::new(), producer_signature: String::new(), supplier_signature: String::new(),
        };
        let file = root.path().join(FILE);
        std::fs::write(&file, serde_json::to_vec(&plan).unwrap()).unwrap();
        reserve_direct_stock(root.path(), &params, &mut held, &mut lease).unwrap();
        reserve_direct_stock(root.path(), &params, &mut held, &mut lease).unwrap();
        std::fs::remove_file(&file).unwrap();
        reserve_direct_stock(root.path(), &params, &mut held, &mut lease).unwrap();
        assert_eq!(held, vec![input(1), input(2), input(3), input(4)]);
        assert!(held.iter().all(|p| lease.contains(genesis, *p)));
    }

    #[test]
    fn only_the_original_historical_registration_can_request_a_channel() {
        let h = Hash64::from_u64_word;
        let query = ChannelQuery { assignment: h(1), seat: 2, purpose: 1, commitment: h(3), block: h(4) };
        for independent in [false, true] {
            let wait = |enabled| {
                let mut sent = None;
                let result = resolve_channel(Ok(None), query, independent, |_| panic!("not a read wait"), |q| {
                    sent = Some(q);
                    Ok(enabled)
                });
                assert_eq!(sent, Some(query));
                result
            };
            assert_eq!(wait(true).unwrap(), None);
            assert_eq!(wait(false).is_ok(), independent);
            let stale = resolve_channel(Ok(None), query, independent, |_| panic!("request cannot yield"),
                |_| Err(io::ErrorKind::WouldBlock.into()));
            assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            let ready = resolve_channel(Ok(Some([9; 2592])), query, independent, |_| unreachable!(), |_| unreachable!());
            assert_eq!(ready.unwrap(), Some([9; 2592]));
        }
    }

    #[test]
    fn only_an_independent_local_read_can_yield_to_a_sibling_before_request() {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
        let h = Hash64::from_u64_word;
        let query = ChannelQuery { assignment: h(1), seat: 2, purpose: 1, commitment: h(3), block: h(4) };
        let pending = |kind| Err(ConsensusError::History(kind, "waiting".into()).into_history_io_v1());
        for kind in [H::GenerationChanged, H::Interrupted, H::InvalidData] {
            assert!(resolve_channel(pending(kind), query, true, |_| unreachable!(), |_| unreachable!()).is_err());
        }
        assert!(resolve_channel(pending(H::Storage), query, false, |_| unreachable!(), |_| unreachable!()).is_err());
        // Non-poll callers have no other candidate and must propagate the wait.
        assert!(resolve_channel(pending(H::Storage), query, true, Err, |_| unreachable!()).is_err());
        for (stable, sibling) in [(false, false), (true, false), (true, true)] {
            let mut windows = turns::LeaseReads::default();
            let first = windows.probe_with_reads(Ok(()), || unreachable!(), |_, reads| {
                let opening = resolve_channel(pending(H::Memory), query, true, |err| reads.defer(err, || {
                    if stable { Ok(()) } else { Err(io::Error::new(io::ErrorKind::WouldBlock, "stale")) }
                }), |_| unreachable!())?;
                Ok(opening.is_some())
            });
            if !stable {
                assert_eq!(first.unwrap_err().to_string(), "stale");
                continue;
            }
            assert!(!first.unwrap());
            assert_eq!(windows.probe(Ok(()), || unreachable!(), |_| Ok(sibling)).unwrap(), sibling);
            assert_eq!(windows.finish().is_ok(), sibling);
        }
    }

    #[test]
    fn reconnect_defers_both_job_versions_during_import_without_blocking_other_payloads() {
        use kaspa_consensus_core::{
            errors::pruning::PruningImportResult, palw_fast_final600::offer, pruning::PruningImportSessionStateV1,
            tx::{Transaction, TransactionInput, TransactionOutpoint},
        };
        struct Importing;
        impl ConsensusApi for Importing {
            fn is_consensus_in_transitional_ibd_state(&self) -> bool { true }
            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                Ok((Default::default(), false))
            }
        }
        let root = tempfile::tempdir().unwrap();
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let worker = Worker {
            job_inputs: crate::palw_tb1_holder::fee_scope::Lease::ordinary(params.genesis.hash, []).unwrap(),
            params, root: root.path().into(), active: None, protected_sources: vec![],
            last_progress: None, authority_wait: Default::default(), new_payload_allowed: false,
        };
        let check = |payload: &[u8]| {
            let input = TransactionInput::new(TransactionOutpoint::new(Hash64::default(), 2), vec![1], 0, 1);
            let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.to_vec());
            worker.check_job_send(&Importing, Hash64::from_u64_word(7), 4, &tx)
        };
        check(b"TB1REL03").unwrap();
        for tag in [offer::TAG, offer::REVIEW_TAG] {
            assert_eq!(check(tag).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn policy_wait_never_loads_a_worker_seed_or_claims_final_gap_acceptance() {
        use kaspa_consensus_core::{
            palw_fast_final600::{FastFinalProfileV1, native_activation_ready},
            palw_tb1::winner_capacity::{
                LocalEvidencePolicy, ServiceVector, SplitFilingPolicy, fast_court::FastCourtPolicyV1,
            },
        };
        let root = tempfile::tempdir().unwrap();
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        assert!(params.palw_fast_final600.is_none());
        assert!(Worker::open(root.path(), &params).unwrap().is_none());

        // Arithmetic fixture only: a configured profile is structurally valid,
        // but its unadopted economics, meter, target and review keep it waiting.
        // Shipped T12 intentionally has no fast profile and opens no worker.
        let profile = FastFinalProfileV1 {
            network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash)),
            activation_daa: 900_001,
            origin_ms: 1_700_000_000_000,
            capacity_commitment: Hash64::from_u64_word(2),
            carrier_policy: Hash64::from_u64_word(3),
            job_class: Hash64::from_u64_word(4),
            max_payload_bytes: 1_024,
            court: FastCourtPolicyV1 {
                version: 1,
                service_interval_ms: 1,
                data_ms: 1_000,
                reexecution_ms: 180_000,
                filing_ms: 1_000,
                adjudication_ms: 1_000,
                inclusion_ms: 1_000,
                replay_units_per_ms: 1_000_000,
                network_stock_bytes: 1 << 30,
                evidence_bytes: 1 << 20,
                source_body_bytes: 1 << 16,
                max_position_tiles: 1_024,
                local: LocalEvidencePolicy {
                    from_daa: 1,
                    concurrent_cases: 1,
                    openings_per_case: 2,
                    parameter_pieces_per_case: 1,
                    parallel_openings: 1,
                },
                split: SplitFilingPolicy {
                    from_daa: 1, cases_per_claim: 1, witness_bytes: 256,
                    chunk_bytes: 128, min_fee_per_part: 1,
                },
                per_turn: ServiceVector {
                    compute_mass: 1 << 20, transient_mass: 1 << 20, verification_units: 1_000_000,
                },
                aggregate_per_interval: ServiceVector {
                    compute_mass: 1 << 24, transient_mass: 1 << 24, verification_units: 16_000_000,
                },
                max_active_claims: 16,
            },
            economics: None,
            meter: None,
            retarget: None,
            max_jobs_per_cycle: 1,
            review: None,
        };
        profile.validate().unwrap();
        assert_eq!(native_activation_ready(&profile),
            Err("MinimalGC2 activation requires CCU, target and complete review policies"));
        params.palw_fast_final600 = Some(profile);
        let mut worker = Worker::open(root.path(), &params).unwrap().unwrap();
        worker.set_new_payload_admission(true);
        assert!(!worker.ready(Hash64::from_u64_word(211), 7).unwrap());
        assert!(worker.active.is_none());
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.path().join("fast-cycle-progress.json")).unwrap()).unwrap();
        assert_eq!(json["stage"], "waiting_for_policy");
        assert_eq!(json["archiveCapacityAvailable"], true);
        assert_eq!(json["newWorkAdmission"], false);
        assert_eq!(json["winnerAverageTargetMs"], 600000);
        assert_eq!(json["finalGapEvidence"], "not_observed");
        assert_eq!(json["finalGap"]["status"], "not_observed");
        assert_eq!(json["finalGap"]["reason"], "native_final_source_unavailable");
        assert!(json["finalGap"]["maximumGapMs"].is_null());
        assert!(!root.path().join("common-87-keys").exists());
    }
}
