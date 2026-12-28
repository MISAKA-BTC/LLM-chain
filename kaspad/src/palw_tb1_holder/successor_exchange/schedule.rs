//! SCHEDULE is selected independently of the three mining and handover rounds.
//! The normal custody listener also serves this purpose's encrypted dealer
//! exchanges and already authorized public freeze votes / release rows.
mod turns;
mod votes;
mod window;

use crate::palw_tb1_holder::vss_exchange::Guarded;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::CommonProgress;
use super::{dial::{Connected, Dials, Wake}, response::{Frame, Replies}, Settings, TimedStream, handover_votes, read_key, retain_once};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster},
    palw_unified_carrier_and_eligibility_v1::schedule::{SchedulePlan, SchedulePolicy, ScheduleRound},
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::{release, schedule as custody};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::SocketAddr,
    path::Path,
    time::Duration,
};

pub(super) const TAG: &[u8; 4] = b"TSX1";
pub(super) const FETCH: u8 = 5;
const TIMEOUT: Duration = Duration::from_millis(700);
type View = (Hash64, u64);

#[derive(Clone, Copy)]
enum Action {
    Fetch(Hash64),
    // Same request on the wire. Only the local dial priority differs.
    Monitor(Hash64),
    Transfer(usize),
}

#[derive(Clone, Copy)]
struct Opening {
    view: View,
    round: Hash64,
    local: usize,
    action: Action,
}

struct Fetch {
    import: u64,
    round: Hash64,
    token: Hash64,
    sender: usize,
    local: usize,
    peer: SocketAddr,
}

struct Seat {
    round: ScheduleRound,
    channels: [[u8; 2592]; 4],
    local: usize,
    peers: [SocketAddr; 4],
    exchange_open: bool,
    view: Option<View>,
    transfers: [bool; 40],
    next: turns::Messages,
    packet: Option<(Hash64, Vec<u8>)>,
    monitor: [bool; 4],
    responses: [Option<Vec<u8>>; 4],
    response_leases: [Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>; 4],
    max_row: usize,
}

struct Transfer {
    view: View,
    round: Hash64,
    local: usize,
    address: SocketAddr,
    header: [u8; 3],
    index: Option<usize>,
    stream: TimedStream,
    written: usize,
    progress: Option<CommonProgress>,
}

type Lanes = [Option<Box<Transfer>>; 4];

// Discard stale sockets in every position before admitting another round.
// This never resumes a transfer. Seat::advance still checks the selected
// branch, route and original stream deadline on the single continuation.
fn retire_transfers(lanes: &mut Lanes, seats: &BTreeMap<Hash64, Seat>, view: View, requested: Option<Hash64>) {
    for (peer, lane) in lanes.iter_mut().enumerate() {
        let Some(item) = lane else { continue };
        let keep = item.view.1 == view.1 && seats.get(&item.round).is_some_and(|seat| {
            // A targeted refresh checked the plan and its exchange cut for
            // every sibling, but only reauthorized the requested seat.
            seat.exchange_open && (requested.is_some_and(|id| id != item.round)
                || (seat.view == Some(view) && seat.local == item.local && seat.peers[peer] == item.address))
        });
        if !keep { *lane = None; }
    }
}

impl Seat {
    // Reauthorize even on a repeated poll at the same parent. An incoming
    // request may close a sibling's exchange but can never reopen it.
    fn invalidate_view(&mut self, blue: u64, exchange_through: u64) {
        self.view = None;
        self.exchange_open &= blue < exchange_through;
    }

    fn advance(
        &mut self, root: &Path, native: &dyn ConsensusApi, view: View, lanes: &mut Lanes, mut item: Transfer,
    ) -> io::Result<()> {
        let [phase, from, to] = item.header;
        let (sender, recipient) = (usize::from(from), usize::from(to));
        if !self.exchange_open || self.view != Some(view) || item.view.1 != view.1
            || item.round != self.round.round_ref() || self.local != item.local
            || phase >= FETCH || sender >= 4 || recipient >= 4 || sender == recipient
            || (sender != self.local && recipient != self.local)
        {
            return Err(io::Error::other("closed or invalid SCHEDULE route"));
        }
        let peer = if sender == self.local { recipient } else { sender };
        if lanes[peer].is_some() || item.address != self.peers[peer] || (self.local < peer) != item.index.is_some()
            || (item.view.0 != view.0 && !native.is_chain_ancestor_of(item.view.0, view.0).map_err(io::Error::other)?)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        item.view = view;
        let current = || handover_votes::current(native, view.0, view.1);
        if let Some(i) = item.index {
            if self.transfers.get(i) != Some(&false) || self.packet.is_some() { return Ok(()); }
            let frame = [TAG.as_slice(), item.round.as_byte_slice(), item.header.as_slice()].concat();
            while item.written < frame.len() {
                current()?;
                match item.stream.write(&frame[item.written..]) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => item.written += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        lanes[peer] = Some(Box::new(item));
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                }
            }
            item.stream.request_sent();
        }
        let channel = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-channel-SCHEDULE-87.seed"))?);
        let storage = read_key(&root.join("common-87-keys/storage.key"))?;
        current()?;
        item.progress = custody::advance_transfer(
            root, &self.round, &self.channels, (phase as usize).checked_sub(1), sender, recipient,
            self.local, &channel, &storage, &mut Guarded { stream: &mut item.stream, current: &current }, item.progress.take(),
        )?;
        current()?;
        if item.progress.is_some() {
            lanes[peer] = Some(Box::new(item));
        } else if let Some(i) = item.index {
            self.transfers[i] = true;
        }
        Ok(())
    }

    fn next_action(
        &self, view: View, peer: usize, transferring: bool, dialing: bool, fetching: bool,
    ) -> Option<Action> {
        if self.view != Some(view) || peer == self.local || dialing { return None; }
        if let Some((id, _)) = &self.packet {
            // Continue monitoring after a quorum, including completed rows.
            return (!fetching).then_some(if self.monitor[peer] { Action::Monitor(*id) } else { Action::Fetch(*id) });
        }
        if !self.exchange_open || peer < self.local || transferring { return None; }
        self.next.pending(peer, &self.transfers).map(Action::Transfer)
    }

    fn matches(&self, view: View, key: Opening, peer: usize, address: SocketAddr) -> bool {
        self.view == Some(view) && key.view.1 == view.1 && self.local == key.local
            && self.peers[peer] == address && peer != self.local && self.round.round_ref() == key.round
            && match key.action {
                Action::Fetch(token) | Action::Monitor(token) => self.packet.as_ref().is_some_and(|(id, _)| *id == token),
                Action::Transfer(i) => self.packet.is_none() && self.exchange_open && i % 4 == peer
                    && peer > self.local && self.transfers.get(i) == Some(&false),
            }
    }

    fn finish_fetch(
        &mut self, replies: &mut Replies<Fetch>, import: u64, token: Hash64,
        valid: impl Fn(usize, &[u8]) -> bool,
    ) {
        // The round is selected, and expose has already dropped responses
        // from the previous phase. Do not mix vote and release tokens.
        for _ in 0..3 {
            let Some(reply) = replies.take_if(|q| q.round == self.round.round_ref()) else { break };
            let q = reply.key;
            if q.import != import || q.token != token || q.local != self.local
                || self.peers.get(q.sender) != Some(&q.peer) || self.local == q.sender { continue; }
            match reply.bytes {
                Ok(data) if !data.is_empty() && valid(q.sender, &data) => {
                    self.responses[q.sender] = Some(data);
                    self.response_leases[q.sender] = reply.lease;
                }
                Ok(data) if data.is_empty() => (),
                _ => super::timing::sample("schedule_fetch_unavailable_count", 1),
            }
        }
    }

    fn resume(
        &mut self, root: &Path, native: &dyn ConsensusApi, view: View, lanes: &mut Lanes, replies: &mut Replies<Fetch>, dial: Connected<Opening>,
    ) -> io::Result<()> {
        let key = dial.key;
        let peer = dial.peer;
        if key.view.0 != view.0 && !native.is_chain_ancestor_of(key.view.0, view.0).map_err(io::Error::other)? {
            return Ok(());
        }
        let current = || handover_votes::current(native, view.0, view.1);
        current()?;
        let stream = dial.stream(TIMEOUT)?;
        match key.action {
            Action::Fetch(token) | Action::Monitor(token) => {
                if replies.busy(peer) { return Ok(()); }
                let permit = Frame::Length { max: self.max_row, allow_empty: true }.reserve()?;
                let header = [FETCH, self.local as u8, peer as u8];
                let request = Fetch { import: view.1, round: key.round, token, sender: peer, local: self.local,
                    peer: self.peers[peer] };
                replies.dispatch(native, stream, [TAG, key.round.as_byte_slice(), &header, token.as_byte_slice()],
                    Some((peer, request, permit)), move |api| handover_votes::current(api, view.0, view.1))?;
            }
            Action::Transfer(i) => {
                let (from, to) = if i % 8 < 4 { (self.local, peer) } else { (peer, self.local) };
                let phase = (i / 8) as u8;
                let header = [phase, from as u8, to as u8];
                self.advance(root, native, view, lanes, Transfer {
                    view, round: key.round, local: key.local, address: self.peers[peer], header,
                    index: Some(i), stream: stream.cooperative(), written: 0, progress: None,
                })?;
            }
        }
        Ok(())
    }

    // Rewinding before the freeze invalidates the previous in-memory
    // response rows. Release their bounded native leases immediately.
    // Durable signed rows and quorum journals stay in their custody directory.
    fn retire_packet(&mut self) {
        self.packet = None;
        self.monitor = [false; 4];
        self.responses = Default::default();
        self.response_leases = Default::default();
    }

    fn expose(&mut self, id: Hash64, row: Vec<u8>) {
        if self.packet.as_ref().is_none_or(|(prior, _)| *prior != id) {
            self.retire_packet();
        }
        self.responses[self.local] = Some(row.clone());
        self.packet = Some((id, row));
    }
}

pub(super) struct Worker {
    policy: Option<SchedulePolicy>,
    seats: BTreeMap<Hash64, Seat>,
    replies: Replies<Fetch>,
    dials: Dials<Opening>,
    lanes: Lanes,
    next_lane: usize,
    wake: Wake,
    packets: BTreeMap<(Hash64, String), (window::Window, Vec<u8>)>,
    view: Option<View>,
    turns: turns::Turns,
    dial: bool,
}

impl Worker {
    pub(super) fn new(policy: Option<SchedulePolicy>, wake: Wake) -> Self {
        Self { policy, wake, lanes: Default::default(), next_lane: 0, dials: Default::default(), replies: Default::default(), seats: Default::default(), packets: Default::default(), view: None, turns: Default::default(), dial: false }
    }
    pub(super) fn reap(&mut self) { self.dials.reap(); }
    pub(super) fn connecting_finished(&self) -> bool { self.dials.finished() || self.lanes.iter().any(Option::is_some) }
    pub(super) fn progress_writes(&mut self, native: &dyn ConsensusApi) {
        self.replies.progress(native);
    }
    pub(super) fn pause_sessions(&mut self) {
        self.replies.pause_writes();
        let now = std::time::Instant::now();
        for lane in &mut self.lanes {
            if let Some(item) = lane && !item.stream.pause_for_history(now) { *lane = None; }
        }
    }
    pub(super) fn resume_sessions(&mut self) -> bool {
        for lane in &mut self.lanes {
            if let Some(item) = lane && !item.stream.resume_after_history() { *lane = None; }
        }
        self.replies.resume_writes() || self.lanes.iter().any(Option::is_some)
    }
    pub(super) fn cancel_sessions(&mut self) {
        self.view = None;
        self.packets.clear();
        for seat in self.seats.values_mut() {
            seat.view = None;
            seat.retire_packet();
        }
        self.replies = Default::default();
        self.lanes = Default::default();
        self.dials = Default::default();
    }
    pub(super) fn enabled(&self) -> bool {
        self.policy.is_some()
    }
    pub(super) fn payable_packet(
        &self, tip: Hash64, import: u64, assignment: Hash64, name: &str, candidate_blue: u64, candidate_daa: u64,
    ) -> Option<Vec<u8>> {
        if self.view != Some((tip, import)) {
            return None;
        }
        let (window, packet) = self.packets.get(&(assignment, name.to_string()))?;
        window.permits(candidate_blue, candidate_daa).then(|| packet.clone())
    }

    pub(super) fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
    ) -> io::Result<()> {
        self.refresh(native, tip, import, root, settings, None)
    }

    fn refresh(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
        requested: Option<Hash64>,
    ) -> io::Result<()> {
        let Some(policy) = self.policy else { return Ok(()) };
        self.view = None;
        self.packets.clear();
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if head.daa_score < policy.activation_daa {
            self.seats.clear();
            self.cancel_sessions();
            while self.replies.take().is_some() {}
            return Ok(());
        }
        let plans = SchedulePlan::read_all(native, &policy, tip)?;
        self.seats.retain(|id, seat| {
            let Some(plan) = plans.iter().find(|plan| plan.round().round_ref() == *id) else { return false };
            seat.invalidate_view(head.blue_score, plan.timing().exchange_through);
            head.blue_score < plan.timing().deadline_exclusive
        });
        // A retired plan can no longer absorb its own response. Release
        // completed slots here, without keeping any history reader alive.
        for _ in 0..4 {
            if self.replies.take_if(|q| q.import != import || !self.seats.contains_key(&q.round)).is_none() { break; }
        }
        let mut error = None;
        let mut active = plans.iter().filter(|plan| {
            requested.is_none_or(|id| id == plan.round().round_ref())
                && head.blue_score < plan.timing().deadline_exclusive
        }).peekable();
        if active.peek().is_some() {
            // All windows here consume the very same accepted prefix. Open
            // it once per turn, never cache that authority across turns.
            // Each plan still checks its own funding, keys and anchor.
            let mut visited = false;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                if visited { return Err(io::Error::other("repeated SCHEDULE state callback")); }
                visited = true;
                for plan in active.by_ref() {
                    handover_votes::current(native, tip, import)?;
                    if let Err(e) = self.prepare(native, (tip, import), root, settings, state, plan, head.blue_score) {
                        if let Some(seat) = self.seats.get_mut(&plan.round().round_ref()) {
                            seat.view = None;
                        }
                        // Missing local materials affect this round alone.
                        error.get_or_insert(e);
                    }
                }
                Ok(())
            })?;
            if !visited { return Err(io::ErrorKind::WouldBlock.into()); }
        }
        handover_votes::current(native, tip, import)?;
        retire_transfers(&mut self.lanes, &self.seats, (tip, import), requested);
        if requested.is_some() {
            if let Some(error) = error { return Err(error); }
            self.view = Some((tip, import));
            return Ok(());
        }
        // Only a full pass can retire a sibling's stale fetch. A targeted
        // inbound refresh deliberately leaves other seats unprepared.
        for _ in 0..4 {
            if self.replies.take_if(|q| self.seats.get(&q.round).is_none_or(|seat| {
                seat.view != Some((tip, import)) || seat.local != q.local
                    || seat.peers.get(q.sender) != Some(&q.peer)
                    || seat.packet.as_ref().is_none_or(|(id, _)| *id != q.token)
            })).is_none() {
                break;
            }
        }
        self.view = Some((tip, import));
        let view = (tip, import);
        // Only a complete refresh has reauthorized all live plans. Never
        // cancel a sibling just because an inbound fetch named one round.
        self.dials.retain(|key, peer, address| {
            self.seats.get(&key.round).is_some_and(|seat| seat.matches(view, key, peer, address))
        });
        // Continue one live peer per turn without consuming the new-round
        // dial opportunity or spending this turn draining a closed lane.
        for _ in 0..self.lanes.len() {
            let peer = self.next_lane;
            self.next_lane = (peer + 1) % self.lanes.len();
            let Some(item) = self.lanes[peer].take() else { continue };
            if let Some(seat) = self.seats.get_mut(&item.round)
                && let Err(e) = seat.advance(root, native, view, &mut self.lanes, *item)
            {
                error.get_or_insert(e);
            }
            break;
        }
        self.dial = !self.dial;
        if let Some(ready) = self.dials.take(|_| true) {
            if let Some(seat) = self.seats.get_mut(&ready.key.round) {
                seat.resume(root, native, view, &mut self.lanes, &mut self.replies, ready)?;
            }
        } else if self.dial && let Some((id, peer, action)) = self.turns.pick(&self.seats, |seat, peer| {
            seat.next_action(view, peer, self.lanes[peer].is_some(), self.dials.busy(peer), self.replies.busy(peer))
        }) {
            let seat = self.seats.get_mut(&id).ok_or(io::ErrorKind::WouldBlock)?;
            let key = Opening { view, round: id, local: seat.local, action };
            handover_votes::current(native, tip, import)?;
            self.dials.start(key, peer, seat.peers[peer], TIMEOUT, self.wake.clone())?;
            self.turns.started(peer, id, action);
            if let Action::Transfer(i) = action { seat.next.started(i); }
        }
        error.map_or(Ok(()), Err)
    }

    fn prepare(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        state: &PalwChainStateV2,
        plan: &SchedulePlan,
        blue: u64,
    ) -> io::Result<()> {
        let (tip, import) = view;
        if state.last_point().is_none_or(|p| p.block != tip || p.blue_score != blue) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let round = plan.round();
        let timing = plan.timing();
        let limits = plan.limits();
        if !native.palw_schedule_service_backed(tip, plan.assignment())? {
            return Err(io::Error::other("unfunded SCHEDULE service seats"));
        }
        let freeze_at = state.pending_schedule_freeze(round.generation, round.round)?;
        let keys = if freeze_at.as_ref().is_some_and(|(block, _)| *block != tip) {
            plan.retained_keys(state)?
        } else {
            plan.check_anchor(native, state)?;
            plan.roster_keys(state)?
        };
        let signer = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
        let Some(local) = keys.iter().position(|k| k.as_slice() == signer.verification_key.as_slice()) else { return Ok(()) };
        let channel = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-channel-SCHEDULE-87.seed"))?);
        let channels = plan.channel_keys();
        if channels[local].as_slice() != channel.verification_key.as_slice() {
            return Err(io::Error::other("SCHEDULE channel differs from selected binding"));
        }
        let peers = match settings {
            Settings::Pinned(p) if p.successor == plan.assignment() && p.slot == local => p.peers,
            Settings::Pinned(_) => return Ok(()),
            Settings::Follow(p) => {
                p.route(channels, channel.verification_key.as_slice())?.ok_or_else(|| io::Error::other("missing SCHEDULE route"))?.1
            }
        };
        let storage = read_key(&root.join("common-87-keys/storage.key"))?;
        let id = round.round_ref();
        let bytes = id.as_bytes();
        custody::prepare(root, &round, &timing, blue, local, &signer.verification_key, &storage)?;
        let seat = self.seats.entry(id).or_insert_with(|| Seat {
            round,
            channels: *channels,
            local,
            peers,
            exchange_open: false,
            view: None,
            transfers: [false; 40],
            next: Default::default(),
            packet: None,
            monitor: [false; 4],
            responses: Default::default(),
            response_leases: Default::default(),
            max_row: 0,
        });
        if seat.local != local || &seat.channels != channels || seat.peers != peers {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "SCHEDULE route changed for a retained round"));
        }
        seat.view = Some(view);
        seat.exchange_open = blue < timing.exchange_through;
        seat.max_row = kaspa_consensus_core::palw_tb1::release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES;
        let coords = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        let window = window::Window::at(timing, blue, plan.evidence_until_exclusive_daa());
        let mut add = |name: String, payload: Vec<u8>| {
            if let Some(window) = window {
                self.packets.insert((plan.assignment(), name), (window, payload));
            }
        };
        if blue < timing.ready_through {
            seat.retire_packet();
            if !seat.exchange_open {
                let mut error = None;
                for dealer in 0..4 {
                    match custody::public_packets(
                        root,
                        native,
                        tip,
                        import,
                        blue,
                        &round,
                        &timing,
                        roster,
                        local,
                        dealer,
                        &signer,
                        &storage,
                        limits.max_span,
                        limits.max_entries as usize,
                    ) {
                        Ok(packets) => {
                            for (name, bytes) in packets {
                                add(name, bytes);
                            }
                        }
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                }
                if let Some(e) = error {
                    return Err(e);
                }
            }
            return Ok(());
        }
        let Some((block, freeze)) = freeze_at else {
            seat.retire_packet();
            return Ok(());
        };
        // Serving a release is authorized anew for each tip/import epoch, even
        // when a branch returns to an earlier vote or loses its reservation.
        let previous = seat.packet.take();
        let dir = custody::custody(root, &round);
        let prepared = if tip == block {
            plan.prepare_on_branch(native, block, state, roster, &bytes)?
        } else {
            let Some(prepared) = plan.retained_preparation(state, roster, &bytes)? else { return Ok(()) };
            prepared
        };
        let qualification = prepared.qualification();
        let freeze_id = freeze.tb1_freeze_id(id, &qualification.root(), block);
        if blue < timing.release_from {
            let vote = release::record_schedule_vote(
                &dir,
                native,
                tip,
                import,
                state,
                &round,
                &timing,
                &freeze,
                block,
                &prepared,
                local as u8,
                &signer,
            )?;
            seat.packet = previous.clone();
            seat.expose(freeze_id, vote);
            seat.finish_fetch(&mut self.replies, import, freeze_id, |sender, packet| {
                kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::valid_schedule_vote(
                    &keys, freeze_id, sender, packet,
                )
            });
            let rows = votes::freeze_rows(&dir, freeze_id, local, &keys, &seat.responses)?;
            // Also count authenticated rows restored from the vote journal.
            // These hints cannot substitute for the ordinary quorum checks.
            seat.monitor = rows.each_ref().map(Option::is_some);
            if let Some(payload) = release::collect_schedule_votes(
                native,
                tip,
                import,
                state,
                &round,
                &timing,
                &freeze,
                block,
                &prepared,
                rows.each_ref().map(Option::as_deref),
            )? {
                retain_once(&dir, &format!("quorum-{freeze_id}"), &borsh::to_vec(&rows)?)?;
                seat.monitor = [true; 4];
                add(format!("schedule-freeze-{id}.packet"), payload);
            }
        } else {
            let Some(stability) = round.find_stability(
                native,
                tip,
                &prepared,
                timing,
                usize::try_from(limits.max_span).map_err(io::Error::other)?,
                limits.max_entries as usize,
                limits.max_entries as usize,
            )?
            else {
                return Ok(());
            };
            let shares = custody::shares(root, &round, local, qualification.dealers(), &signer.verification_key, &storage)?;
            let row = release::sign_schedule_release(
                &dir,
                native,
                tip,
                import,
                state,
                &round,
                &timing,
                &freeze,
                block,
                &stability,
                &prepared,
                local as u8,
                &signer,
                &shares,
                limits.max_release_message as usize,
            )?;
            retain_once(&dir, &format!("released-{freeze_id}-{local}"), &row)?;
            let token = Hash64::from_bytes(
                *blake2b_simd::blake2b(&[b"schedule-row".as_slice(), freeze_id.as_byte_slice()].concat()).as_array(),
            );
            seat.packet = previous.clone();
            seat.expose(token, row);
            // Check every incoming row, even after our first paid batch has
            // been fixed. A branch replay can still expose a second signed
            // value for the identical freeze and holder.
            use kaspa_consensus_core::palw_tb1::release_batch_carrier::{
                common_conflict::compose_schedule_payload, schedule_release_row,
            };
            seat.finish_fetch(&mut self.replies, import, token, |sender, packet| {
                schedule_release_row(qualification, freeze_id, sender, packet, limits.max_release_message as usize).is_some()
            });
            for (sender, response) in seat.responses.iter_mut().enumerate() {
                if sender == local { continue; }
                let valid = |packet: &[u8]| {
                    schedule_release_row(qualification, freeze_id, sender, packet, limits.max_release_message as usize).is_some()
                };
                let name = format!("peer-release-{freeze_id}-{sender}");
                let prior = super::funding::bounded_packet(&dir.join(&name), seat.max_row)?;
                if let Some(retained) = prior.as_deref() {
                    if !valid(retained) {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "retained SCHEDULE release differs from its original seat"));
                    }
                    if response.as_deref() == Some(retained) { continue; }
                }
                // A restart between receiving two peers and pinning the
                // complete quorum must not require both peers to return.
                // An unverified reply also cannot erase a verified share.
                let Some(packet) = response.as_deref().filter(|packet| valid(packet)) else {
                    *response = prior;
                    seat.response_leases[sender] = None;
                    continue;
                };
                let Some(prior) = prior else {
                    retain_once(&dir, &name, packet)?;
                    continue;
                };
                if let Some(evidence) = compose_schedule_payload(&prior, packet)
                    && native.palw_tb1_check_conflict_packet(tip, &evidence)? == Some((plan.assignment(), sender as u8))
                {
                    retain_once(root, &format!("schedule-conflict-{}-{sender}.packet", plan.assignment()), &evidence)?;
                }
            }
            let rows = votes::quorum(&dir, token, seat.max_row)?.unwrap_or_else(|| seat.responses.clone());
            seat.monitor = rows.each_ref().map(Option::is_some);
            if rows.iter().flatten().count() >= 3 {
                let payload = release::collect_schedule_releases(
                    native,
                    tip,
                    import,
                    state,
                    &round,
                    &timing,
                    &freeze,
                    block,
                    &stability,
                    &prepared,
                    &rows.each_ref().map(Option::as_deref),
                    limits.publication(),
                )?;
                retain_once(&dir, &format!("quorum-{token}"), &borsh::to_vec(&rows)?)?;
                seat.monitor = [true; 4];
                add(format!("schedule-batch-{id}.packet"), payload);
            }
        }
        Ok(())
    }

    pub(super) fn receive_early(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
        mut stream: TimedStream,
    ) -> io::Result<()> {
        let mut id = [0; 64];
        stream.read_exact(&mut id)?;
        self.refresh(native, tip, import, root, settings, Some(Hash64::from_bytes(id)))?;
        self.receive_round(native, tip, import, root, stream, id)
    }

    pub(super) fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        mut stream: TimedStream,
    ) -> io::Result<()> {
        let mut id = [0; 64];
        stream.read_exact(&mut id)?;
        self.receive_round(native, tip, import, root, stream, id)
    }

    fn receive_round(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        mut stream: TimedStream,
        id: [u8; 64],
    ) -> io::Result<()> {
        let seat = self
            .seats
            .get_mut(&Hash64::from_bytes(id))
            .filter(|s| s.view == Some((tip, import)) && self.view == Some((tip, import)))
            .ok_or_else(|| io::Error::other("unknown SCHEDULE exchange round"))?;
        let mut h = [0; 3];
        stream.read_exact(&mut h)?;
        let [phase, from, to] = h;
        handover_votes::current(native, tip, import)?;
        if phase == FETCH {
            if usize::from(to) != seat.local || from == to || from >= 4 {
                return Err(io::Error::other("invalid SCHEDULE fetch"));
            }
            let mut token = [0; 64];
            stream.read_exact(&mut token)?;
            let row = seat.packet.as_ref().filter(|(id, _)| id.as_bytes() == token).map(|(_, row)| row.as_slice()).unwrap_or(&[]);
            let len = u32::try_from(row.len()).map_err(io::Error::other)?.to_be_bytes();
            self.replies.dispatch(native, stream, [&len, row], None,
                move |api| handover_votes::current(api, tip, import))
        } else if usize::from(from.min(to)) < seat.local {
            let peer = usize::from(from.min(to));
            seat.advance(root, native, (tip, import), &mut self.lanes, Transfer {
                view: (tip, import), round: Hash64::from_bytes(id), local: seat.local, address: seat.peers[peer],
                header: h, index: None, stream: stream.cooperative(), written: 0, progress: None,
            })
        } else {
            Err(io::Error::other("unexpected SCHEDULE dialer"))
        }
    }
}
