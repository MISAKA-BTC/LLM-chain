//! Reap abandoned VSS handshakes before spending a holder turn on one.
//! Voting and release packets share this listener and can be valid after FIN.
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};

const ACCEPT_BUDGET: usize = 16;

pub(super) fn accept(listener: &TcpListener) -> io::Result<(TcpStream, SocketAddr)> {
    drain(|| listener.accept())
}

fn drain(mut next: impl FnMut() -> io::Result<(TcpStream, SocketAddr)>) -> io::Result<(TcpStream, SocketAddr)> {
    // Listener is nonblocking. Exhaustion returns the same result as an
    // empty queue, leaving the normal local and outbound work eligible.
    for _ in 0..ACCEPT_BUDGET {
        let (stream, addr) = next()?;
        if !abandoned(&stream) {
            return Ok((stream, addr));
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}

fn abandoned(stream: &TcpStream) -> bool {
    if !peer_finished(stream) || stream.set_nonblocking(true).is_err() {
        return false;
    }
    // Never consume the first byte of a possibly valid one-way packet.
    // A common dealer route needs more bytes from the initiator in either
    // direction (fresh offer / response / key confirmation / receipt).
    let mut header = [0; 4];
    match stream.peek(&mut header) {
        Ok(0) => true,
        Ok(4) => {
            let [purpose, sender, receiver, phase] = header;
            purpose < 3 && sender < 4 && receiver < 4 && sender != receiver && phase <= 4
        }
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn peer_finished(stream: &TcpStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd { fd: stream.as_raw_fd(), events: libc::POLLRDHUP, revents: 0 };
    // SAFETY: one initialized descriptor, borrowed socket stays open for poll.
    let ready = unsafe { libc::poll(&mut fd, 1, 0) };
    ready == 1 && fd.revents & libc::POLLRDHUP != 0
}

#[cfg(target_os = "macos")]
fn peer_finished(stream: &TcpStream) -> bool {
    use std::{mem, os::fd::AsRawFd};
    const TCPS_CLOSE_WAIT: u8 = 5; // Darwin netinet/tcp_fsm.h
    let mut info = mem::MaybeUninit::<libc::tcp_connection_info>::uninit();
    let mut len = mem::size_of_val(&info) as libc::socklen_t;
    // SAFETY: getsockopt receives space for the full structure. Only read
    // the leading state byte on success with an explicit nonempty result.
    let result = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::IPPROTO_TCP, libc::TCP_CONNECTION_INFO, info.as_mut_ptr().cast(), &mut len)
    };
    result == 0 && len > 0 && unsafe { info.as_ptr().cast::<u8>().read() } == TCPS_CLOSE_WAIT
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_finished(_: &TcpStream) -> bool {
    false
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::Shutdown;
    use std::time::{Duration, Instant};

    const ROUTE: [u8; 4] = [2, 1, 2, 0];

    fn listen() -> TcpListener {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        l
    }

    fn dial(l: &TcpListener, data: &[u8], fin: bool) -> TcpStream {
        let mut s = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        s.write_all(data).unwrap();
        if fin {
            s.shutdown(Shutdown::Write).unwrap();
        }
        s
    }

    fn pending(l: &TcpListener) -> (TcpStream, SocketAddr) {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            match l.accept() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => std::thread::yield_now(),
                other => return other.unwrap(),
            }
        }
    }

    fn wait_fin(s: &TcpStream) {
        let until = Instant::now() + Duration::from_secs(2);
        while !peer_finished(s) {
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
    }

    #[test]
    fn fin_makes_both_vss_directions_unusable_even_with_data_queued() {
        let l = listen();
        for bytes in [ROUTE.to_vec(), [&[1, 2, 0, 4][..], &[9; 5811]].concat()] {
            let _client = dial(&l, &bytes, true);
            let (s, _) = pending(&l);
            wait_fin(&s);
            assert!(abandoned(&s));
        }
    }

    #[test]
    fn one_way_or_unknown_tag_survives_fin_with_every_byte_intact() {
        let l = listen();
        for tag in [b"HCV1", b"SFV1", b"SRP1", b"SRP2", b"TGC3", b"FCP1", b"????"] {
            let _client = dial(&l, tag, true);
            let (mut s, _) = pending(&l);
            wait_fin(&s);
            assert!(!abandoned(&s));
            let mut original = [0; 4];
            s.read_exact(&mut original).unwrap();
            assert_eq!(&original, tag);
        }
    }

    #[test]
    fn open_and_fragmented_handshakes_are_not_reaped() {
        let l = listen();
        for n in 0..=4 {
            let mut client = dial(&l, &ROUTE[..n], false);
            let (mut s, _) = drain(|| Ok(pending(&l))).unwrap();
            s.set_nonblocking(false).unwrap();
            assert_eq!(s.peer_addr().unwrap(), client.local_addr().unwrap());
            client.write_all(&ROUTE[n..]).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut received = [0; 4];
            s.read_exact(&mut received).unwrap();
            assert_eq!(received, ROUTE);
        }
    }

    #[test]
    fn bounded_drain_leaves_next_live_route_for_the_next_turn() {
        let l = listen();
        let _old: Vec<_> = (0..ACCEPT_BUDGET + 1).map(|_| dial(&l, &ROUTE, true)).collect();
        let live = dial(&l, &ROUTE, false);
        let mut queue: Vec<_> = (0..=ACCEPT_BUDGET)
            .map(|_| {
                let pair = pending(&l);
                wait_fin(&pair.0);
                pair
            })
            .collect();
        queue.push(pending(&l));
        let mut queue = queue.into_iter();
        assert_eq!(drain(|| Ok(queue.next().unwrap())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(queue.len(), 2);
        assert_eq!(drain(|| Ok(queue.next().unwrap())).unwrap().1, live.local_addr().unwrap());
        assert_eq!(accept(&l).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
