//! The holder owns each stream until completion. Public packets are reopened
//! from their retained names on every step. Only a cursor, route and socket
//! survive a short write. The private codec also owns its protocol state.
use super::super::dial::Connected;
use super::*;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::CommonProgress;
use std::{collections::VecDeque, time::Instant};

const DIRECTIONS: usize = 4;
const RECEIPTS: usize = 8;

pub(super) struct Connection<K> {
    pub key: K,
    pub peer: usize,
    pub address: SocketAddr,
    pub stream: TimedStream,
    offset: usize,
}

impl<K: Copy> Connection<K> {
    pub fn opened(dial: Connected<K>) -> io::Result<Self> {
        Ok(Self { key: dial.key, peer: dial.peer, address: dial.address, stream: dial.stream(TIMEOUT)?.cooperative(), offset: 0 })
    }

    // Only the underlying socket can yield Pending. A changing view or
    // missing original is terminal even if its error kind is WouldBlock.
    pub fn write_parts(&mut self, parts: &[&[u8]], current: impl Fn() -> io::Result<()>) -> io::Result<bool> {
        let mut skip = self.offset;
        for part in parts {
            if skip >= part.len() {
                skip -= part.len();
                continue;
            }
            let mut bytes = &part[skip..];
            skip = 0;
            while !bytes.is_empty() {
                current()?;
                match self.stream.write(bytes) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        self.offset += n;
                        bytes = &bytes[n..];
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
        }
        if skip != 0 {
            return Err(io::Error::other("GC2 retained frame changed length"));
        }
        current()?;
        Ok(true)
    }
}

pub(super) struct Writes<K> {
    pending: VecDeque<Connection<K>>,
    new_turn: bool,
}

impl<K> Default for Writes<K> {
    fn default() -> Self {
        Self { pending: VecDeque::new(), new_turn: false }
    }
}

impl<K: Copy> Writes<K> {
    pub fn busy(&self, peer: usize) -> bool {
        self.pending.iter().any(|c| c.peer == peer)
    }

    // A blocked receiver gets another step after a fresh scheduling turn.
    pub fn next(&mut self, dials: &mut Dials<K>) -> io::Result<Option<Connection<K>>> {
        if !std::mem::take(&mut self.new_turn)
            && let Some(conn) = self.pending.pop_front()
        {
            self.new_turn = true;
            return Ok(Some(conn));
        }
        dials.take(|_| true).map(Connection::opened).transpose()
    }

    pub fn send(&mut self, mut conn: Connection<K>, parts: &[&[u8]], current: impl Fn() -> io::Result<()>) -> io::Result<()> {
        if !conn.write_parts(parts, current)? {
            if self.pending.len() >= DIRECTIONS || self.busy(conn.peer) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.pending.push_back(conn);
        }
        Ok(())
    }
}

pub(super) struct Private {
    pub conn: Connection<ExchangeRoute>,
    pub progress: Option<CommonProgress>,
    pub outgoing: bool,
    pub enrolled: bool,
}

impl Private {
    pub fn incoming(key: ExchangeRoute, peer: usize, address: SocketAddr, stream: TimedStream) -> Self {
        let conn = Connection { key, peer, address, stream: stream.cooperative(), offset: 0 };
        Self { conn, progress: None, outgoing: false, enrolled: false }
    }
}

#[derive(Default)]
pub(super) struct Sessions {
    // Separate capacities prevent repeated incoming requests from
    // consuming the outgoing dialer's slots. Seat numbers are round-local.
    pub private: [VecDeque<Private>; 2],
    pub gossip: Writes<quorum::Gossip>,
    pub ballots: Writes<c1::Ballot>,
    receipts: Vec<(View, TimedStream)>,
}

impl Sessions {
    pub fn available(&self, outgoing: bool, round: Hash64, peer: usize) -> bool {
        let queue = &self.private[usize::from(outgoing)];
        queue.len() < DIRECTIONS && !queue.iter().any(|item| item.conn.key.round == round && item.conn.peer == peer)
    }

    fn filter(&mut self, mut keep: impl FnMut(&mut TimedStream) -> bool) {
        for queue in &mut self.private {
            queue.retain_mut(|p| keep(&mut p.conn.stream));
        }
        self.gossip.pending.retain_mut(|p| keep(&mut p.stream));
        self.ballots.pending.retain_mut(|p| keep(&mut p.stream));
        self.receipts.retain_mut(|(_, stream)| keep(stream));
    }

    pub fn pause(&mut self) {
        let now = Instant::now();
        self.filter(|stream| stream.pause_for_history(now));
    }

    pub fn resume(&mut self) -> bool {
        self.filter(TimedStream::resume_after_history);
        self.private.iter().any(|q| !q.is_empty())
            || !self.gossip.pending.is_empty()
            || !self.ballots.pending.is_empty()
            || !self.receipts.is_empty()
    }

    pub fn clear_dealers(&mut self) {
        self.private = Default::default();
        self.gossip = Default::default();
    }

    // RETAINED is specific to the connection that delivered the vote. No
    // coalescing, and no second store operation on a delayed acknowledgement.
    fn write_receipt(native: &dyn ConsensusApi, view: View, stream: &mut TimedStream) -> io::Result<bool> {
        loop {
            handover_votes::current(native, view.0, view.1)?;
            match stream.write(&[crate::palw_tb1_holder::gateway_delivery::RETAINED]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(_) => return Ok(true),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) => return Err(e),
            }
        }
    }

    pub fn acknowledge(&mut self, native: &dyn ConsensusApi, view: View, stream: TimedStream) -> io::Result<()> {
        let mut stream = stream.cooperative();
        if !Self::write_receipt(native, view, &mut stream)? {
            if self.receipts.len() >= RECEIPTS {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.receipts.push((view, stream));
        }
        Ok(())
    }

    pub fn drain_receipts(&mut self, native: &dyn ConsensusApi, view: View) {
        // A different selected parent must validate the ballot afresh.
        self.receipts
            .retain_mut(|(accepted, stream)| *accepted == view && matches!(Self::write_receipt(native, view, stream), Ok(false)));
    }
}
