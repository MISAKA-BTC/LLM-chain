//! No wall-clock sleeps: explicit boundary samples and injected socket outcomes.
use super::*;

fn pair() -> (TimedStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let receiver = listener.accept().unwrap().0;
    receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    (TimedStream::new(sender, Duration::from_secs(60)).unwrap().cooperative(), receiver)
}

#[test]
fn fragments_and_history_do_not_extend_the_first_request() {
    let (stream, mut peer) = pair();
    let cut = Instant::now() + Duration::from_secs(20);
    let mut stream = stream.first_write_by(cut);
    assert_eq!(stream.write(b"A").unwrap(), 1);
    for kind in [io::ErrorKind::Interrupted, io::ErrorKind::WouldBlock] {
        assert_eq!(stream.transfer(libc::POLLOUT, |_| Err(kind.into())).unwrap_err().kind(), kind);
        assert!(stream.pause_for_history(Instant::now()));
        assert!(stream.resume_after_history());
    }
    let mut stream = stream.first_write_by(cut + Duration::from_secs(1));
    let n = stream.write_vectored(&[IoSlice::new(b"B"), IoSlice::new(b"C")]).unwrap();
    assert!((1..=2).contains(&n));
    assert!(stream.request_expired(cut));
    assert!(!stream.pause_for_history(cut));
    drop(stream);
    let mut data = Vec::new();
    peer.read_to_end(&mut data).unwrap();
    assert_eq!(data, &b"ABC"[..1 + n]);
}

#[test]
fn late_dispatch_cannot_resume_or_start_a_reply() {
    let (stream, mut peer) = pair();
    let mut stream = stream.first_write_by(Instant::now());
    assert!(!stream.resume_after_history());
    assert_eq!(stream.writable_now().unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    let result = stream.transfer(libc::POLLOUT, |_| panic!("late socket write"));
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    assert_eq!(stream.read(&mut [0]).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert!(matches!(stream.into_reply(), Err(e) if e.kind() == io::ErrorKind::InvalidInput));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}

#[test]
fn finishing_a_request_does_not_grant_another_io_budget() {
    let (stream, _peer) = pair();
    let cut = Instant::now() + Duration::from_secs(20);
    let mut stream = stream.first_write_by(cut);
    stream.write_all(b"ROUT").unwrap();
    let deadline = stream.deadline;
    stream.request_sent();
    stream.request_sent();
    assert_eq!(stream.deadline, deadline);
    assert!(stream.pause_for_history(cut));
    stream.idle_since = None;
    stream.deadline = Instant::now();
    let result = stream.transfer(libc::POLLOUT, |_| panic!("over budget"));
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
}
