//! One-way frames on the existing successor listener. The source address
//! and claimed slot limit queue occupancy; neither authenticates a vote.
use super::*;
use crate::palw_tb1_holder::{successor_exchange::dial::Wake, vss_exchange::TimedStream};
use kaspa_consensus_core::{
    header::{GC2_HEADER_VERSION, Header},
    pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
    tx::Transaction,
};
use kaspa_consensus_core::{
    palw_native_resource_v1::{
        NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, preflight_native_value_v1, reserve_native_pending_requests_v1,
    },
    tx::{ScriptPublicKey, TransactionInput, TransactionOutpoint, TransactionOutput},
};
use std::{
    collections::{BTreeMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) const PROPOSE: [u8; 4] = *b"TBP1";
pub(super) const VOTE: [u8; 4] = *b"TBC1";
// tag, sending seat, big-endian length of the Borsh envelope.
pub(in crate::palw_tb1_holder) const PREFIX: usize = 9;
pub(super) const AUTH: usize = 64 + 1 + 8 + MLDSA87_SIGNATURE_LEN;
pub(super) const MAX: usize = 1 << 20;
const PER_SEAT: usize = 2;
pub(in crate::palw_tb1_holder) fn handles(tag: &[u8]) -> bool {
    tag == VOTE || tag == PROPOSE
}

#[derive(Default)]
struct Lane {
    seats: [VecDeque<(Instant, TimedStream)>; 4],
    turn: usize,
}

impl Lane {
    fn push(&mut self, stream: TimedStream) -> bool {
        let Some(body) = stream.detached_body() else { return false };
        let Some(q) = body.first().and_then(|&i| self.seats.get_mut(i as usize)) else { return false };
        q.retain(|(when, _)| when.elapsed() < Duration::from_secs(2));
        if q.len() >= PER_SEAT || q.iter().any(|(_, s)| s.detached_body() == Some(body)) {
            return false;
        }
        q.push_back((Instant::now(), stream));
        true
    }
    fn pop(&mut self) -> Option<TimedStream> {
        for _ in 0..4 {
            let q = &mut self.seats[self.turn];
            self.turn = (self.turn + 1) % 4;
            while let Some((when, stream)) = q.pop_front() {
                if when.elapsed() < Duration::from_secs(2) {
                    return Some(stream);
                }
            }
        }
        None
    }
}

#[derive(Clone)]
pub(in crate::palw_tb1_holder) struct Rx {
    pub(super) seat: usize,
    pub(super) peers: [SocketAddr; 4],
    channels: [Hash64; 4],
    pub(in crate::palw_tb1_holder) wake: Wake,
    lanes: Arc<Mutex<[Lane; 2]>>,
}

impl Rx {
    pub(super) fn new(seat: usize, peers: [SocketAddr; 4], channels: [Hash64; 4]) -> Self {
        Self { seat, peers, channels, wake: Default::default(), lanes: Default::default() }
    }
    pub(in crate::palw_tb1_holder) fn listen(&self) -> SocketAddr {
        self.peers[self.seat]
    }
    pub(in crate::palw_tb1_holder) fn routes_match(&self, routes: &BTreeMap<Hash64, SocketAddr>) -> bool {
        self.channels.iter().zip(&self.peers).all(|(key, addr)| routes.get(key) == Some(addr))
    }
    pub(in crate::palw_tb1_holder) fn extent(&self, prefix: &[u8], ip: IpAddr) -> io::Result<usize> {
        if prefix.len() < PREFIX {
            return Ok(PREFIX);
        }
        let from = usize::from(prefix[4]);
        let n = u32::from_be_bytes(prefix[5..9].try_into().unwrap()) as usize;
        if from == self.seat
            || !self.peers.get(from).is_some_and(|addr| addr.ip() == ip)
            || !(prefix.starts_with(&VOTE) && n == AUTH || prefix.starts_with(&PROPOSE) && (AUTH + 1..=MAX).contains(&n))
        {
            return Err(invalid("wrong TB1 carriage route or length"));
        }
        Ok(PREFIX + n)
    }
    pub(in crate::palw_tb1_holder) fn push(&self, tag: [u8; 4], stream: TimedStream) {
        if let Ok(mut lanes) = self.lanes.lock()
            && lanes[usize::from(tag == PROPOSE)].push(stream)
        {
            self.wake.notify_one();
        }
    }
    pub(super) fn pop(&self, proposal: bool) -> Option<TimedStream> {
        self.lanes.lock().ok()?[usize::from(proposal)].pop()
    }
}

pub(super) fn frame(id: Hash64, vote: &TimeVote, proposal: Option<(&Header, &[Transaction])>) -> io::Result<Vec<u8>> {
    let mut raw = vec![0; PREFIX];
    raw[..4].copy_from_slice(if proposal.is_some() { &PROPOSE } else { &VOTE });
    raw[4] = vote.seat;
    borsh::to_writer(&mut raw, &(id, vote))?;
    if let Some(value) = proposal {
        borsh::to_writer(&mut raw, &value)?;
    }
    let len = raw.len() - PREFIX;
    if len > MAX || vote.seat >= 4 {
        return Err(invalid("oversized TB1 carriage frame"));
    }
    raw[5..9].copy_from_slice(&(len as u32).to_be_bytes());
    Ok(raw)
}

pub(super) fn read(stream: &TimedStream) -> io::Result<(Hash64, TimeVote, &[u8])> {
    let body = stream.detached_body().ok_or_else(uncertain)?;
    if !(5 + AUTH..=5 + MAX).contains(&body.len()) || body.len() != 5 + u32::from_be_bytes(body[1..5].try_into().unwrap()) as usize {
        return Err(invalid("incomplete TB1 carriage envelope"));
    }
    let (id, vote): (Hash64, TimeVote) = borsh::from_slice(&body[5..5 + AUTH])?;
    if vote.seat >= 4 || vote.seat != body[0] {
        return Err(invalid("wrong TB1 carriage sender"));
    }
    Ok((id, vote, &body[5 + AUTH..]))
}

// Use the GC2 Original review wire shapes to charge nested allocations
// before deserializing any remotely supplied counts.
#[repr(transparent)]
struct InputShape(TransactionInput);
#[repr(transparent)]
struct OutputShape(TransactionOutput);
#[repr(transparent)]
struct TxShape(Transaction);
impl NativeWireScanV1 for InputShape {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        <(TransactionOutpoint, Vec<u8>, u64, u8)>::scan_native_wire_v1(r)
    }
}
impl NativeWireScanV1 for OutputShape {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        <(u64, ScriptPublicKey)>::scan_native_wire_v1(r)
    }
}
impl NativeWireScanV1 for TxShape {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        let inputs = <(u16, Vec<InputShape>, Vec<OutputShape>, u64)>::scan_native_wire_v1(r)?;
        inputs.merge(<([u8; kaspa_consensus_core::subnets::SUBNETWORK_ID_SIZE], u64, Vec<u8>, u64, Hash64)>::scan_native_wire_v1(r)?)
    }
}

// The native selector still has to reproduce this entire unsigned template.
// Never accept an empty control, a pre-signed header or a stale cached tx id.
#[cfg(test)]
fn decode(bytes: &[u8]) -> io::Result<(Header, Vec<Transaction>)> {
    decode_for(bytes, false)
}

pub(super) fn decode_for(mut bytes: &[u8], paid: bool) -> io::Result<(Header, Vec<Transaction>)> {
    if bytes.len() > MAX - AUTH {
        return Err(invalid("oversized TB1 control proposal"));
    }
    let shape = preflight_native_value_v1::<(Header, Vec<TxShape>)>(bytes, bytes.len() as u64)?;
    let lease = reserve_native_pending_requests_v1(shape.logical_requests_v1()).map_err(|_| io::ErrorKind::WouldBlock)?;
    let header = Header::deserialize_reader(&mut bytes)?;
    let n = u32::deserialize_reader(&mut bytes)?;
    if !matches!(n, 2 | 3) && !(paid && matches!(n, 4 | 5))
        || header.version != GC2_HEADER_VERSION
        || !header.palw_commitment.is_empty()
        || header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1
        || header.nonce != 0
    {
        return Err(invalid("not an unsigned TB1 control proposal"));
    }
    let txs = (0..n).map(|_| Transaction::deserialize_reader(&mut bytes)).collect::<io::Result<Vec<_>>>()?;
    if let Some(reservation) = &lease {
        reservation.materialized_v1()
    }
    if !bytes.is_empty()
        || header.hash != kaspa_consensus_core::hashing::header::hash(&header)
        || !txs[0].is_coinbase()
        || txs[1..].iter().any(Transaction::is_coinbase)
        || txs.iter().any(|t| !t.id_is_current())
        || kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter()) != header.hash_merkle_root
    {
        return Err(invalid("changed TB1 control proposal body"));
    }
    if n == 4 {
        use kaspa_consensus_core::palw_tb1::{carriage::Purpose, carriage_payload::accepted_subject};
        accepted_subject(Purpose::PaidFinal, &txs[1..])?.ok_or_else(|| invalid("missing paid Final"))?;
    }
    if n == 5 {
        use kaspa_consensus_core::palw_tb1::qf1_original_carrier::template_packet::attempt;
        attempt::requested(&txs[1..]).map_err(invalid)?.ok_or_else(|| invalid("missing paid Original"))?;
    }
    Ok((header, txs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rx() -> Rx {
        Rx::new(0, std::array::from_fn(|i| SocketAddr::from(([127, 0, 0, 1], 6200 + i as u16))), [Hash64::default(); 4])
    }

    fn frame_for(seat: u8, t: u64) -> Vec<u8> {
        frame(Hash64::from_u64_word(1), &TimeVote { seat, time_ms: t, signature: [3; MLDSA87_SIGNATURE_LEN] }, None).unwrap()
    }

    fn stream(raw: &[u8]) -> TimedStream {
        TimedStream::received(raw[4..].to_vec(), None)
    }

    #[test]
    fn carriage_frames_are_exact_bounded_and_seat_specific() {
        let link = rx();
        let addr = link.listen().ip();
        let mut packet = frame_for(1, 50);
        assert_eq!(packet.len(), PREFIX + AUTH);
        assert_eq!(link.extent(&packet[..4], addr).unwrap(), PREFIX);
        assert_eq!(link.extent(&packet[..PREFIX], addr).unwrap(), packet.len());
        assert!(link.extent(&packet, IpAddr::from([127, 0, 0, 2])).is_err());
        assert!(link.extent(&frame_for(0, 50), addr).is_err());
        assert_eq!(read(&stream(&packet)).unwrap().1.time_ms, 50);
        assert!(read(&stream(&packet[..packet.len() - 1])).is_err());
        packet[4] = 2;
        assert!(read(&stream(&packet)).is_err());
        packet[..4].copy_from_slice(&PROPOSE);
        assert!(link.extent(&packet, addr).is_err());
        packet[5..9].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(link.extent(&packet, addr).is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn carriage_signed_proposal_envelope_keeps_the_exact_unsigned_native_body() {
        let h = Hash64::from_u64_word;
        let mut header = Header::from_precomputed_hash(h(1), vec![h(2)]);
        header.version = GC2_HEADER_VERSION;
        header.pow_algo_id = POW_ALGO_ID_TB1_CONTROL_V1;
        header.gc2_extension = kaspa_consensus_core::header::Gc2HeaderExtension {
            security_parent: h(2),
            contract_id: h(3),
            ordered_acceptance_root: h(4),
        };
        let mut txs = [Transaction::default(), Transaction::default()];
        txs[0].subnetwork_id = kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE;
        // A zero own subsidy does not suppress payouts from accepted parents.
        txs[0].outputs.push(kaspa_consensus_core::tx::TransactionOutput::new(1, ScriptPublicKey::new(0, Default::default())));
        txs[1].payload = vec![7, 8, 9];
        for tx in &mut txs {
            tx.finalize()
        }
        header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
        header.try_finalize().unwrap();
        let vote = TimeVote { seat: 2, time_ms: 1201, signature: [3; MLDSA87_SIGNATURE_LEN] };
        let packet = frame(h(5), &vote, Some((&header, &txs))).unwrap();
        let link = rx();
        assert_eq!(link.extent(&packet, link.listen().ip()).unwrap(), packet.len());
        let received = stream(&packet);
        let (id, signed, body) = read(&received).unwrap();
        assert_eq!((id, signed.seat), (h(5), 2));
        let restored = decode(body).unwrap();
        assert_eq!(borsh::to_vec(&restored).unwrap(), body);
        assert!(decode(&[body, &[0]].concat()).is_err());
        txs[1].payload.push(10);
        assert!(decode(&borsh::to_vec(&(&header, txs.as_slice())).unwrap()).is_err());
        assert!(decode(&borsh::to_vec(&(&header, &txs[..1])).unwrap()).is_err());
    }

    #[test]
    fn carriage_peer_limit_preserves_first_votes_and_other_seats() {
        let link = rx();
        for t in [7, 7, 8, 9] {
            link.push(VOTE, stream(&frame_for(1, t)))
        }
        link.push(VOTE, stream(&frame_for(2, 20)));
        assert!(link.pop(true).is_none());
        for expected in [7, 20, 8] {
            assert_eq!(read(&link.pop(false).unwrap()).unwrap().1.time_ms, expected);
        }
        assert!(link.pop(false).is_none());
    }
}
