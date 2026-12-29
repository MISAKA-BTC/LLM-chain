//! Owner-thread continuations for public, already authorized bytes.
//! Only a completed request can hand its socket to a reply reader.
use super::{Replies, Reservation, TimedStream};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
};
use std::{
    io::{self, IoSlice, Write},
    time::Instant,
};

type Check = dyn Fn(&dyn ConsensusApi) -> io::Result<()> + Send + Sync;
type Expect<K> = (usize, K, Reservation);

mod push;
pub(in crate::palw_tb1_holder::successor_exchange) use push::{OneWay, Pushes};

pub(super) struct Sending<K> {
    stream: TimedStream,
    tail: Tail,
    check: Box<Check>,
    expect: Option<Expect<K>>,
}

struct Tail {
    bytes: Vec<u8>,
    written: usize,
    _memory: Option<NativeDemandLeaseV1>,
}

// Each cooperative call issues one nonblocking write. Never hold the
// custody permit over a history check, socket wait, buffer allocation or
// response. A retired issuer is terminal, even when the permit error is
// WouldBlock: only backpressure from an actual write can be deferred.
fn authorized_write<P, T>(
    current: impl FnOnce() -> io::Result<()>,
    acquire: impl FnOnce() -> io::Result<P>,
    send: impl FnOnce() -> T,
) -> io::Result<T> {
    current()?;
    let _permit = acquire()?;
    Ok(send())
}

fn first_write<const N: usize>(
    stream: &mut impl Write,
    parts: [&[u8]; N],
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<Tail>> {
    let size = parts.iter().try_fold(0usize, |n, p| n.checked_add(p.len())).ok_or(io::ErrorKind::InvalidInput)?;
    if size == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // The usual one-syscall case neither copies a frame nor allocates
    // a second reservation for it.
    let result = authorized_write(check, kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit, || {
        stream.write_vectored(&parts.map(IoSlice::new))
    })?;
    let n = match result {
        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
        Ok(n) if n <= size => n,
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => 0,
        Err(e) => return Err(e),
    };
    if n == size {
        return Ok(None);
    }
    let memory = reserve_native_pending_requests_v1((size - n) as u64).map_err(|_| io::ErrorKind::WouldBlock)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size - n).map_err(|_| io::ErrorKind::OutOfMemory)?;
    let mut skip = n;
    for part in parts {
        let consumed = skip.min(part.len());
        bytes.extend_from_slice(&part[consumed..]);
        skip -= consumed;
    }
    if let Some(lease) = &memory {
        lease.materialized_v1();
    }
    Ok(Some(Tail { bytes, written: 0, _memory: memory }))
}

// Validation errors, including WouldBlock from a changed view, are terminal.
// Only the socket can defer a write. A short write never replays its prefix.
fn advance(out: &mut impl Write, bytes: &[u8], written: &mut usize, current: impl Fn() -> io::Result<()>) -> io::Result<bool> {
    let rest = bytes.get(*written..).ok_or(io::ErrorKind::InvalidData)?;
    let result = authorized_write(current, kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit, || out.write(rest))?;
    match result {
        Ok(0) => Err(io::ErrorKind::WriteZero.into()),
        Ok(n) if n <= rest.len() => {
            *written += n;
            Ok(*written == bytes.len())
        }
        Ok(_) => Err(io::ErrorKind::InvalidData.into()),
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(false),
        Err(e) => Err(e),
    }
}

// Do not read selected history on every wake while the send buffer is
// full. Readiness never substitutes for the authority check or I/O cut.
fn resume_tail(stream: &mut TimedStream, tail: &mut Tail, check: impl Fn() -> io::Result<()>) -> io::Result<bool> {
    if !stream.writable_now()? {
        return Ok(false);
    }
    advance(stream, &tail.bytes, &mut tail.written, check)
}

impl<K> Replies<K> {
    // Observe both a partial request and its subsequent reader. A completed
    // reader still owns the lane until the holder takes its response.
    pub(in crate::palw_tb1_holder::successor_exchange) fn lane_key(&self, lane: usize) -> Option<&K> {
        self.lanes.get(lane)?.as_ref().map(|p| &p.key).or_else(|| {
            self.sending.iter().filter_map(|s| s.expect.as_ref()).find(|(p, ..)| *p == lane).map(|(_, key, _)| key)
        })
    }

    pub(super) fn writing(&self, peer: usize) -> bool {
        self.sending.iter().any(|s| s.expect.as_ref().is_some_and(|(p, ..)| *p == peer))
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn dispatch<const N: usize>(
        &mut self,
        native: &dyn ConsensusApi,
        stream: TimedStream,
        parts: [&[u8]; N],
        expect: Option<Expect<K>>,
        check: impl Fn(&dyn ConsensusApi) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<()> {
        if expect.is_none() && stream.detached_body().is_some() {
            check(native)?;
            // The authenticated statement was retained by the caller. There
            // is no live response channel and no implicit second attempt.
            super::super::timing::sample("public_reply_expired_count", 1);
            return Ok(());
        }
        if let Some((peer, ..)) = &expect {
            if self.busy(*peer) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        } else if self.sending.iter().filter(|s| s.expect.is_none()).count() >= 8 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut stream = stream.cooperative();
        let Some(tail) = first_write(&mut stream, parts, || check(native))? else {
            return self.finish_send(stream, expect);
        };
        self.sending.push_back(Sending { stream, tail, check: Box::new(check), expect });
        Ok(())
    }

    fn finish_send(&mut self, mut stream: TimedStream, expect: Option<Expect<K>>) -> io::Result<()> {
        if let Some((peer, key, permit)) = expect {
            // Only the full vectored write or its final suffix can reach
            // this point. The reader inherits the unspent I/O budget.
            stream.request_sent();
            self.start(peer, key, stream, permit)?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn pause_writes(&mut self) {
        self.pause_writes_at(Instant::now());
    }

    fn pause_writes_at(&mut self, now: Instant) {
        self.sending.retain_mut(|s| s.stream.pause_for_history(now));
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn resume_writes(&mut self) -> bool {
        self.sending.retain_mut(|s| s.stream.resume_after_history());
        !self.sending.is_empty()
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn progress(&mut self, native: &dyn ConsensusApi) {
        // Each direction gets one pass. Neither a slow peer nor a failed
        // recheck can stop another service from running on this turn.
        for _ in 0..self.sending.len() {
            let Some(mut s) = self.sending.pop_front() else { break };
            let result = match resume_tail(&mut s.stream, &mut s.tail, || (s.check)(native)) {
                Ok(false) => {
                    self.sending.push_back(s);
                    continue;
                }
                Ok(true) => self.finish_send(s.stream, s.expect),
                Err(e) => Err(e),
            };
            if result.is_err() {
                super::super::timing::sample("public_write_abandoned_count", 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::Frame;
    use std::{
        io::Read,
        net::{TcpListener, TcpStream},
        time::Duration,
    };

    struct Ledger;
    impl ConsensusApi for Ledger {}

    fn pair() -> (TimedStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let peer = listener.accept().unwrap().0;
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        (TimedStream::new(sender, Duration::from_secs(30)).unwrap().cooperative(), peer)
    }

    // Manufacture a short write without relying on a particular socket buffer size.
    fn partial(replies: &mut Replies<u8>, peer: usize, cut: Instant) -> TcpStream {
        let (stream, receiver) = pair();
        let mut stream = stream.first_write_by(cut);
        stream.write_all(b"A").unwrap();
        replies.sending.push_back(Sending {
            stream,
            tail: Tail { bytes: b"BC".to_vec(), written: 0, _memory: None },
            check: Box::new(|_| Ok(())),
            expect: Some((peer, 9, Frame::Fixed(1).reserve().unwrap())),
        });
        assert!(replies.busy(peer) && replies.lanes[peer].is_none());
        assert_eq!(replies.lane_key(peer), Some(&9));
        receiver
    }

    #[test]
    fn partial_request_expires_at_original_cut_and_frees_only_its_peer() {
        let mut replies = Replies::default();
        let cut = Instant::now() + Duration::from_secs(5);
        let mut expired = partial(&mut replies, 0, cut);
        let _live = partial(&mut replies, 1, cut + Duration::from_secs(5));
        replies.pause_writes_at(cut);
        assert!(!replies.busy(0) && replies.busy(1));
        assert_eq!(replies.lane_key(0), None);
        assert_eq!(replies.lane_key(1), Some(&9));
        assert!(replies.lanes.iter().all(Option::is_none));
        let mut bytes = Vec::new();
        expired.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"A");
    }

    #[test]
    fn a_partial_vote_rechecks_custody_after_history_and_never_defers_a_stop() {
        let mut emitted = vec![];
        let allowed = std::cell::Cell::new(true);
        let permit = || allowed.get().then_some(()).ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock));
        super::authorized_write(|| Ok(()), permit, || emitted.push(1)).unwrap();
        let error = super::authorized_write(|| {
            allowed.set(false);
            Ok(())
        }, permit, || emitted.push(2)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(emitted, vec![1]);
    }

    #[test]
    fn reply_reader_starts_after_entire_request_on_both_write_paths() {
        for resumed in [false, true] {
            let mut replies = Replies::default();
            let cut = Instant::now() + Duration::from_secs(5);
            let mut peer = if resumed {
                let peer = partial(&mut replies, 0, cut);
                replies.progress(&Ledger);
                peer
            } else {
                let (stream, peer) = pair();
                replies.dispatch(&Ledger, stream.first_write_by(cut), [b"A".as_slice(), b"BC"],
                    Some((0, 9, Frame::Fixed(1).reserve().unwrap())), |_| Ok(())).unwrap();
                peer
            };
            assert!(replies.sending.is_empty());
            assert_eq!(replies.lane_key(0), Some(&9));
            let lane = replies.lanes[0].take().expect("complete request must start its reader");
            assert_eq!(replies.lane_key(0), None);
            let mut frame = [0; 3];
            peer.read_exact(&mut frame).unwrap();
            assert_eq!(&frame, b"ABC");
            peer.write_all(b"R").unwrap();
            assert_eq!(lane.reader.join().unwrap().unwrap(), b"R");
        }
    }

    #[derive(Default)]
    struct Fragments {
        wire: Vec<u8>,
        calls: usize,
    }

    impl Write for Fragments {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            match self.calls {
                2 => return Err(io::ErrorKind::WouldBlock.into()),
                3 => return Err(io::ErrorKind::Interrupted.into()),
                _ => (),
            }
            let n = bytes.len().min(2);
            self.wire.extend_from_slice(&bytes[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn one_vectored_attempt_preserves_exact_suffix_across_every_header_boundary() {
        struct Prefix(usize, Vec<u8>);
        impl Write for Prefix {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                panic!("unexpected scalar write")
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
                if self.0 == 0 {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.1.extend(parts.iter().flat_map(|p| p.iter().copied()).take(self.0));
                Ok(self.1.len())
            }
        }
        let id = [7u8; 64];
        let route = [0, 1, 3];
        let len = 4u16.to_be_bytes();
        for assignment in [&[][..], id.as_slice()] {
            let parts = [b"SRP2".as_slice(), assignment, &route, &len, b"body"];
            let full = parts.concat();
            for n in 0..=full.len() {
                let mut stream = Prefix(n, Vec::new());
                let tail = first_write(&mut stream, parts, || Ok(())).unwrap();
                assert_eq!(stream.1, full[..n]);
                if n == full.len() {
                    assert!(tail.is_none());
                } else {
                    let tail = tail.unwrap();
                    assert_eq!(tail.written, 0);
                    assert_eq!(tail.bytes, full[n..]);
                }
            }
            let mut denied = Prefix(1, Vec::new());
            let err = first_write(&mut denied, parts, || Err(io::ErrorKind::WouldBlock.into()));
            assert!(matches!(err, Err(e) if e.kind() == io::ErrorKind::WouldBlock));
            assert!(denied.1.is_empty());
        }
    }

    #[test]
    fn partial_request_keeps_its_cursor_and_distinguishes_changed_authority() {
        let mut writer = Fragments::default();
        let mut written = 0;
        for at in [2, 2, 2, 4] {
            assert!(!advance(&mut writer, b"abcde", &mut written, || Ok(())).unwrap());
            assert_eq!(written, at);
        }
        assert!(advance(&mut writer, b"abcde", &mut written, || Ok(())).unwrap());
        assert_eq!(writer.wire, b"abcde");

        let mut writer = Fragments::default();
        let mut written = 0;
        assert!(!advance(&mut writer, b"abcde", &mut written, || Ok(())).unwrap());
        let stale = advance(&mut writer, b"abcde", &mut written, || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(writer.calls, 1);
        assert_eq!(writer.wire, b"ab");
        assert_eq!(written, 2);
    }
}
