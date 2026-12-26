//! Optional transport-only smoke test. The four-byte echo is not the
//! VSS protocol. This exercises the actual scheduler, monotonic socket
//! timeout and bounded polling on ephemeral loopback listeners without
//! loading any key or authorizing a delivery.
use super::super::{TimedStream, local_route_index};
use super::{IngressTurn, IngressTurns, Outbound, SOCKET_TIMEOUT, after_transfer};
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "four real loopback seats, run explicitly with --ignored --nocapture"]
fn panel_routes_recover_after_a_late_listener() {
    for delay in [0, 2500] {
        exercise(delay, false);
    }
}

#[test]
#[ignore = "four loopback seats with three overlapping purposes"]
fn concurrent_purposes_until_panel_complete() {
    for delay in [0, 2500] {
        exercise(delay, true);
    }
}

fn exercise(pause: u64, overlap: bool) {
    let windows = if overlap { [Some((417, 277)), Some((318, 285)), Some((569, 425))] } else { [None, Some((318, 285)), None] };
    let seats: [_; 4] = std::array::from_fn(|_| TcpListener::bind(("127.0.0.1", 0)).unwrap());
    let peers = seats.each_ref().map(|l| l.local_addr().unwrap());
    let ready = Arc::new(AtomicUsize::new(0));
    let start = Instant::now();

    let mut workers = Vec::with_capacity(4);
    for (seat, l) in seats.into_iter().enumerate() {
        l.set_nonblocking(true).unwrap();
        let ready = ready.clone();
        workers.push(thread::spawn(move || {
            let mut completed = [false; 120];
            let mut turns = IngressTurns::default();
            let mut routes = Outbound::default();
            let mut achieved = None;
            if seat == 3 {
                thread::sleep(Duration::from_millis(pause));
            }
            while ready.load(Ordering::Acquire) < 4 && start.elapsed() < Duration::from_secs(if overlap { 100 } else { 46 }) {
                let before = Instant::now();
                let t = turns.next(false);
                let mut st = if t == IngressTurn::Early { turns.accept_early(l.accept()).unwrap().map(|x| x.0) } else { None };
                let incoming = st.is_some();
                let mut can_accept = !incoming;
                let mut accept = |choice| -> io::Result<bool> {
                    if !t.accept_after_local(choice) || !std::mem::take(&mut can_accept) {
                        return Ok(false);
                    }
                    match l.accept() {
                        Ok((stream, _)) => {
                            st = Some(stream);
                            Ok(true)
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
                        Err(e) => Err(e),
                    }
                };
                let out = if incoming {
                    None
                } else {
                    routes
                        .select(
                            before,
                            seat,
                            &completed,
                            windows,
                            |p, a| Ok(completed[local_route_index(seat, p, a, seat, 0)]),
                            || accept(None),
                        )
                        .unwrap()
                };
                accept(out).unwrap();
                let run = (|| -> io::Result<usize> {
                    if let Some(i) = out {
                        let peer = i % 4;
                        routes.connecting(i % 24 / 8);
                        let sock = routes.socket_result(out, TcpStream::connect_timeout(&peers[peer], SOCKET_TIMEOUT))?;
                        let mut timed = TimedStream::new(sock, SOCKET_TIMEOUT)?;
                        let (a, b) = if i % 8 < 4 { (seat, peer) } else { (peer, seat) };
                        let header = [(i % 24 / 8) as u8, a as u8, b as u8, (i / 24) as u8];
                        let mut s = routes.socket(out, &mut timed);
                        s.write_all(&header)?;
                        let mut ack = [0; 4];
                        s.read_exact(&mut ack)?;
                        assert_eq!(ack, header);
                        return Ok(i);
                    }
                    if let Some(s) = st {
                        let mut timed = TimedStream::new(s, SOCKET_TIMEOUT)?;
                        let mut header = [0; 4];
                        timed.read_exact(&mut header)?;
                        let [p, a, b, h] = header.map(usize::from);
                        if p >= 3 || windows[p].is_none() || a.max(b) != seat || a == b || h > 4 {
                            return Err(io::ErrorKind::InvalidData.into());
                        }
                        if a == seat && h > 0 && h - 1 != seat && !completed[local_route_index(seat, p, h - 1, seat, 0)] {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        timed.write_all(&header)?;
                        return Ok(local_route_index(seat, p, a, b, h));
                    }
                    Err(io::ErrorKind::WouldBlock.into())
                })();
                let work = run.ok().and_then(|i| (!std::mem::replace(&mut completed[i], true)).then(|| before.elapsed()));
                if achieved.is_none() && completed.iter().enumerate().filter(|(i, x)| i % 24 / 8 == 1 && **x).count() == 30 {
                    achieved = Some(start.elapsed().as_millis());
                    ready.fetch_add(1, Ordering::AcqRel);
                }
                thread::sleep(after_transfer(work));
            }
            let counts = routes.observe_cut(1).unwrap();
            let done: [usize; 3] =
                std::array::from_fn(|p| completed.iter().enumerate().filter(|(i, x)| i % 24 / 8 == p && **x).count());
            println!(
                "overlap={overlap} pause_ms={pause} seat={seat} observed_ms={achieved:?} by_purpose={done:?} \
        attempts={} timeouts={} missing_rows={}",
                counts.attempted, counts.timeouts, counts.missing_rows
            );
        }));
    }
    for h in workers {
        h.join().unwrap()
    }
    assert_eq!(ready.load(Ordering::Acquire), 4);
}
