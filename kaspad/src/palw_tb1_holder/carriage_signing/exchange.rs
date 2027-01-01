//! Only a selected native Candidate can turn a queued proposal into a vote.
//! No listener or dial worker has access to the Holder's signing key.
use super::*;
use crate::palw_tb1_holder::{
    direct_pending,
    successor_exchange::{
        Early, Exchange,
        dial::{Dials, Wake},
    },
    vss_exchange::TimedStream,
};
use kaspa_consensus_core::{header::Header, tx::Transaction};
use kaspa_core::time::unix_now;
use std::{io::Write, path::PathBuf, time::Duration};

type Proposal = (u8, Header, Vec<Transaction>);
type Guard<'a> = dyn FnMut() -> io::Result<()> + 'a;

struct Claim {
    id: Hash64,
    template: [u8; 64],
    vote: TimeVote,
}

impl Claim {
    fn check(&self, rules: &Rules, statement: &Statement, authority: &Authority, template: &[u8]) -> io::Result<()> {
        if self.id != statement.id()
            || self.vote.seat != statement.seat
            || self.template != *blake2b_simd::blake2b(template).as_array()
        {
            return Err(invalid("different TB1 proposal, issuer or native selection"));
        }
        verify_vote(rules, statement, authority, &self.vote)
    }
}

fn verify_vote(rules: &Rules, statement: &Statement, authority: &Authority, vote: &TimeVote) -> io::Result<()> {
    statement.time_request(rules, authority, vote.seat, vote.time_ms)?.verify(authority, &vote.signature)
}

#[derive(Default)]
struct Sending {
    dials: Dials<Hash64>,
    streams: [Option<(TimedStream, usize)>; 4],
    attempts: [u8; 4],
    done: [bool; 4],
}

impl Sending {
    // An in-flight dial or a short write still needs a fresh native turn.
    // A completed response can only be replayed on another verified request.
    fn needs_turn(&self, peer: usize) -> bool {
        !self.done[peer] && (self.attempts[peer] < 2 || self.streams[peer].is_some() || self.dials.busy(peer))
    }

    fn advance(
        &mut self,
        rx: &wire::Rx,
        s: &Statement,
        a: &Authority,
        rules: &Rules,
        bytes: &[u8],
        guard: &mut Guard<'_>,
    ) -> io::Result<()> {
        let id = s.id();
        let budget = Duration::from_millis(rules.propagation_ms);
        for _ in 0..4 {
            let Some(dial) = self.dials.take(|key| key == id) else { break };
            let i = dial.peer;
            if dial.address == rx.peers[i]
                && dial.key == id
                && let Ok(stream) = dial.stream(budget)
            {
                self.streams[i] = Some((stream.cooperative(), 0));
            }
        }
        for i in 0..4 {
            if i == rx.seat
                || (usize::from(s.seat) != rx.seat && i != usize::from(s.seat))
                || a.active_mask & (1 << i) == 0
                || self.done[i]
            {
                continue;
            }
            if let Some((mut stream, mut offset)) = self.streams[i].take() {
                guard()?;
                local_window(rules, s, unix_now())?;
                match stream.write(&bytes[offset..]) {
                    Ok(0) => {}
                    Ok(n) => {
                        offset += n;
                        if offset == bytes.len() {
                            self.done[i] = true;
                        } else {
                            self.streams[i] = Some((stream, offset));
                        }
                    }
                    Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => {
                        self.streams[i] = Some((stream, offset));
                    }
                    Err(_) => {}
                }
            }
            if self.streams[i].is_none() && !self.done[i] && !self.dials.busy(i) && self.attempts[i] < 2 {
                local_window(rules, s, unix_now())?;
                self.dials.start(id, i, rx.peers[i], budget, rx.wake.clone())?;
                self.attempts[i] += 1;
            }
        }
        Ok(())
    }
}

struct Incoming {
    slot: u64,
    producer: u8,
    deadline_ms: u64,
    unsigned: Vec<u8>,
}
impl Incoming {
    fn current(&self, sending: &Sending, slot: u64, now: u64) -> bool {
        slot == self.slot && now < self.deadline_ms && sending.needs_turn(usize::from(self.producer))
    }
}

struct Round {
    incoming: Option<Incoming>,
    id: Hash64,
    bytes: Vec<u8>,
    sending: Sending,
    votes: [Option<TimeVote>; 4],
}

impl Round {
    fn collect(&mut self, rx: &wire::Rx, rules: &Rules, s: &Statement, a: &Authority) -> io::Result<Option<[TimeVote; QUORUM]>> {
        // Only the selected producer collects replies. Unauthenticated
        // frames cannot consume a signature position or evict a valid vote.
        for _ in 0..8 {
            if self.votes.iter().flatten().count() == QUORUM {
                break;
            }
            let Some(stream) = rx.pop(false) else { break };
            let Ok((id, vote, [])) = wire::read(&stream) else { continue };
            let seat = usize::from(vote.seat);
            if id == self.id && seat != rx.seat && self.votes[seat].is_none() && verify_vote(rules, s, a, &vote).is_ok() {
                self.votes[seat] = Some(vote);
            }
        }
        let ordered = self.votes.iter().flatten().cloned().collect::<Vec<_>>();
        if ordered.len() < QUORUM {
            return Ok(None);
        }
        let votes = ordered.try_into().map_err(|_| uncertain())?;
        s.carrier_request(rules, a, &votes)?;
        Ok(Some(votes))
    }
}

pub(in crate::palw_tb1_holder) struct Session {
    pub(in crate::palw_tb1_holder) rx: wire::Rx,
    pub(in crate::palw_tb1_holder) early: Option<Early>,
    root: PathBuf,
    genesis: Hash64,
    rules: Rules,
    claim: Option<Box<Claim>>,
    round: Option<Box<Round>>,
}

impl Session {
    fn check(&self, params: &Params) -> io::Result<()> {
        if self.genesis != params.genesis.hash || Some(self.rules) != params.palw_tb1_carriage {
            return Err(invalid("wrong resident TB1 carriage network"));
        }
        carriage_genesis::check(params)
    }

    fn filename(&self, slot: u64) -> String {
        format!("tb1-carriage-v1-{}-{slot}.proposal", self.genesis)
    }

    // Restoring the exact unsigned block cannot create a fresh capability.
    // Even a restored proposal must go back through local native selection.
    fn take(&mut self) -> io::Result<Option<Proposal>> {
        let now = unix_now();
        let Ok(slot) = self.rules.slot(now) else { return Ok(None) };
        self.claim = None;
        if let Some(round) = self.round.as_ref()
            && let Some(incoming) = &round.incoming
            && incoming.current(&round.sending, slot, now)
        {
            let (header, txs) = wire::decode_for(&incoming.unsigned, self.rules.paid_transport())?;
            return Ok(Some((incoming.producer, header, txs)));
        }
        if let Some(raw) = bounded_packet(&self.root.join(self.filename(slot)), wire::MAX)? {
            let (header, txs) = wire::decode_for(&raw, self.rules.paid_transport())?;
            if self.rules.slot(header.timestamp)? != slot {
                return Err(uncertain());
            }
            return Ok(Some((self.rx.seat as u8, header, txs)));
        }
        let Some(stream) = self.rx.pop(true) else { return Ok(None) };
        let Ok((id, vote, body)) = wire::read(&stream) else { return Ok(None) };
        let Ok((header, txs)) = wire::decode_for(body, self.rules.paid_transport()) else { return Ok(None) };
        if self.rules.slot(header.timestamp).ok() != Some(slot) || self.rules.slot(vote.time_ms).ok() != Some(slot) {
            return Ok(None);
        }
        let seat = vote.seat;
        self.claim = Some(Box::new(Claim { id, template: *blake2b_simd::blake2b(body).as_array(), vote }));
        Ok(Some((seat, header, txs)))
    }

    fn poll(
        &mut self,
        holder: &mut ConfiguredHolder,
        params: &Params,
        candidate: &Candidate,
        header: &Header,
        txs: &[Transaction],
        recheck: &mut Guard<'_>,
    ) -> io::Result<Option<Proof>> {
        self.check(params)?;
        if !candidate.matches_unsigned(header, txs) {
            return Err(invalid("different TB1 native proposal"));
        }
        let authority = candidate.authority();
        let s = candidate.statement();
        let id = s.id();
        let seat = self.rx.seat as u8;
        let producer = seat == s.seat;
        recheck()?;
        local_window(&self.rules, s, unix_now())?;
        let ctx = Context { root: &self.root, params, candidate, authority };
        if self.round.as_ref().is_none_or(|r| r.id != id) {
            let raw = borsh::to_vec(&(header, txs))?;
            if raw.len() > wire::MAX - wire::AUTH {
                return Err(invalid("oversized TB1 proposal"));
            }
            if producer {
                if self.claim.as_ref().is_some_and(|claim| claim.template == *blake2b_simd::blake2b(&raw).as_array()) {
                    return Err(invalid("remote proposal cannot originate a local producer slot"));
                }
                if let Some(proof) = ctx.retained_carrier(holder, &mut *recheck)? {
                    return Ok(Some(proof));
                }
                recheck()?;
                local_window(&self.rules, s, unix_now())?;
                retain_once(&self.root, &self.filename(s.slot), &raw)?;
            } else {
                self.claim.take().ok_or(io::ErrorKind::WouldBlock)?.check(&self.rules, s, authority, &raw)?;
            }
            let vote = ctx.time_vote(holder, seat, &mut *recheck)?;
            let bytes = wire::frame(id, &vote, producer.then_some((header, txs)))?;
            let mut votes = std::array::from_fn(|_| None);
            votes[self.rx.seat] = Some(vote);
            let incoming =
                (!producer).then_some(Incoming { slot: s.slot, producer: s.seat, deadline_ms: s.original.deadline_ms, unsigned: raw });
            self.round = Some(Box::new(Round { incoming, id, bytes, votes, sending: Default::default() }));
        }
        let round = self.round.as_mut().ok_or_else(uncertain)?;
        if let Some(incoming) = &round.incoming {
            if borsh::to_vec(&(header, txs))? != incoming.unsigned {
                return Err(uncertain());
            }
            if let Some(claim) = self.claim.take() {
                claim.check(&self.rules, s, authority, &incoming.unsigned)?;
                // The producer may have restarted before saving the quorum.
                // Reuse our original signed frame under the same attempt cap.
                round.sending.done[usize::from(s.seat)] = false;
            }
        }
        round.sending.advance(&self.rx, s, authority, &self.rules, &round.bytes, recheck)?;
        if producer && let Some(votes) = round.collect(&self.rx, &self.rules, s, authority)? {
            return ctx.carrier(holder, votes, recheck).map(Some);
        }
        Ok(None)
    }
}

impl ConfiguredHolder {
    fn carriage_session(&self) -> Option<&Session> {
        match &self.worker {
            Worker::WaitingDirect(w) => w.carriage.as_ref(),
            Worker::Successor(w) => w.carriage.as_ref(),
            _ => None,
        }
    }

    fn carriage_slot(&mut self) -> io::Result<&mut Option<Session>> {
        match &mut self.worker {
            Worker::WaitingDirect(w) => Ok(&mut w.carriage),
            Worker::Successor(w) => Ok(&mut w.carriage),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    pub(crate) fn open_carriage(&mut self, params: &Params) -> io::Result<()> {
        if let Some(session) = self.carriage_session() {
            return session.check(params);
        }
        let rules = params.palw_tb1_carriage.ok_or(io::ErrorKind::PermissionDenied)?;
        carriage_genesis::check(params)?;
        let (root, seat) = match &self.worker {
            Worker::WaitingDirect(w) => w.carriage_identity()?,
            Worker::Successor(w) => {
                let root = w.carriage_root();
                (root, direct_pending::carriage_seat(root, None)?)
            }
            _ => return Err(io::ErrorKind::PermissionDenied.into()),
        };
        check_root(root, self._directory_lease.as_ref().ok_or_else(uncertain)?)?;
        let config = Config::selected(params)?;
        let seats = config.resolve(params)?;
        let spec = config.seats.get(seat).ok_or_else(uncertain)?;
        let key = seat_key(root, spec.index)?;
        if seats[seat].operator != palw_operator_id_v2(key.verification_key.as_slice()) {
            return Err(invalid("wrong registered TB1 carriage operator"));
        }
        let peers = Exchange::carriage_routes(root, params, seat)?;
        let rx = wire::Rx::new(seat, peers, std::array::from_fn(|i| config.seats[i].keys[0]));
        let mut session =
            Session { root: root.to_owned(), rx, early: None, genesis: params.genesis.hash, rules, claim: None, round: None };
        match &mut self.worker {
            Worker::WaitingDirect(w) => {
                session.early = Some(Early::bind(session.rx.listen(), session.rx.clone())?);
                w.carriage = Some(session);
                Ok(())
            }
            Worker::Successor(w) => w.attach_carriage(session),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    pub(crate) fn carriage_seat(&self) -> Option<u8> {
        self.carriage_session().map(|s| s.rx.seat as u8)
    }

    pub(crate) fn carriage_wake(&self) -> Option<Wake> {
        self.carriage_session().map(|s| s.rx.wake.clone())
    }

    pub(crate) fn take_carriage_candidate(&mut self, params: &Params) -> io::Result<Option<Proposal>> {
        if matches!(&self.worker, Worker::Successor(w) if w.ordinary_waiting()) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let session = self.carriage_slot()?.as_mut().ok_or(io::ErrorKind::WouldBlock)?;
        session.check(params)?;
        session.take()
    }

    pub(crate) fn poll_carriage(
        &mut self,
        params: &Params,
        candidate: &Candidate,
        header: &Header,
        txs: &[Transaction],
        mut recheck: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Option<Proof>> {
        // Only finish the single turn admitted by take_carriage_candidate.
        // A later ordinary arrival keeps priority at the next dequeue, but
        // must not erase the already dequeued proposal or this local turn.
        let mut session = self.carriage_slot()?.take().ok_or(io::ErrorKind::WouldBlock)?;
        let result = session.poll(self, params, candidate, header, txs, &mut recheck);
        *self.carriage_slot()? = Some(session);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    #[test]
    fn carriage_pending_reply_is_represented_until_sent_expired_or_exhausted() {
        let incoming = Incoming { slot: 3, deadline_ms: 1900, producer: 1, unsigned: vec![] };
        let mut sending = Sending::default();
        sending.attempts[1] = 1;
        assert!(incoming.current(&sending, 3, 1899));
        assert!(!incoming.current(&sending, 4, 1899));
        assert!(!incoming.current(&sending, 3, 1900));
        sending.done[1] = true;
        assert!(!incoming.current(&sending, 3, 1899));
        sending.done[1] = false;
        sending.attempts[1] = 2;
        assert!(!incoming.current(&sending, 3, 1899));
        sending.streams[1] = Some((TimedStream::received(vec![], None), 0));
        assert!(incoming.current(&sending, 3, 1899));
    }

    #[test]
    fn carriage_only_reconstructed_and_authenticated_same_parent_votes_reach_quorum() {
        let (rules, mut authority, s, _) = super::super::tests::inputs();
        let keys: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([19 + i as u8; 32]));
        authority.keys = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        let s = carriage::prepare(&rules, &s.parent, &authority, &s.original, s.stamp_ms).unwrap();
        let signed = |s: &Statement, i: u8| {
            let req = s.time_request(&rules, &authority, i, 1201).unwrap();
            let raw = crate::gc2_bootstrap::sign_leaf(&keys[i as usize].signing_key, req.message(), req.domain(), [0; 32]).unwrap();
            TimeVote { seat: i, time_ms: 1201, signature: raw.as_slice().try_into().unwrap() }
        };
        let mut parent = s.parent;
        parent.block = Hash64::from_u64_word(17);
        let other = carriage::prepare(&rules, &parent, &authority, &s.original, s.stamp_ms).unwrap();
        let mut claim = Claim { id: s.id(), template: *blake2b_simd::blake2b(b"body").as_array(), vote: signed(&s, 0) };
        claim.check(&rules, &s, &authority, b"body").unwrap();
        assert!(claim.check(&rules, &s, &authority, b"altered").is_err());
        claim.vote = signed(&s, 1);
        assert!(claim.check(&rules, &s, &authority, b"body").is_err());
        claim.vote = signed(&other, 0);
        assert!(claim.check(&rules, &s, &authority, b"body").is_err());

        let link =
            wire::Rx::new(0, std::array::from_fn(|i| SocketAddr::from(([127, 0, 0, 1], 6000 + i as u16))), [Hash64::default(); 4]);
        let send = |vote| {
            let frame = wire::frame(s.id(), &vote, None).unwrap();
            link.push(wire::VOTE, TimedStream::received(frame[4..].to_vec(), None));
        };
        let mut round = Round {
            incoming: None,
            id: s.id(),
            bytes: vec![],
            sending: Default::default(),
            votes: [Some(signed(&s, 0)), None, None, None],
        };
        send(signed(&s, 2));
        send(signed(&other, 1));
        assert!(round.collect(&link, &rules, &s, &authority).unwrap().is_none());
        send(signed(&s, 2));
        assert!(round.collect(&link, &rules, &s, &authority).unwrap().is_none());
        send(signed(&s, 1));
        let quorum = round.collect(&link, &rules, &s, &authority).unwrap().unwrap();
        assert_eq!(quorum.each_ref().map(|v| v.seat), [0, 1, 2]);
    }
}
