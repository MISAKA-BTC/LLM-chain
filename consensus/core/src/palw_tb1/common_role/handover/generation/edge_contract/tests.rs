use super::*;

fn id(n: u64) -> Id {
    let mut bytes = [0; 64];
    bytes[0..8].copy_from_slice(&n.to_be_bytes());
    bytes
}
fn header(n: u64) -> Header {
    Header { block: id(n + 2), parent: id(n + 1), blue: 100 + n * 4, daa: 10 + n / 2 }
}
fn service(start: u64, first: u64, last: u64, release: u64) -> Service {
    let mut demand = [[0, 1, 1, 1, 1, 1, 1, 1, 0]; 5];
    demand[4][0] = 1;
    Service {
        lane: Lane {
            start_edges: start,
            phase_edges: [48, 16, 16, 16],
            min_blue: [1; 6],
            freeze_from_daa: 11,
            release_daa: release,
            end_daa: release + 1,
            max_edges: last,
        },
        rates: [1; 4],
        first_freeze: first,
        demand,
    }
}
fn slot(start: u64) -> Slot {
    Slot { start, end: start + 1, load: [1; 9] }
}
const ROLE: Id = [61; 64];
const PAID: Id = [62; 64];
const DUTY: [Slot; 1] = [Slot { start: 1, end: 300, load: [0, 0, 0, 0, 0, 0, 0, 0, 1] }];
fn role() -> Funding<'static> {
    Funding { owner: ROLE, coins: &[(ROLE, 0)], duties: &DUTY }
}
fn paid() -> Paid<'static> {
    Paid {
        exec: service(1, 101, 102, 65),
        panel: service(1, 112, 113, 70),
        funding: Funding { owner: PAID, coins: &[(PAID, 1), (PAID, 2)], duties: &DUTY },
        follow_on: [slot(110), slot(116), slot(120)],
    }
}
fn empty() -> Book {
    let mut cap = [500_000; 9];
    cap[0] = 1;
    Book::new(cap).unwrap()
}
fn generation(b: &mut Book, p: Option<Paid<'_>>) -> Result<Progress, Error> {
    begin(b, header(0), 0, service(40, 140, 142, 90), role(), p)
}

#[test]
fn role_outlives_paid_rejection_without_partial_reservations() {
    let mut witness = empty();
    generation(&mut witness, None).unwrap();
    let mut b = empty();
    let mut p = paid();
    p.funding.coins = &[(PAID, 1), (ROLE, 0)];
    let mut g = generation(&mut b, Some(p)).unwrap();
    assert_eq!(g.paid.unwrap_err(), Error::Booking(book::Error::CoinInUse));
    assert_eq!(b, witness);
    for n in 1..=140 {
        g.role.advance(header(n), false).unwrap();
    }
    assert_eq!(g.role.positions().unwrap()[5], header(140));
}
#[test]
fn no_second_attempt_on_missed_first_freeze_and_replay_from_common_parent() {
    let mut b = empty();
    let g = generation(&mut b, Some(paid())).unwrap();
    let [mut exec, mut panel] = g.paid.unwrap().unwrap();
    for n in 1..=101 {
        exec.advance(header(n), n == 101).unwrap();
        panel.advance(header(n), n == 101).unwrap();
    }
    assert_eq!(exec.status(), Status::OccupiedFreeze);
    assert!(exec.advance(header(102), false).is_err());
    assert!(panel.positions().is_none());
    exec.rewind(header(100)).unwrap();
    let sibling = Header { block: id(900), ..header(101) };
    exec.advance(sibling, false).unwrap();
    assert_eq!(exec.positions().unwrap()[5], sibling);
    assert!(b.contains(ROLE) && b.contains(PAID));
}
#[test]
fn earliest_joint_and_latest_original_observation_are_independent() {
    for case in 0..3 {
        let mut p = paid();
        match case {
            0 => p.exec.first_freeze = 99,
            1 => p.panel.first_freeze = 111,
            _ => p.follow_on[0] = slot(109),
        }
        let mut b = empty();
        assert_eq!(generation(&mut b, Some(p)).unwrap().paid.unwrap_err(), Error::NoObservationRoom);
        assert!(b.contains(ROLE) && !b.contains(PAID));
    }
}
#[test]
fn prior_court_is_never_replaced_and_invalid_role_has_no_effect() {
    let mut b = empty();
    b.reserve(id(601), &[slot(142)], &[]).unwrap();
    let before = b.clone();
    assert!(matches!(generation(&mut b, Some(paid())), Err(Error::Booking(book::Error::Capacity { edge: 142, axis: 0 }))));
    assert_eq!(b, before);
}

#[test]
fn one_occupied_close_cannot_stall_role_or_move_exec_on_the_same_branch() {
    let mut book = empty();
    let mut g = generation(&mut book, Some(paid())).unwrap();
    for n in 1..=140 {
        assert!(g.pending());
        g.observe(header(n), n == 101).unwrap();
    }
    assert!(!g.pending());
    assert_eq!(g.role.positions().unwrap()[5], header(140));
    let [exec, panel] = g.paid.unwrap().unwrap();
    assert_eq!(exec.status(), Status::OccupiedFreeze);
    assert_eq!(panel.positions().unwrap()[5], header(112));
    assert!(book.contains(PAID));
}

#[test]
fn extra_marker_capacity_cannot_override_an_exclusive_court_or_role_edge() {
    let mut b = Book::new([500_000; 9]).unwrap();
    b.reserve(id(601), &[slot(142)], &[]).unwrap();
    let before = b.clone();
    assert_eq!(generation(&mut b, Some(paid())).unwrap_err(), Error::Invalid);
    assert_eq!(b, before);
}

#[test]
fn reopen_replays_only_current_services_and_preserves_prior_duties() {
    use book::reopen::{Terms, MAX_BYTES};
    let mut prior = empty();
    prior.reserve(id(88), &DUTY, &[(id(87), 1)]).unwrap();
    for with_paid in [false, true] {
        let mut saved = prior.clone();
        generation(&mut saved, with_paid.then(paid)).unwrap().paid.unwrap();
        let terms = Terms {
            role: service(40, 140, 142, 90),
            paid: with_paid.then(|| (PAID, paid().exec, paid().panel)),
        };
        let mut bytes = Vec::new();
        terms.append(&mut bytes);
        assert!(bytes.len() <= MAX_BYTES);
        for n in 0..bytes.len() {
            assert!(Terms::read(&mut &bytes[..n]).is_err());
        }
        let mut input = bytes.as_slice();
        let decoded = Terms::read(&mut input).unwrap();
        assert!(input.is_empty());
        let (mut scratch, funding, job) = saved.replay_inputs(ROLE, decoded).unwrap();
        assert_eq!(scratch, prior);
        begin(&mut scratch, header(0), 0, decoded.role, funding, job).unwrap().paid.unwrap();
        assert_eq!(scratch, saved);
        assert!(saved.replay_inputs(id(88), decoded).is_err());
        if with_paid {
            let mut duplicate = decoded;
            duplicate.paid.as_mut().unwrap().0 = ROLE;
            assert!(saved.replay_inputs(ROLE, duplicate).is_err());
            duplicate.paid.as_mut().unwrap().0 = [0; 64];
            let mut malformed = Vec::new();
            duplicate.append(&mut malformed);
            assert!(Terms::read(&mut malformed.as_slice()).is_err());
        }
        bytes[0] = 2;
        assert!(Terms::read(&mut bytes.as_slice()).is_err());
    }
}
