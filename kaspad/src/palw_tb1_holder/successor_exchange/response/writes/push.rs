//! A release or ballot never opens a reply reader. Keep at most one
//! unfinished frame per peer and service, even across retained cohorts.
use super::{Check, ConsensusApi, Instant, Tail, TimedStream, first_write, io, resume_tail};
use crate::palw_tb1_holder::successor_exchange::timing;

struct Pending {
    stream: TimedStream,
    tail: Tail,
    check: Box<Check>,
}

#[derive(Default)]
pub(in crate::palw_tb1_holder::successor_exchange) struct OneWay {
    peers: [Option<Box<Pending>>; 4],
}

impl OneWay {
    pub(in crate::palw_tb1_holder::successor_exchange) fn busy(&self, peer: usize) -> bool {
        self.peers.get(peer).is_none_or(Option::is_some)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn dispatch<const N: usize>(
        &mut self,
        native: &dyn ConsensusApi,
        peer: usize,
        stream: TimedStream,
        parts: [&[u8]; N],
        check: impl Fn(&dyn ConsensusApi) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<()> {
        if self.busy(peer) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut stream = stream.cooperative();
        if let Some(tail) = first_write(&mut stream, parts, || check(native))? {
            self.peers[peer] = Some(Box::new(Pending { stream, tail, check: Box::new(check) }));
            timing::sample("public_push_partial_count", 1);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::palw_tb1_holder::successor_exchange) struct Pushes {
    pub handover: OneWay,
    pub freeze: [OneWay; 2],
    pub release: [OneWay; 2],
}

impl Pushes {
    // Retained jobs can still require shares after the ROLE seat changes.
    pub(in crate::palw_tb1_holder::successor_exchange) fn standby(&mut self) {
        self.handover = OneWay::default();
        self.freeze[0] = OneWay::default();
        self.release[0] = OneWay::default();
    }

    fn retain(&mut self, mut keep: impl FnMut(&mut Pending) -> bool) -> bool {
        let mut pending = false;
        let services = std::iter::once(&mut self.handover).chain(&mut self.freeze).chain(&mut self.release);
        for slot in services.flat_map(|s| &mut s.peers) {
            if let Some(write) = slot {
                if keep(write) {
                    pending = true;
                } else {
                    *slot = None;
                }
            }
        }
        pending
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn pause(&mut self) {
        let now = Instant::now();
        self.retain(|p| p.stream.pause_for_history(now));
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn resume(&mut self) -> bool {
        self.retain(|p| p.stream.resume_after_history())
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn progress(&mut self, native: &dyn ConsensusApi) {
        self.retain(|p| {
            match resume_tail(&mut p.stream, &mut p.tail, || (p.check)(native)) {
                Ok(false) => return true,
                Ok(true) => timing::sample("public_push_resumed_count", 1),
                Err(_) => timing::sample("public_push_abandoned_count", 1),
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        time::Duration,
    };

    struct Ledger;
    impl ConsensusApi for Ledger {}

    fn pair() -> (TimedStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let receiver = listener.accept().unwrap().0;
        receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        (TimedStream::new(sender, Duration::from_secs(2)).unwrap().cooperative(), receiver)
    }

    fn queue(lane: &mut OneWay, peer: usize, valid: bool) -> TcpStream {
        // Simulate an initial write which sent just the tag. The test
        // doesn't rely on filling the host's TCP buffer to a specific size.
        let (mut stream, reader) = pair();
        stream.write_all(b"SRP1").unwrap();
        lane.peers[peer] = Some(Box::new(Pending {
            stream,
            tail: Tail { bytes: b"share".to_vec(), written: 0, _memory: None },
            check: Box::new(move |_| if valid { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }),
        }));
        reader
    }

    fn contents(mut reader: TcpStream) -> Vec<u8> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn expired_authority_closes_only_its_socket_and_a_busy_peer_cannot_be_replaced() {
        let mut writes = Pushes::default();
        let stale = queue(&mut writes.release[0], 0, false);
        let live = queue(&mut writes.release[0], 1, true);
        let old = queue(&mut writes.release[1], 0, true);
        let (stream, duplicate) = pair();
        let err = writes.release[0].dispatch(&Ledger, 0, stream, [b"x".as_slice()], |_| panic!("peer busy")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(contents(duplicate).is_empty());
        writes.pause();
        writes.progress(&Ledger);
        assert!(!writes.resume());
        assert_eq!(contents(stale), b"SRP1");
        assert_eq!(contents(live), b"SRP1share");
        assert_eq!(contents(old), b"SRP1share");
    }

    #[test]
    fn first_byte_cut_expires_even_during_local_work() {
        let mut writes = Pushes::default();
        let (stream, reader) = pair();
        writes.handover.peers[1] = Some(Box::new(Pending {
            stream: stream.first_write_by(Instant::now()),
            tail: Tail { bytes: b"HCV1".to_vec(), written: 0, _memory: None },
            check: Box::new(|_| panic!("expired socket must not read history")),
        }));
        writes.pause();
        writes.progress(&Ledger);
        assert!(!writes.resume());
        assert!(contents(reader).is_empty());
    }

    #[test]
    fn partial_push_that_expires_after_pause_does_not_read_history_or_hold_the_lane() {
        let mut writes = Pushes::default();
        let (mut stream, reader) = pair();
        stream.write_all(b"H").unwrap();
        writes.handover.peers[1] = Some(Box::new(Pending {
            stream: stream.first_write_by(Instant::now()),
            tail: Tail { bytes: b"CV1".to_vec(), written: 0, _memory: None },
            check: Box::new(|_| panic!("expired tail must not recheck authority")),
        }));
        // The cut passed while another peer was being serviced. No
        // second pause call is needed for progress to retire this tail.
        writes.progress(&Ledger);
        assert!(!writes.handover.busy(1));
        assert_eq!(contents(reader), b"H");
    }

    #[test]
    fn standby_keeps_only_original_jobs_and_import_discards_everything() {
        let mut writes = Pushes::default();
        let handover = queue(&mut writes.handover, 2, true);
        let freeze = queue(&mut writes.freeze[0], 1, true);
        let release = queue(&mut writes.release[0], 2, true);
        let retained = queue(&mut writes.freeze[1], 3, true);
        let original = queue(&mut writes.release[1], 2, true);
        writes.standby();
        assert!(writes.resume());
        assert!(writes.freeze[1].busy(3) && writes.release[1].busy(2));
        for peer in [handover, freeze, release] {
            assert_eq!(contents(peer), b"SRP1");
        }
        drop(writes);
        assert_eq!(contents(original), b"SRP1");
        assert_eq!(contents(retained), b"SRP1");
    }
}
