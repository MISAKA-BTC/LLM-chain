//! A continuation exists only after private_attempt has reserved this exact
//! route. Nothing here can allocate a new attempt, start a different round,
//! regenerate a signed vote or authorize a new TCP connection.
use super::super::dial::Connected;
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Private {
    pub(super) tip: Hash64,
    pub(super) import: u64,
    // Local policy from the originally selected lease, never from the peer.
    pub(super) resident: bool,
    pub(super) route: Route,
    pub(super) claim: Option<Hash64>,
    pub(super) vote: Option<Hash64>,
}

use crate::palw_tb1_holder::vss_exchange::Guarded;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::CommonProgress;

pub(super) struct Conversation {
    pub(super) key: Private,
    pub(super) peer: usize,
    pub(super) address: SocketAddr,
    pub(super) outgoing: bool,
    pub(super) stream: TimedStream,
    pub(super) written: usize,
    pub(super) progress: Option<CommonProgress>,
}

pub(super) enum Source {
    Dial(Connected<Private>),
    Resume(Box<Conversation>),
}

impl Source {
    // Only a live, untouched resident dial can yield a turn on a positive
    // phase transition. A missing round, a partial frame or a failed connect
    // says nothing about the state of the original obligation.
    fn superseded(&self, selected: Option<Stage>, seat: usize, short_accepted: bool, now: Instant) -> bool {
        let Self::Dial(dial) = self else { return false };
        if !dial.key.resident || !dial.can_wait(now) {
            return false;
        }
        let route = dial.key.route;
        match (dial.key.vote, selected) {
            (None, Some(Stage::Packets | Stage::Publication)) => {
                (route.cross == 255 || route.cross < 4) && dial.permit.is_none()
            }
            (Some(_), Some(Stage::Publication)) => {
                short_accepted && route.cross == publication::SHORT_ROUTE && usize::from(route.sender) == seat && dial.permit.is_some()
            }
            _ => false,
        }
    }
}

// A connected socket owns the ordinary turn unless the pre-write phase
// explicitly yields it. WouldBlock alone could also follow a durable debit,
// a partial write, or a selection change.
#[derive(Default)]
pub(super) enum DialTurn {
    #[default]
    Taken,
    Parked,
    Expired,
    Superseded,
}

impl DialTurn {
    fn yields(&self, result: &io::Result<()>) -> bool {
        match (self, result) {
            (Self::Expired | Self::Superseded, Ok(())) => true,
            (Self::Parked, Err(e)) => e.kind() == io::ErrorKind::WouldBlock,
            _ => false,
        }
    }

    pub(super) fn finish(
        self,
        dial: io::Result<()>,
        current: impl FnOnce() -> io::Result<()>,
        other: impl FnOnce() -> io::Result<bool>,
    ) -> io::Result<()> {
        if !self.yields(&dial) {
            return dial;
        }
        current()?;
        // An idle sibling cannot clear a parked socket's history wait.
        if other()? { Ok(()) } else { dial }
    }
}

// Each purpose gets its own peer lanes. The route (including full
// round ID) is fixed before taking ownership of a stream.
#[derive(Default)]
pub(super) struct Sessions {
    lanes: [Option<Box<Conversation>>; 8],
    // A slot moves here from Dials only before the first write. It still
    // occupies that peer's outgoing slot, including any reply reservation.
    waiting: [Option<Box<Connected<Private>>>; 4],
    cursor: usize,
}

// The remote framer needs both the tag and the complete route. Resuming
// the private dialogue itself never sends the route a second time.
fn send_route(
    stream: &mut TimedStream, written: &mut usize, body: &[u8], current: &impl Fn() -> io::Result<()>,
) -> io::Result<bool> {
    if body.len() != ROUTE_BYTES || *written > TAG.len() + ROUTE_BYTES {
        return Err(bad("invalid private route extent"));
    }
    if *written == TAG.len() + ROUTE_BYTES {
        return Ok(true);
    }
    let mut frame = [0; TAG.len() + ROUTE_BYTES];
    frame[..TAG.len()].copy_from_slice(TAG);
    frame[TAG.len()..].copy_from_slice(body);
    while *written < frame.len() {
        current()?;
        match stream.write(&frame[*written..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => *written += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    stream.request_sent();
    Ok(true)
}

impl Sessions {
    pub(super) fn busy(&self, purpose: u8, peer: usize) -> bool {
        self.lanes[usize::from(purpose) * 4 + peer].is_some()
    }

    pub(super) fn pending(&self) -> bool {
        self.lanes.iter().any(Option::is_some) || self.waiting.iter().any(Option::is_some)
    }

    pub(super) fn waiting_for_view(&self, peer: usize) -> bool {
        self.waiting.get(peer).is_none_or(Option::is_some)
    }

    pub(super) fn retain_waiting(&mut self, now: Instant, keep: impl Fn(Private) -> bool) {
        for lane in &mut self.waiting {
            if lane.as_ref().is_some_and(|dial| !dial.can_wait(now) || !keep(dial.key)) {
                *lane = None;
            }
        }
    }

    pub(super) fn retain_selected(
        &mut self,
        now: Instant,
        tip: Hash64,
        epoch: u64,
        selected: &std::collections::BTreeSet<Hash64>,
    ) {
        let live = |k: Private| k.import == epoch && selected.contains(&k.route.lease);
        self.retain_waiting(now, |k| live(k) && (k.tip == tip || k.resident));
        // A different conversation can consume this turn. Release all
        // withdrawn leases before their successors compete for a peer.
        for lane in &mut self.lanes {
            if lane.as_ref().is_some_and(|item| !live(item.key) || item.stream.request_expired(now)) {
                *lane = None;
            }
        }
    }

    pub(super) fn pause(&mut self) {
        let now = Instant::now();
        for lane in &mut self.lanes {
            if let Some(item) = lane
                && !item.stream.pause_for_history(now)
            {
                *lane = None;
            }
        }
    }

    pub(super) fn resume(&mut self) {
        for lane in &mut self.lanes {
            if let Some(item) = lane
                && !item.stream.resume_after_history()
            {
                *lane = None;
            }
        }
    }

    pub(super) fn take(&mut self, eligible: impl Fn(Private) -> bool) -> Option<Source> {
        let total = self.lanes.len() + self.waiting.len();
        for _ in 0..total {
            let i = self.cursor;
            self.cursor = (i + 1) % total;
            if i >= self.lanes.len() {
                if let Some(dial) = self.waiting[i - self.lanes.len()].take()
                    && dial.can_wait(Instant::now()) && eligible(dial.key)
                {
                    return Some(Source::Dial(*dial));
                }
                continue;
            }
            if let Some(item) = self.lanes[i].take()
                && eligible(item.key)
            {
                return Some(Source::Resume(item));
            }
        }
        None
    }

    fn put(&mut self, item: Conversation) -> io::Result<()> {
        self.park(Box::new(item))
    }

    fn park(&mut self, item: Box<Conversation>) -> io::Result<()> {
        let lane = &mut self.lanes[usize::from(item.key.route.purpose) * 4 + item.peer];
        if lane.is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        *lane = Some(item);
        Ok(())
    }

    // take() has already advanced the fairness cursor. A provisional
    // snapshot miss must not discard the reserved transfer or rewind it.
    // A read-only miss on a resident descendant can retain a connection
    // but must never advance its anchor, offset or original dispatch cut.
    fn after_read<T>(
        &mut self,
        turn: &mut DialTurn,
        source: Source,
        tip: Hash64,
        epoch: u64,
        result: io::Result<Option<T>>,
        extends: impl FnOnce(Hash64, Hash64) -> io::Result<bool>,
        current: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<(Source, T)>> {
        match result {
            Ok(snapshot) => Ok(snapshot.map(|snapshot| (source, snapshot))),
            Err(error) => {
                let key = match &source {
                    Source::Resume(item) => item.key,
                    Source::Dial(dial) => dial.key,
                };
                if error.kind() == io::ErrorKind::WouldBlock
                    && key.import == epoch
                    && (key.tip == tip || (key.resident && extends(key.tip, tip)?))
                {
                    current()?;
                    let now = Instant::now();
                    match source {
                        Source::Resume(item) if !item.stream.request_expired(now) => self.park(item)?,
                        Source::Dial(dial) if dial.can_wait(now) => {
                            let lane = self.waiting.get_mut(dial.peer).ok_or(io::ErrorKind::InvalidData)?;
                            if lane.is_some() {
                                return Err(bad("duplicate outstanding private connection"));
                            }
                            *lane = Some(Box::new(dial));
                            *turn = DialTurn::Parked;
                        }
                        _ => {}
                    }
                }
                Err(error)
            }
        }
    }

    pub(super) fn advance(
        &mut self,
        mut item: Conversation,
        root: &Path,
        custody: &DealerCustody<'_>,
        clock: kaspa_consensus_core::palw_fast_final600::ConsensusTimeMs,
        channel: &MLDSA87KeyPair,
        storage: &[u8; 32],
        body: &[u8],
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let route = item.key.route;
        current()?;
        if item.outgoing && !send_route(&mut item.stream, &mut item.written, body, &current)? {
            return self.put(item);
        }
        current()?;
        item.progress = custody.advance_transfer(
            clock,
            (route.cross != 255).then_some(usize::from(route.cross)),
            usize::from(route.sender),
            usize::from(route.recipient),
            channel,
            storage,
            &mut Guarded { stream: &mut item.stream, current: &current },
            item.progress.take(),
        )?;
        current()?;
        if item.progress.is_some() {
            return self.put(item);
        }
        retain_once(root, &format!("fast-cycle-transfer-{}", route.id()?), body)
    }
}

impl ActiveWorker {
    pub(super) fn resume_private(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        settings: &Settings,
        source: Source,
        turn: &mut DialTurn,
    ) -> io::Result<()> {
        let (key, peer, address, outgoing) = match &source {
            Source::Dial(dial) => (dial.key, dial.peer, dial.address, true),
            Source::Resume(item) => (item.key, item.peer, item.address, item.outgoing),
        };
        let Private { tip: parent, import, route, claim, vote, resident } = key;
        if import != epoch {
            return Ok(());
        }
        let result = view::read_for_route(native, &self.params, tip, epoch, route.lease, route.sequence, route.purpose, route.round);
        let Some((source, snapshot)) = self.sessions.after_read(
            turn, source, tip, epoch, result,
            |previous, next| dispatch::extends_selection(native, (previous, import), (next, epoch), resident),
            || view::current(native, tip, epoch),
        )? else { return Ok(()) };
        if snapshot.lease.lease.resident() != resident {
            return Err(bad("private continuation differs from the original lease contract"));
        }
        if parent != tip {
            if !dispatch::extends_selection(native, (parent, import), (tip, epoch), resident)? {
                // Drop the socket and any reply permit. A missing historical
                // link is not permission to rebind a partially sent request.
                return Ok(());
            }
            view::current(native, tip, epoch)?;
        }
        let Some(seat) = self.seat(&snapshot) else { return Ok(()) };
        let daa = native.get_virtual_daa_score();
        if snapshot.lease.id() != route.lease
            || daa >= snapshot.lease.lease.original_service_until_exclusive_daa
            || usize::from(route.sender.min(route.recipient)) != seat.min(peer)
            || usize::from(route.sender.max(route.recipient)) != seat.max(peer)
            || seat == peer
            || (seat < peer) != outgoing
            || self.peers(settings, &snapshot, seat)?[peer] != address
        {
            return Ok(());
        }
        let Some((cycle, round)) = route.retained_round(snapshot.lease.id(), &snapshot.cycles, claim)? else {
            return Ok(());
        };
        let purpose = usize::from(route.purpose);
        let stage = if vote.is_some() { Stage::Publication } else { Stage::Exchange };
        let selected = Stage::selected(&self.authority, &snapshot, cycle, round);
        if !self.authority.has_round_slot(route.lease, claim, &round.round) {
            return Ok(());
        }
        if source.superseded(selected, seat, round.short_freeze.is_some(), Instant::now()) {
            // This branch is before any new debit, custody I/O or write.
            // Drop the old socket and permit on return. The caller rechecks
            // the view and excludes this round from the one remaining probe.
            self.authority.check_dispatch(snapshot.point.daa_score)?;
            view::current(native, tip, epoch)?;
            if daa < snapshot.point.daa_score || native.get_virtual_daa_score() != daa {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.authority.check_retained_round(daa, route.lease, claim, &round.round)?;
            *turn = DialTurn::Superseded;
            return Ok(());
        }
        if selected != Some(stage) { return Ok(()); }
        // A temporary Original lookup wait keeps the same permit and socket
        // cutoff. A completed lookup with an expired duty retires this route.
        let result = DutyWindow::read(native, &snapshot, cycle, round, &self.authority).map(Some);
        let Some((source, window)) = self.sessions.after_read(
            turn, source, tip, epoch, result,
            |previous, next| dispatch::extends_selection(native, (previous, import), (next, epoch), resident),
            || view::current(native, tip, epoch),
        )? else { return Ok(()) };
        if !window.open(native)? {
            *turn = DialTurn::Expired;
            return Ok(());
        }
        let Some(channels) = self.channels(native, settings, &snapshot, purpose)? else { return Ok(()) };
        self.authority.round(&self.root, window.debit_daa(native)?, route.lease, claim, &round.round)?;
        let body = borsh::to_vec(&route)?;
        let current = || window.check(native);
        let timeout = Duration::from_secs(2);
        if let Some(expected) = vote {
            let Source::Dial(mut dial) = source else {
                return Err(bad("unexpected short vote continuation"));
            };
            if route.cross != publication::SHORT_ROUTE
                || usize::from(route.sender) != seat
                || round.short_freeze.is_some()
                || self.short_replies.busy(peer)
                || cycle.review.is_some_and(|r| r.bounds().map_or(true, |b| snapshot.clock.0 > b[6]))
            {
                return Ok(());
            }
            let path = self.root.join(publication::vote_name(route.round, seat));
            let Some(signed) = bounded_packet(&path, publication::VOTE_BYTES)? else { return Ok(()) };
            if digest(&signed) != expected {
                return Err(bad("retained short vote changed during connect"));
            }
            publication::check_vote(&snapshot, round, seat, &signed)?;
            let permit = dial.permit.take().ok_or_else(|| bad("short-vote connection lost reply reservation"))?;
            let statement = digest(&signed[..kaspa_consensus_core::palw_tb1::fast_cycle_release::SHORT_MESSAGE_BYTES]);
            return self.short_replies.dispatch(native, dial.stream(timeout)?, [TAG, &body, &signed],
                Some((peer, publication::ShortReply { epoch, route, claim, statement }, permit)), move |api| window.check(api));
        }

        if route.cross != 255 && route.cross >= 4 {
            return Err(bad("invalid private exchange continuation"));
        }
        let path = format!("fast-cycle-transfer-{}", digest(&body));
        // A repeated incoming request may be recovering a lost receipt.
        if outgoing && let Some(sent) = bounded_packet(&self.root.join(&path), 256)? {
            return if sent == body { Ok(()) } else { Err(bad("private transfer changed after connect")) };
        }
        let roster = snapshot.holder_keys.map(MLDSA87VerificationKey::new);
        let custody = Self::custody(&self.root, &snapshot, cycle, round, seat, &roster, &channels, &self.storage)?;
        if snapshot.lease.lease.independent()
            && usize::from(route.sender) == seat
            && route.cross < 4
            && !custody.cross_source_present(usize::from(route.cross), &self.storage)?
        {
            return Ok(());
        }
        let purpose = RecoveryPurpose::ORDERED[purpose];
        let channel = ml_dsa_87::generate_key_pair(read_key(
            &self.root.join(format!("common-87-keys/common-channel-{}-87.seed", purpose.name())),
        )?);
        if channel.verification_key.as_slice() != channels[seat].as_slice() {
            return Err(bad("cycle channel differs after connect"));
        }
        let mut item = match source {
            Source::Dial(dial) => {
                Conversation { key, peer, address, outgoing, stream: dial.stream(timeout)?.cooperative(), written: 0, progress: None }
            }
            Source::Resume(item) => *item,
        };
        item.key.tip = tip;
        self.sessions.advance(item, &self.root, &custody, snapshot.clock, &channel, &self.storage, &body, current)
    }
}

#[test]
fn private_route_keeps_the_dispatch_cut_through_the_last_body_byte() {
    use std::net::{TcpListener, TcpStream};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut receiver, _) = listener.accept().unwrap();
    receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let cut = Instant::now() + Duration::from_secs(30);
    let mut stream = TimedStream::new(socket, Duration::from_secs(60)).unwrap().first_write_by(cut);
    let body = [0; ROUTE_BYTES];
    let frame = [TAG.as_slice(), &body[..]].concat();
    let mut written = frame.len() - 1;
    stream.write_all(&frame[..written]).unwrap();
    assert!(send_route(&mut stream, &mut written, &body, &|| Err(io::ErrorKind::PermissionDenied.into())).is_err());
    assert_eq!(written, frame.len() - 1);
    assert!(stream.request_expired(cut));

    assert!(send_route(&mut stream, &mut written, &body, &|| Ok(())).unwrap());
    assert_eq!(written, frame.len());
    assert!(send_route(&mut stream, &mut written, &body, &|| panic!("route already sent")).unwrap());
    assert!(!stream.request_expired(cut));
    drop(stream);
    let mut received = Vec::new();
    receiver.read_to_end(&mut received).unwrap();
    assert_eq!(received, frame);
}

#[cfg(test)]
mod waits {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn dialogue(purpose: u8, peer: usize, cut: Instant) -> (Conversation, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (receiver, _) = listener.accept().unwrap();
        receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let h = Hash64::from_u64_word;
        let route = Route {
            lease: h(1), sequence: 5, purpose, round: h(2 + u64::from(purpose)),
            sender: 0, recipient: peer as u8, cross: 255,
        };
        let key = Private { tip: h(10), import: 7, resident: true, route, claim: Some(h(6)), vote: None };
        let stream = TimedStream::new(socket, Duration::from_secs(60)).unwrap().first_write_by(cut).cooperative();
        (Conversation {
            key, peer, address: listener.local_addr().unwrap(), outgoing: true, stream, written: 0, progress: None,
        }, receiver)
    }

    fn connected(peer: usize, began: Instant) -> (Connected<Private>, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let socket = TcpStream::connect(address).unwrap();
        let (receiver, _) = listener.accept().unwrap();
        receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let h = Hash64::from_u64_word;
        let route = Route {
            lease: h(1), sequence: 5, purpose: 0, round: h(2),
            sender: 0, recipient: peer as u8, cross: publication::SHORT_ROUTE,
        };
        let key = Private { tip: h(10), import: 7, resident: true, route, claim: Some(h(6)), vote: Some(h(8)) };
        let mut dial = Connected::for_test(key, peer, address, Ok(socket), began);
        dial.permit = Some(super::super::super::response::Frame::Fixed(publication::VOTE_BYTES).reserve().unwrap());
        (dial, receiver)
    }

    #[test]
    fn selected_packet_stage_retires_only_an_untouched_resident_exchange() {
        let now = Instant::now();
        let (mut dial, mut receiver) = connected(2, now);
        dial.key.vote = None;
        dial.key.route.cross = 255;
        dial.permit = None;
        let mut source = Source::Dial(dial);
        assert!(!source.superseded(None, 0, false, now));
        assert!(!source.superseded(Some(Stage::Exchange), 0, false, now));
        assert!(source.superseded(Some(Stage::Packets), 0, false, now));
        assert!(source.superseded(Some(Stage::Publication), 0, false, now));
        assert!(!source.superseded(Some(Stage::Packets), 0, false, now + Duration::from_secs(3)));
        let Source::Dial(dial) = &mut source else { unreachable!() };
        dial.key.resident = false;
        assert!(!source.superseded(Some(Stage::Packets), 0, false, now));
        drop(source);
        let mut bytes = Vec::new();
        receiver.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());

        let (mut item, _peer) = dialogue(1, 2, now + Duration::from_secs(30));
        item.written = 1;
        assert!(!Source::Resume(Box::new(item)).superseded(Some(Stage::Packets), 0, false, now));
    }

    #[test]
    fn accepted_short_vote_retires_only_its_publication_dial() {
        let now = Instant::now();
        let (dial, _receiver) = connected(2, now);
        let mut source = Source::Dial(dial);
        assert!(!source.superseded(Some(Stage::Publication), 0, false, now));
        assert!(!source.superseded(Some(Stage::Packets), 0, true, now));
        assert!(!source.superseded(Some(Stage::Publication), 2, true, now));
        assert!(source.superseded(Some(Stage::Publication), 0, true, now));
        let Source::Dial(dial) = &mut source else { unreachable!() };
        dial.permit = None;
        assert!(!source.superseded(Some(Stage::Publication), 0, true, now));
    }

    #[test]
    fn only_a_confirmed_pre_write_hold_or_expiration_can_yield_the_dial_turn() {
        use io::ErrorKind::{InvalidData, WouldBlock};
        let wait = || Err(io::Error::from(WouldBlock));
        let taken = |turn: DialTurn, result| turn.finish(result, || panic!("no extra lookup"), || panic!("no fallback"));
        taken(DialTurn::Taken, Ok(())).unwrap();
        assert_eq!(taken(DialTurn::Taken, wait()).unwrap_err().kind(), WouldBlock);
        assert_eq!(taken(DialTurn::Parked, Err(InvalidData.into())).unwrap_err().kind(), InvalidData);
        assert_eq!(taken(DialTurn::Expired, wait()).unwrap_err().kind(), WouldBlock);
        assert_eq!(taken(DialTurn::Superseded, wait()).unwrap_err().kind(), WouldBlock);

        for (turn, dial) in [(DialTurn::Parked, wait()), (DialTurn::Expired, Ok(())), (DialTurn::Superseded, Ok(()))] {
            let stale = turn.finish(dial, wait, || panic!("selection changed"));
            assert_eq!(stale.unwrap_err().kind(), WouldBlock);
        }
        let idle = DialTurn::Parked.finish(wait(), || Ok(()), || Ok(false));
        assert_eq!(idle.unwrap_err().kind(), WouldBlock);
        let bad_sibling = DialTurn::Parked.finish(wait(), || Ok(()), || Err(InvalidData.into()));
        assert_eq!(bad_sibling.unwrap_err().kind(), InvalidData);
    }

    #[test]
    fn dial_fallback_skips_its_round_and_preserves_the_peer_cursor() {
        let h = Hash64::from_u64_word;
        let lease = h(1);
        let ids = [(h(2), true), (h(3), false)];
        let mut turns = turns::Turns::default();
        let (_, held, _) = turns.select(lease, ids.into_iter()).unwrap();
        turns.advance(lease, held, 7);
        for (turn, dial) in [
            (DialTurn::Parked, Err(io::ErrorKind::WouldBlock.into())),
            (DialTurn::Expired, Ok(())),
            (DialTurn::Superseded, Ok(())),
        ] {
            let mut called = false;
            turn.finish(dial, || Ok(()), || {
                called = true;
                let next = turns.select_available(lease, ids.into_iter(), |index| ids[index].0 != held);
                assert_eq!(next, Some((1, h(3), 0)));
                Ok(true)
            }).unwrap();
            assert!(called);
        }
        assert_eq!(turns.select(lease, ids.into_iter()), Some((0, held, 7)));
    }

    #[test]
    fn connected_vote_keeps_its_permit_and_cut_across_a_view_wait() {
        let mut sessions = Sessions::default();
        let began = Instant::now();
        let (dial, mut receiver) = connected(1, began);
        let key = dial.key;
        let mut turn = DialTurn::default();
        let pending = sessions.after_read::<()>(
            &mut turn, Source::Dial(dial), key.tip, key.import, Err(io::ErrorKind::WouldBlock.into()), |_, _| panic!(), || Ok(()),
        );
        assert!(turn.yields(&pending.map(|_| ())));
        assert!(sessions.waiting_for_view(1));
        assert!(!sessions.waiting_for_view(2));
        let (other, _peer) = dialogue(1, 2, began + Duration::from_secs(30));
        sessions.put(other).unwrap();
        assert!(matches!(sessions.take(|_| true), Some(Source::Resume(_))));
        let source = sessions.take(|_| true).unwrap();
        let Some((Source::Dial(dial), ())) =
            sessions.after_read(&mut DialTurn::default(), source, key.tip, key.import, Ok(Some(())), |_, _| panic!(), || panic!()).unwrap()
        else { panic!() };
        assert_eq!(dial.key.route.id().unwrap(), key.route.id().unwrap());
        assert_eq!((dial.key.vote, dial.key.claim), (key.vote, key.claim));
        assert!(dial.permit.is_some());
        assert!(!sessions.pending());
        let cut = began + super::super::super::dealer_routes::SOCKET_TIMEOUT;
        assert!(!dial.can_wait(cut));
        let stream = dial.stream(Duration::from_secs(2)).unwrap();
        assert!(stream.request_expired(cut));
        drop(stream);
        // No route or signed bytes may leave during the read-only hold.
        let mut bytes = Vec::new();
        receiver.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());
    }

    #[test]
    fn resident_wait_rechecks_from_the_same_anchor_and_never_refreshes_the_cut() {
        let h = Hash64::from_u64_word;
        let mut sessions = Sessions::default();
        let began = Instant::now();
        let (dial, mut receiver) = connected(1, began);
        let key = dial.key;
        let selected = std::collections::BTreeSet::from([key.route.lease]);
        let mut source = Source::Dial(dial);
        for next in [h(10), h(11), h(12)] {
            let mut checked = false;
            let result = sessions.after_read::<()>(
                &mut DialTurn::default(), source, next, key.import, Err(io::ErrorKind::WouldBlock.into()),
                |old, tip| {
                    assert_eq!((old, tip), (h(10), next));
                    checked = true;
                    Ok(true)
                },
                || Ok(()),
            );
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(checked, next != key.tip);
            sessions.retain_selected(began, h(13), key.import, &selected);
            source = sessions.take(|_| true).unwrap();
            let Source::Dial(saved) = &source else { panic!() };
            assert_eq!((saved.key.tip, saved.key.vote, saved.key.claim), (key.tip, key.vote, key.claim));
            assert!(saved.permit.is_some());
            assert!(!saved.can_wait(began + super::super::super::dealer_routes::SOCKET_TIMEOUT));
        }
        // A fork at the next lookup cannot reuse the parked connection.
        let result = sessions.after_read::<()>(
            &mut DialTurn::default(), source, h(14), key.import, Err(io::ErrorKind::WouldBlock.into()),
            |old, _| { assert_eq!(old, h(10)); Ok(false) }, || panic!(),
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert!(!sessions.pending());
        let mut bytes = Vec::new();
        receiver.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());
    }

    #[test]
    fn descendant_wait_preserves_partial_route_but_unknown_history_cannot_resume_it() {
        let h = Hash64::from_u64_word;
        for case in 0..4 {
            let mut sessions = Sessions::default();
            let cut = Instant::now() + Duration::from_secs(30);
            let (mut item, mut receiver) = dialogue(0, 2, cut);
            item.key.resident = case != 0;
            let body = borsh::to_vec(&item.key.route).unwrap();
            item.written = TAG.len() + 1;
            let start = [TAG.as_slice(), &body[..1]].concat();
            item.stream.write_all(&start).unwrap();
            let result = sessions.after_read::<()>(
                &mut DialTurn::default(), Source::Resume(Box::new(item)), h(11), 7, Err(io::ErrorKind::WouldBlock.into()),
                |_, _| match case { 0 => panic!(), 1 => Err(io::ErrorKind::WouldBlock.into()), _ => Ok(true) },
                || if case == 2 { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) },
            );
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::WouldBlock);
            let mut expected = start;
            if case == 3 {
                let Some(Source::Resume(mut saved)) = sessions.take(|_| true) else { panic!() };
                assert_eq!(saved.written, expected.len());
                assert_eq!(saved.key.tip, h(10));
                assert!(saved.stream.request_expired(cut));
                assert!(send_route(&mut saved.stream, &mut saved.written, &body, &|| Ok(())).unwrap());
                expected.extend_from_slice(&body[1..]);
            }
            assert!(!sessions.pending());
            let mut bytes = Vec::new();
            receiver.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, expected);
        }
    }

    #[test]
    fn retiring_a_lease_frees_all_its_lanes_before_another_peer_gets_the_turn() {
        let h = Hash64::from_u64_word;
        let now = Instant::now();
        let cut = now + Duration::from_secs(30);
        let mut sessions = Sessions::default();
        for purpose in 0..=1 {
            let (mut a, _peer) = dialogue(purpose, 1, cut);
            a.key.route.lease = h(20);
            sessions.put(a).unwrap();
        }
        let (b, _peer) = dialogue(1, 2, cut);
        sessions.put(b).unwrap();
        let (expired, _peer) = dialogue(0, 2, now);
        sessions.put(expired).unwrap();
        let selected = std::collections::BTreeSet::from([h(1)]);
        sessions.retain_selected(now, h(11), 7, &selected);
        assert!(!sessions.busy(0, 1) && !sessions.busy(1, 1));
        assert!(!sessions.busy(0, 2) && sessions.busy(1, 2));
        sessions.retain_selected(now, h(11), 8, &selected);
        assert!(!sessions.pending());
    }

    #[test]
    fn expired_changed_or_failed_dial_releases_the_peer_slot_without_a_send() {
        use io::ErrorKind::{InvalidData, WouldBlock};
        for case in 0..7 {
            let mut sessions = Sessions::default();
            let began = Instant::now();
            let (dial, mut receiver) = connected(2, began);
            let key = dial.key;
            let tip = if case == 0 { Hash64::from_u64_word(11) } else { key.tip };
            let epoch = if case == 1 { 8 } else { key.import };
            let error = if case == 2 { InvalidData } else { WouldBlock };
            let dial = if case == 3 {
                let addr = dial.address;
                drop(dial);
                Connected::for_test(key, 2, addr, Err(io::ErrorKind::ConnectionRefused.into()), began)
            } else { dial };
            let mut turn = DialTurn::default();
            let result = sessions.after_read::<()>(
                &mut turn, Source::Dial(dial), tip, epoch, Err(error.into()), |_, _| Ok(false),
                || if case == 4 { Err(WouldBlock.into()) } else { Ok(()) },
            );
            assert_eq!(result.as_ref().err().unwrap().kind(), error);
            assert_eq!(turn.yields(&result.map(|_| ())), case >= 5);
            if case >= 5 {
                assert!(sessions.waiting_for_view(2));
                let now = if case == 5 { began + super::super::super::dealer_routes::SOCKET_TIMEOUT } else { began };
                sessions.retain_waiting(now, |_| case != 6);
            }
            assert!(!sessions.pending());
            let mut bytes = Vec::new();
            receiver.read_to_end(&mut bytes).unwrap();
            assert!(bytes.is_empty());
        }
    }

    #[test]
    fn pending_route_snapshot_keeps_partial_frame_and_yields_to_the_other_purpose() {
        let mut sessions = Sessions::default();
        let cut = Instant::now() + Duration::from_secs(30);
        let (mut item, mut receiver) = dialogue(0, 1, cut);
        let key = item.key;
        let body = borsh::to_vec(&key.route).unwrap();
        let frame = [TAG.as_slice(), &body].concat();
        item.written = TAG.len() + 5;
        item.stream.write_all(&frame[..item.written]).unwrap();
        sessions.put(item).unwrap();
        let (second, _other) = dialogue(1, 1, cut);
        sessions.put(second).unwrap();
        let first = sessions.take(|_| true).unwrap();
        let mut turn = DialTurn::default();
        let wait = sessions.after_read::<()>(&mut turn, first, key.tip, key.import, Err(io::ErrorKind::WouldBlock.into()), |_, _| panic!(), || Ok(()));
        assert_eq!(wait.as_ref().err().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert!(!turn.yields(&wait.map(|_| ())));
        let Some(Source::Resume(other)) = sessions.take(|_| true) else { panic!() };
        assert_eq!(other.key.route.purpose, 1);
        let source = sessions.take(|_| true).unwrap();
        let Some((Source::Resume(mut resumed), ())) = sessions.after_read(&mut DialTurn::default(), source, key.tip, key.import, Ok(Some(())), |_, _| panic!(), || panic!()).unwrap()
        else { panic!() };
        assert_eq!(resumed.key.claim, key.claim);
        assert_eq!(resumed.key.route.id().unwrap(), key.route.id().unwrap());
        assert_eq!(resumed.written, TAG.len() + 5);
        assert!(resumed.stream.request_expired(cut));
        assert!(send_route(&mut resumed.stream, &mut resumed.written, &body, &|| Ok(())).unwrap());
        drop(resumed);
        let mut bytes = Vec::new();
        receiver.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, frame);
        assert!(!sessions.pending());
    }

    #[test]
    fn stale_failed_or_expired_route_is_not_parked() {
        let now = Instant::now();
        let live = now + Duration::from_secs(30);
        use io::ErrorKind::{InvalidData, WouldBlock};
        for (tip, import, cut, kind, current) in [
            (11, 7, live, WouldBlock, true),
            (10, 8, live, WouldBlock, true),
            (10, 7, now, WouldBlock, true),
            (10, 7, live, WouldBlock, false),
            (10, 7, live, InvalidData, true),
        ] {
            let mut sessions = Sessions::default();
            let (item, _receiver) = dialogue(0, 2, cut);
            let result = sessions.after_read::<()>(
                &mut DialTurn::default(), Source::Resume(Box::new(item)), Hash64::from_u64_word(tip), import, Err(kind.into()), |_, _| Ok(false),
                || if current { Ok(()) } else { Err(WouldBlock.into()) },
            );
            assert_eq!(result.err().unwrap().kind(), kind);
            assert!(!sessions.pending());
        }
    }
}
