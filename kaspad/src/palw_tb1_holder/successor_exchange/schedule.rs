//! SCHEDULE is selected independently of the three mining and handover rounds.
//! The normal custody listener also serves this purpose's encrypted dealer
//! exchanges and already authorized public freeze votes / release rows.
use super::{Settings, TimedStream, handover_votes, read_key, retain_once};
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
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

pub(super) const TAG: &[u8; 4] = b"TSX1";
const FETCH: u8 = 5;
const TIMEOUT: Duration = Duration::from_millis(700);
type View = (Hash64, u64);

struct Seat {
    round: ScheduleRound,
    channels: [[u8; 2592]; 4],
    local: usize,
    peers: [SocketAddr; 4],
    exchange_open: bool,
    view: View,
    transfers: [bool; 40],
    next: usize,
    packet: Option<(Hash64, Vec<u8>)>,
    responses: [Option<Vec<u8>>; 4],
    max_row: usize,
}

impl Seat {
    fn request(&self, root: &Path, stream: &mut TimedStream, phase: u8, sender: usize, recipient: usize) -> io::Result<()> {
        if !self.exchange_open
            || phase >= FETCH
            || sender >= 4
            || recipient >= 4
            || sender == recipient
            || (sender != self.local && recipient != self.local)
        {
            return Err(io::Error::other("closed or invalid SCHEDULE route"));
        }
        let channel = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-channel-SCHEDULE-87.seed"))?);
        let storage = read_key(&root.join("common-87-keys/storage.key"))?;
        custody::transfer(
            root,
            &self.round,
            &self.channels,
            (phase as usize).checked_sub(1),
            sender,
            recipient,
            self.local,
            &channel,
            &storage,
            stream,
        )
    }

    fn connect(&self, peer: usize, header: [u8; 3]) -> io::Result<TimedStream> {
        let mut s = TimedStream::new(TcpStream::connect_timeout(&self.peers[peer], TIMEOUT)?, TIMEOUT)?;
        s.write_all(TAG)?;
        s.write_all(self.round.round_ref().as_byte_slice())?;
        s.write_all(&header)?;
        Ok(s)
    }

    fn exchange(&mut self, root: &Path) -> io::Result<()> {
        if let Some((id, _)) = &self.packet {
            let peer = self.next % 4;
            self.next = self.next.wrapping_add(1);
            if peer == self.local {
                return Ok(());
            }
            let mut s = self.connect(peer, [FETCH, self.local as u8, peer as u8])?;
            s.write_all(id.as_byte_slice())?;
            let mut width = [0; 4];
            s.read_exact(&mut width)?;
            let width = u32::from_be_bytes(width) as usize;
            if width == 0 {
                return Ok(());
            }
            if width > self.max_row {
                return Err(io::Error::other("oversized SCHEDULE response"));
            }
            let mut bytes = vec![0; width];
            s.read_exact(&mut bytes)?;
            // Peers are polled repeatedly. Only the native quorum/batch verifier
            // below can admit a row to a paid transaction.
            self.responses[peer] = Some(bytes);
        } else if self.exchange_open {
            let Some(i) = (0..40).map(|n| (self.next + n) % 40).find(|&i| i % 4 > self.local && !self.transfers[i]) else {
                return Ok(());
            };
            self.next = (i + 1) % 40;
            let peer = i % 4;
            let (from, to) = if i % 8 < 4 { (self.local, peer) } else { (peer, self.local) };
            let phase = (i / 8) as u8;
            let mut s = self.connect(peer, [phase, from as u8, to as u8])?;
            self.request(root, &mut s, phase, from, to)?;
            self.transfers[i] = true;
        }
        Ok(())
    }

    // Pin the witnesses for a funded outpoint. Re-read and authenticate that
    // same quorum after restart even if additional honest seats have since joined.
    fn rows(&self, dir: &Path, token: Hash64) -> io::Result<[Option<Vec<u8>>; 4]> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(format!("quorum-{token}")))
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(self.responses.clone()),
            Err(e) => return Err(e),
        };
        let cap = 4 * (self.max_row + 5);
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > cap as u64 {
            return Err(io::Error::other("invalid retained SCHEDULE quorum length"));
        }
        let mut bytes = Vec::new();
        file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > cap {
            return Err(io::Error::other("oversized retained SCHEDULE quorum"));
        }
        borsh::from_slice(&bytes)
    }

    fn expose(&mut self, id: Hash64, row: Vec<u8>) {
        if self.packet.as_ref().is_none_or(|(prior, _)| *prior != id) {
            self.responses = Default::default();
        }
        self.responses[self.local] = Some(row.clone());
        self.packet = Some((id, row));
    }
}

pub(super) struct Worker {
    policy: Option<SchedulePolicy>,
    seats: BTreeMap<Hash64, Seat>,
    packets: BTreeMap<(Hash64, String), Vec<u8>>,
    view: Option<View>,
    cursor: usize,
    dial: bool,
}

impl Worker {
    pub(super) fn new(policy: Option<SchedulePolicy>) -> Self {
        Self { policy, seats: Default::default(), packets: Default::default(), view: None, cursor: 0, dial: false }
    }
    pub(super) fn enabled(&self) -> bool {
        self.policy.is_some()
    }
    pub(super) fn packet(&self, tip: Hash64, import: u64, assignment: Hash64, name: &str) -> Option<Vec<u8>> {
        if self.view != Some((tip, import)) {
            return None;
        }
        self.packets.get(&(assignment, name.to_string())).cloned()
    }

    pub(super) fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
    ) -> io::Result<()> {
        let Some(policy) = self.policy else { return Ok(()) };
        self.view = None;
        self.packets.clear();
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if head.daa_score < policy.activation_daa {
            self.seats.clear();
            return Ok(());
        }
        let plans = SchedulePlan::read_all(native, &policy, tip)?;
        self.seats.retain(|id, _| {
            plans.iter().any(|plan| plan.round().round_ref() == *id && head.blue_score < plan.timing().deadline_exclusive)
        });
        let mut error = None;
        for plan in plans {
            if head.blue_score >= plan.timing().deadline_exclusive {
                continue;
            }
            let result = native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                self.prepare(native, (tip, import), root, settings, state, &plan, head.blue_score)
            });
            if let Err(e) = result {
                error.get_or_insert(e);
            }
        }
        handover_votes::current(native, tip, import)?;
        self.view = Some((tip, import));
        self.dial = !self.dial;
        if self.dial && !self.seats.is_empty() {
            let index = self.cursor % self.seats.len();
            self.cursor = self.cursor.wrapping_add(1);
            let seat = self.seats.values_mut().nth(index).unwrap();
            if seat.view == (tip, import) {
                seat.exchange(root)?;
            }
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
        let round = plan.round();
        let timing = plan.timing();
        let limits = plan.limits();
        if !native.palw_schedule_service_backed(tip, plan.assignment())? {
            return Err(io::Error::other("unfunded SCHEDULE service seats"));
        }
        plan.check_anchor(native, state)?;
        let keys = plan.roster_keys(state)?;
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
            view,
            transfers: [false; 40],
            next: 0,
            packet: None,
            responses: Default::default(),
            max_row: 0,
        });
        seat.view = view;
        seat.exchange_open = blue < timing.exchange_through;
        seat.max_row = kaspa_consensus_core::palw_tb1::release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES;
        let coords = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        let mut add = |name: String, payload: Vec<u8>| {
            self.packets.insert((plan.assignment(), name), payload);
        };
        if blue < timing.ready_through {
            seat.packet = None;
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
        let Some((block, freeze)) = state.pending_schedule_freeze(round.generation, round.round)? else {
            seat.packet = None;
            return Ok(());
        };
        // Serving a release is authorized anew for each tip/import epoch, even
        // when a branch returns to an earlier vote or loses its reservation.
        let previous = seat.packet.take();
        let dir = custody::custody(root, &round);
        native.palw_tb1_read_schedule_state(tip, block, &mut |original| {
            let prepared = plan.prepare_on_branch(native, block, original, roster, &bytes)?;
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
                let rows = seat.rows(&dir, freeze_id)?;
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
                for (sender, packet) in seat.responses.iter().enumerate() {
                    let Some(packet) = packet.as_ref() else { continue };
                    if sender == local
                        || schedule_release_row(qualification, freeze_id, sender, packet, limits.max_release_message as usize)
                            .is_none()
                    {
                        continue;
                    }
                    let name = format!("peer-release-{freeze_id}-{sender}");
                    let Some(prior) = super::funding::bounded_packet(&dir.join(&name), seat.max_row)? else {
                        retain_once(&dir, &name, packet)?;
                        continue;
                    };
                    if prior == *packet {
                        continue;
                    }
                    if let Some(evidence) = compose_schedule_payload(&prior, packet)
                        && native.palw_tb1_check_conflict_packet(tip, &evidence)? == Some((plan.assignment(), sender as u8))
                    {
                        retain_once(root, &format!("schedule-conflict-{}-{sender}.packet", plan.assignment()), &evidence)?;
                    }
                }
                let rows = seat.rows(&dir, token)?;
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
                    add(format!("schedule-batch-{id}.packet"), payload);
                }
            }
            Ok(())
        })
    }

    pub(super) fn receive(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        let mut id = [0; 64];
        stream.read_exact(&mut id)?;
        let seat = self
            .seats
            .get(&Hash64::from_bytes(id))
            .filter(|s| s.view == (tip, import) && self.view == Some((tip, import)))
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
            handover_votes::current(native, tip, import)?;
            stream.write_all(&(u32::try_from(row.len()).map_err(io::Error::other)?).to_be_bytes())?;
            stream.write_all(row)
        } else if usize::from(from.min(to)) < seat.local {
            seat.request(root, stream, phase, usize::from(from), usize::from(to))
        } else {
            Err(io::Error::other("unexpected SCHEDULE dialer"))
        }
    }
}
