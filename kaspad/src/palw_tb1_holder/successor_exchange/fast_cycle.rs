//! The ordinary resident holder's finite repeated-cycle worker. Native accepted
//! leases, queues and cuts drive progress; no per-cycle process is launched.
mod authority;
mod dispatch;
mod jobs;
mod leases;
pub(super) const LEASE_TAG: &[u8; 4] = leases::TAG;
pub(super) use jobs::ready as job_packet_ready;
mod progress;
mod publication;
use super::{Settings, TimedStream, funding::bounded_packet, read_configuration, read_key, retain_once};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_fast_worker_v1::{self as view, CycleSnapshotV1, FastCycleSnapshotV1, RoundSnapshotV1},
    palw_tb1::{
        common_keys::{CommonDutyKeyBinding, channel_commitment},
        fast_cycle_vss as crypto,
        rebootstrap::RecoveryPurpose,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair, MLDSA87VerificationKey};
use misaka_palw_remote::tb1_exposure::resident_authority::successor_generation;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::fast_cycle::{DealerCustody, DealerPlan};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub(super) const TAG: &[u8; 4] = b"FCP1";
fn bad(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}
#[derive(Clone, BorshSerialize, BorshDeserialize)]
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
struct ActiveWorker {
    params: Params,
    root: PathBuf,
    authority: authority::Authority,
    jobs: Option<jobs::JobSource>,
    leases: Option<leases::LeaseSource>,
    key: MLDSA87KeyPair,
    storage: zeroize::Zeroizing<[u8; 32]>,
    next_lease: usize,
    next_round: usize,
    next_route: usize,
    next_packet: usize,
    outbox_count: usize,
    last_selection: Option<(Hash64, u64)>,
    pending: BTreeMap<Hash64, Pending>,
    private_attempts: BTreeMap<Hash64, Instant>,
}
impl ActiveWorker {
    pub fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        if bounded_packet(&root.join("fast-cycle-worker-policy-v1.json"), 65536)?.is_none() {
            return Ok(None);
        }
        let key = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
        let authority =
            authority::Authority::open(root, params, &key.verification_key)?.ok_or_else(|| bad("missing cycle worker policy"))?;
        let jobs = jobs::JobSource::open(root, params, &authority)?;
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
            next_lease: 0,
            next_round: 0,
            next_route: 0,
            next_packet: 0,
            outbox_count: 0,
            last_selection: None,
            pending: BTreeMap::new(),
            private_attempts: BTreeMap::new(),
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
    fn channels(&self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1, purpose: usize) -> io::Result<[[u8; 2592]; 4]> {
        let mut keys = [[0; 2592]; 4];
        let legacy_purpose = RecoveryPurpose::ORDERED[purpose];
        for (seat, output) in keys.iter_mut().enumerate() {
            let commitment = snapshot.channel_commitments[seat][purpose];
            let cache = format!("channel-{commitment}.pub");
            let bytes = match read_configuration(&self.root.join(&cache)) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let block = native.get_block(snapshot.key_blocks[seat]).map_err(io::Error::other)?;
                    if block.hash() != snapshot.key_blocks[seat] {
                        return Err(bad("new cycle lost original channel opening block"));
                    }
                    let key = block
                        .transactions
                        .iter()
                        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
                        .find_map(|tx| {
                            CommonDutyKeyBinding::open_selected_channel(
                                &tx.payload,
                                snapshot.lease.lease.role_assignment,
                                seat as u8,
                                legacy_purpose,
                                commitment,
                            )
                        })
                        .ok_or_else(|| bad("new cycle channel opening is unavailable"))?;
                    retain_once(&self.root, &cache, &key)?;
                    key
                }
                Err(e) => return Err(e),
            };
            if channel_commitment(&bytes) != commitment {
                return Err(bad("new cycle channel differs from native consent"));
            }
            *output = bytes;
        }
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
        DealerCustody::prepare(root, &plan, seat, snapshot.clock, storage)
    }
    pub fn poll(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, settings: &Settings) -> io::Result<()> {
        self.reconcile_selection(native, tip, epoch)?;
        let leases = view::discover(native, tip, epoch)?;
        let selected: Vec<_> = leases
            .iter()
            .filter(|r| {
                r.profile.id() == self.authority.terms.profile
                    && r.lease.operational_keys.contains(&kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment(
                        self.key.verification_key.as_ref(),
                    ))
            })
            .collect();
        if selected.is_empty() {
            return Ok(());
        }
        let lease = selected[self.next_lease % selected.len()].id();
        self.next_lease = self.next_lease.wrapping_add(1);
        let Some(snapshot) = view::read(native, &self.params, tip, epoch, lease)? else { return Ok(()) };
        let Some(seat) = self.seat(&snapshot) else { return Ok(()) };
        let peers = self.peers(settings, &snapshot, seat)?;
        // The dispatcher alone retires accepted or expired native packets.
        // Review publication continues beyond the Ready preparation boundary.
        let rounds: Vec<_> = snapshot
            .cycles
            .iter()
            .flat_map(|c| c.rounds.iter().enumerate().map(move |(p, r)| (c, p, r)))
            .filter(|(c, _, r)| {
                let through = c.review.and_then(|s| s.bounds().ok().map(|b| b[8])).or_else(|| {
                    snapshot
                        .profile
                        .cycle_start(c.sequence)
                        .ok()
                        .and_then(|s| s.checked_add(kaspa_consensus_core::palw_fast_final600::PANEL_READY_END_MS))
                });
                c.phases_ms[0] <= snapshot.clock.0
                    && through.is_some_and(|end| snapshot.clock.0 <= end)
                    && r.certificate.is_none()
                    && c.accepted.as_ref().is_none_or(|r| (r.outcome.is_none() || r.ready().is_some()) && r.reclaimed_at.is_none())
            })
            .collect();
        if rounds.is_empty() {
            return Ok(());
        }
        let (cycle, purpose, round) = rounds[self.next_round % rounds.len()];
        self.next_round = self.next_round.wrapping_add(1);
        self.authority.round(&self.root, snapshot.point.daa_score, lease, cycle.review.as_ref().map(|s| s.claim), &round.round)?;
        let channels = self.channels(native, &snapshot, purpose)?;
        let roster = snapshot.holder_keys.map(MLDSA87VerificationKey::new);
        let custody = Self::custody(&self.root, &snapshot, cycle, round, seat, &roster, &channels, &self.storage)?;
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
            for n in 0..routes.len() {
                let at = (self.next_route + n) % routes.len();
                let route = &routes[at];
                let id = route.id()?;
                if bounded_packet(&self.root.join(format!("fast-cycle-transfer-{id}")), 256)?.is_some()
                    || self.private_attempts.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    continue;
                }
                self.next_route = at + 1;
                self.private_attempts.insert(id, Instant::now());
                let wire = borsh::to_vec(route)?;
                self.authority.private_attempt(&self.root, snapshot.point.daa_score, &wire)?;
                view::current(native, tip, epoch)?;
                let peer = usize::from(route.sender).max(usize::from(route.recipient));
                let timeout = Duration::from_secs(2);
                let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], timeout)?, timeout)?;
                super::write_frame(&mut stream, [TAG, &wire])?;
                let channel = ml_dsa_87::generate_key_pair(read_key(
                    &self.root.join(format!("common-87-keys/common-channel-{}-87.seed", RecoveryPurpose::ORDERED[purpose].name())),
                )?);
                Self::transfer(&custody, route, snapshot.clock, &channel, &self.storage, &mut stream)?;
                view::current(native, tip, epoch)?;
                retain_once(&self.root, &format!("fast-cycle-transfer-{id}"), &wire)?;
                break;
            }
        } else if cycle.accepted.as_ref().is_some_and(|r| r.ready().is_some()) {
            self.poll_publication(native, &snapshot, cycle, round, purpose, seat, &peers, &custody)?;
        } else {
            let packets = custody.packets(native, &snapshot, cycle, round, &self.key, &self.storage, &mut |name, message| {
                self.authority.packet(&self.root, snapshot.point.daa_score, round.round.id(), name, message)
            })?;
            for (name, payload) in packets {
                let action = digest(&borsh::to_vec(&(lease, cycle.sequence, round.round.id(), &name))?);
                self.retain_pending(Pending { lease, sequence: cycle.sequence, round: round.round.id(), action, name, payload })?;
            }
        }
        Ok(())
    }
    fn transfer(
        custody: &DealerCustody<'_>,
        route: &Route,
        clock: kaspa_consensus_core::palw_fast_final600::ConsensusTimeMs,
        channel: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        if route.cross == 255 {
            custody.transfer_dealer_pair(clock, route.sender as usize, route.recipient as usize, channel, storage, stream)
        } else {
            custody.transfer_cross_check(
                clock,
                route.cross as usize,
                route.sender as usize,
                route.recipient as usize,
                channel,
                storage,
                stream,
            )
        }
    }
    pub fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        let mut raw = [0; 140];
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
        let snapshot = view::read(native, &self.params, tip, epoch, route.lease)?
            .ok_or_else(|| bad("private request has no accepted native lease"))?;
        let seat = self.seat(&snapshot).ok_or_else(|| bad("private request has no original local operational key"))?;
        self.peers(settings, &snapshot, seat)?;
        if ![route.sender, route.recipient].contains(&(seat as u8)) || route.sender.min(route.recipient) as usize >= seat {
            return Err(bad("cycle private request is not the original lower-seat connection"));
        }
        let cycle = snapshot
            .cycles
            .iter()
            .find(|c| c.sequence == route.sequence && c.rounds.iter().any(|r| r.round.id() == route.round))
            .ok_or_else(|| bad("private request leaves bounded current cycle window"))?;
        let round = cycle
            .rounds
            .get(route.purpose as usize)
            .filter(|r| r.round.id() == route.round)
            .ok_or_else(|| bad("private request changes accepted full RoundRefV2"))?;
        if route.cross != publication::SHORT_ROUTE && (snapshot.clock.0 < cycle.phases_ms[0] || snapshot.clock.0 > cycle.phases_ms[1])
        {
            return Err(bad("cycle private request outside native exchange window"));
        }
        self.authority.round(
            &self.root,
            snapshot.point.daa_score,
            route.lease,
            cycle.review.as_ref().map(|s| s.claim),
            &round.round,
        )?;
        self.authority.private_attempt(&self.root, snapshot.point.daa_score, &raw)?;
        let channels = self.channels(native, &snapshot, route.purpose as usize)?;
        let roster = snapshot.holder_keys.map(MLDSA87VerificationKey::new);
        let custody = Self::custody(&self.root, &snapshot, cycle, round, seat, &roster, &channels, &self.storage)?;
        if route.cross == publication::SHORT_ROUTE {
            return self.receive_short(native, &snapshot, cycle, round, &route, seat, &custody, stream);
        }
        let channel = ml_dsa_87::generate_key_pair(read_key(
            &self
                .root
                .join(format!("common-87-keys/common-channel-{}-87.seed", RecoveryPurpose::ORDERED[route.purpose as usize].name())),
        )?);
        view::current(native, tip, epoch)?;
        Self::transfer(&custody, &route, snapshot.clock, &channel, &self.storage, stream)?;
        view::current(native, tip, epoch)?;
        retain_once(&self.root, &format!("fast-cycle-transfer-{}", route.id()?), &raw)
    }
}

/// Existing daemon entry. Missing adopted policy never permits a local clock,
/// target, candidate replacement, or provisional-credit assumption.
pub(super) struct Worker {
    params: Params,
    root: PathBuf,
    active: Option<ActiveWorker>,
    protected_sources: Vec<kaspa_consensus_core::tx::TransactionOutpoint>,
    last_progress: Option<Hash64>,
    authority_wait: super::timing::Wait,
    new_payload_allowed: bool,
}
impl Worker {
    pub(super) fn protects_job_source(&self, point: kaspa_consensus_core::tx::TransactionOutpoint) -> bool {
        self.protected_sources.contains(&point)
            || self.active.as_ref().and_then(|a| a.jobs.as_ref()).is_some_and(|source| source.protects_source(point))
    }
    pub(super) fn protected_job_sources(&self) -> Vec<kaspa_consensus_core::tx::TransactionOutpoint> {
        let mut out = self.protected_sources.clone();
        if let Some(source) = self.active.as_ref().and_then(|a| a.jobs.as_ref()) {
            out.extend(source.protected_sources());
        }
        out.sort_by_key(|p| (p.transaction_id, p.index));
        out.dedup();
        out
    }
    pub fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        if params.palw_fast_final600.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            params: params.clone(),
            root: root.into(),
            active: None,
            protected_sources: jobs::planned_sources(root)?,
            last_progress: None,
            authority_wait: Default::default(),
            new_payload_allowed: false,
        }))
    }
    pub fn set_new_payload_admission(&mut self, allowed: bool) {
        self.new_payload_allowed = allowed;
    }
    fn ready(&mut self, tip: Hash64, epoch: u64) -> io::Result<bool> {
        let profile = self.params.palw_fast_final600.as_ref().ok_or_else(|| bad("resident fast profile disappeared"))?;
        let observation = match kaspa_consensus_core::palw_fast_final600::native_activation_ready(profile) {
            Ok(()) => {
                if self.active.is_none() {
                    self.active = ActiveWorker::open(&self.root, &self.params)?;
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
    pub fn poll(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, settings: &Settings) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Ok(());
        }
        let active = self.active.as_mut().ok_or_else(|| bad("resident activation lost its authority"))?;
        // A temporary source/funding failure cannot suppress already accepted
        // randomness and release obligations. Each branch uses its own bounds.
        let leases = match &mut active.leases {
            Some(source) => source.poll(native, &active.params, tip, epoch, settings, &active.key, self.new_payload_allowed),
            None => Ok(()),
        };
        let jobs = if self.new_payload_allowed {
            match &mut active.jobs {
                Some(source) => source.supply(&active.root, &active.params, &mut active.authority, native, tip, epoch),
                None => Ok(()),
            }
        } else {
            Ok(())
        };
        let obligations = active.poll(native, tip, epoch, settings);
        obligations.and(leases).and(jobs)
    }
    pub(super) fn fundable_lease(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<leases::LeasePacket>> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Ok(None);
        }
        let active = self.active.as_mut().ok_or_else(|| bad("lease dispatcher lost holder authority"))?;
        let Some(source) = &mut active.leases else { return Ok(None) };
        source.fundable(native, &active.params, tip, epoch)
    }
    pub(super) fn receive_lease(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let active = self.active.as_mut().ok_or_else(|| bad("lease receiver lost holder authority"))?;
        let source = active.leases.as_mut().ok_or_else(|| bad("lease receiver lacks its explicit owner policy"))?;
        source.receive(native, &active.params, tip, epoch, &active.key, self.new_payload_allowed, stream)
    }
    pub(super) fn fundable_job(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<(Hash64, jobs::JobPacket)>> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Ok(None);
        }
        let active = self.active.as_mut().ok_or_else(|| bad("job dispatcher lost worker authority"))?;
        active.authority.check_dispatch(native.get_virtual_daa_score())?;
        let Some(source) = &mut active.jobs else {
            return Ok(None);
        };
        // Drain already signed offers while new-payload admission is paused.
        Ok(source
            .fundable(&active.root, &active.authority, native, &active.params, tip, epoch)?
            .map(|packet| (active.authority.id(), packet)))
    }
    pub fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        stream: &mut (impl Read + Write),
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
    fn policy_wait_never_loads_a_worker_seed_or_claims_final_gap_acceptance() {
        use kaspa_consensus_core::{
            palw_fast_final600::{FastFinalProfileV1, native_activation_ready},
            palw_tb1::winner_capacity::{LocalEvidencePolicy, ServiceVector, SplitFilingPolicy, fast_court::FastCourtPolicyV1},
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
                params.net.to_string().as_bytes(),
                Some(params.genesis.hash),
            ),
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
                    from_daa: 1,
                    cases_per_claim: 1,
                    witness_bytes: 256,
                    chunk_bytes: 128,
                    min_fee_per_part: 1,
                },
                per_turn: ServiceVector { compute_mass: 1 << 20, transient_mass: 1 << 20, verification_units: 1_000_000 },
                aggregate_per_interval: ServiceVector {
                    compute_mass: 1 << 24,
                    transient_mass: 1 << 24,
                    verification_units: 16_000_000,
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
        assert_eq!(native_activation_ready(&profile), Err("MinimalGC2 activation requires CCU, target and complete review policies"));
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
