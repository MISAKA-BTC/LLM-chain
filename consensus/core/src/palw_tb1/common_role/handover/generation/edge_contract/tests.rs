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
        follow_on: [slot(110), slot(121), slot(123)],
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
        g.observe_lanes(header(n), [n == 101; 3]).unwrap();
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
    use book::reopen::{MAX_BYTES, Terms};
    let mut prior = empty();
    prior.reserve(id(88), &DUTY, &[(id(87), 1)]).unwrap();
    for with_paid in [false, true] {
        let mut saved = prior.clone();
        generation(&mut saved, with_paid.then(paid)).unwrap().paid.unwrap();
        let terms = Terms { role: service(40, 140, 142, 90), paid: with_paid.then(|| (PAID, paid().exec, paid().panel)) };
        let mut bytes = Vec::new();
        terms.append(&mut bytes);
        assert!(bytes.len() <= MAX_BYTES);
        for n in 0..bytes.len() {
            assert!(Terms::read(&mut &bytes[..n]).is_err());
        }
        let mut input = bytes.as_slice();
        let decoded = Terms::read(&mut input).unwrap();
        assert!(input.is_empty());
        saved.check_recorded_windows(ROLE, 0, decoded).unwrap();
        assert!(saved.check_initial_owners(ROLE, decoded).is_err());
        let mut retired = saved.clone();
        retired.release(id(88)).unwrap();
        assert!(retired.check_initial_owners(ROLE, decoded).is_err());
        let mut first = empty();
        generation(&mut first, with_paid.then(paid)).unwrap().paid.unwrap();
        first.check_initial_owners(ROLE, decoded).unwrap();
        assert!(saved.check_recorded_windows(ROLE, 1, decoded).is_err());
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

#[test]
fn last_panel_and_last_g14_must_each_leave_room_to_observe_acceptance() {
    let mut role_only = empty();
    generation(&mut role_only, None).unwrap();
    for (g14, end, final_edge) in [(120, 121, 123), (121, 122, 122), (121, 124, 124)] {
        let mut p = paid();
        p.follow_on[1] = Slot { end, ..slot(g14) };
        p.follow_on[2] = slot(final_edge);
        let mut b = empty();
        assert_eq!(generation(&mut b, Some(p)).unwrap().paid.unwrap_err(), Error::NoObservationRoom);
        assert_eq!(b, role_only);
    }
    let mut p = paid();
    p.follow_on[1].end = 124;
    p.follow_on[2] = slot(125);
    assert!(generation(&mut empty(), Some(p)).unwrap().paid.unwrap().is_some());
}

#[test]
fn g14_observation_overflow_is_not_free_capacity() {
    let mut p = paid();
    p.follow_on[1].end = u64::MAX;
    let mut b = empty();
    assert_eq!(generation(&mut b, Some(p)).unwrap().paid.unwrap_err(), Error::Invalid);
    assert!(b.contains(ROLE) && !b.contains(PAID));
}

#[test]
fn occupied_g14_preserves_prior_and_role_and_can_retry_on_another_branch() {
    let mut fork = empty();
    let mut busy = fork.clone();
    busy.reserve(id(701), &[slot(121)], &[]).unwrap();
    let mut expected = busy.clone();
    generation(&mut expected, None).unwrap();
    let err = generation(&mut busy, Some(paid())).unwrap().paid.unwrap_err();
    assert_eq!(err, Error::Booking(book::Error::Capacity { edge: 121, axis: 0 }));
    assert_eq!(busy, expected);
    assert!(generation(&mut fork, Some(paid())).unwrap().paid.unwrap().is_some());
}

#[test]
fn paid_observation_windows_are_absolute_on_nonzero_branch_base() {
    let base = 500;
    let duties = [Slot { start: base + 1, end: base + 300, ..DUTY[0] }];
    for early in [0, 1] {
        let mut p = paid();
        p.funding.duties = &duties;
        p.follow_on = [slot(base + 110), slot(base + 121 - early), slot(base + 123)];
        let funding = Funding { duties: &duties, ..role() };
        let mut b = empty();
        let result = begin(&mut b, header(0), base, service(40, 140, 142, 90), funding, Some(p)).unwrap().paid;
        if early == 0 {
            assert!(result.unwrap().is_some());
        } else {
            assert_eq!(result.unwrap_err(), Error::NoObservationRoom);
        }
        assert!(b.contains(ROLE));
        assert_eq!(b.contains(PAID), early == 0);
    }
}

#[test]
fn replay_must_recheck_stored_paid_windows_after_reconstructing_the_prior_book() {
    // A well-formed capacity record can still describe an impossible receipt order.
    let mut saved = empty();
    generation(&mut saved, None).unwrap();
    let role_only = saved.clone();
    let p = paid();
    let terms = book::reopen::Terms { role: service(40, 140, 142, 90), paid: Some((PAID, p.exec, p.panel)) };
    let mut slots = Vec::new();
    prepare(header(0), 0, &p.exec, &mut slots).unwrap();
    prepare(header(0), 0, &p.panel, &mut slots).unwrap();
    slots.extend([slot(110), slot(121), slot(122)]);
    commit(&mut saved, 0, [u64::MAX; 9], p.funding, slots).unwrap();
    assert!(saved.check_recorded_windows(ROLE, 0, terms).is_err());
    let (mut scratch, funding, job) = saved.replay_inputs(ROLE, terms).unwrap();
    let replayed = begin(&mut scratch, header(0), 0, terms.role, funding, job).unwrap();
    assert_eq!(replayed.paid.unwrap_err(), Error::NoObservationRoom);
    assert_eq!(scratch, role_only);
    assert!(saved.contains(PAID));
}

#[test]
fn replay_rejects_relabelled_exec_panel_or_feeds_without_observing_the_chain() {
    let mut saved = empty();
    generation(&mut saved, Some(paid())).unwrap().paid.unwrap();
    let saved = Book::decode(&saved.encode()).unwrap();
    let terms = book::reopen::Terms { role: service(40, 140, 142, 90), paid: Some((PAID, paid().exec, paid().panel)) };
    saved.check_recorded_windows(ROLE, 0, terms).unwrap();
    for i in 0..7 {
        let mut wrong = terms;
        let (owner, exec, panel) = wrong.paid.as_mut().unwrap();
        match i {
            0 => *owner = ROLE,
            1 => *owner = id(904),
            2 => std::mem::swap(exec, panel),
            3 => exec.demand[2][1] += 1,
            4 => panel.first_freeze -= 1,
            5 => panel.lane.end_daa = panel.lane.release_daa,
            _ => exec.lane.end_daa = panel.lane.release_daa + 1,
        }
        assert!(saved.check_recorded_windows(ROLE, 0, wrong).is_err());
    }
    saved.check_recorded_windows(ROLE, 0, terms).unwrap();
}

#[test]
fn retained_role_marker_never_frees_a_paid_freeze() {
    for own in [true, false] {
        let mut book = empty();
        let mut g = generation(&mut book, Some(paid())).unwrap();
        for n in 1..=140 {
            let lanes = if [101, 112, 140].contains(&n) { [true, true, !own] } else { [false; 3] };
            g.observe_lanes(header(n), lanes).unwrap();
        }
        assert_eq!(g.role.status(), if own { Status::TimingOnly } else { Status::OccupiedFreeze });
        for lane in g.paid.unwrap().unwrap() {
            assert_eq!(lane.status(), Status::OccupiedFreeze);
        }
    }
}

#[test]
fn storage_admission_matches_encoded_batches_and_does_not_spend_role_room() {
    let mut prior = empty();
    prior.reserve(id(600), &[slot(200)], &[(id(600), 1)]).unwrap();
    prior.reserve(id(601), &[slot(201)], &[(id(601), 1)]).unwrap();
    prior.release(id(601)).unwrap();
    let bytes = |p: Option<Paid<'_>>| {
        let mut copy = prior.clone();
        let terms =
            book::reopen::Terms { role: service(40, 140, 142, 90), paid: p.as_ref().map(|p| (p.funding.owner, p.exec, p.panel)) };
        generation(&mut copy, p).unwrap().paid.unwrap();
        let mut raw = copy.encode();
        terms.append(&mut raw);
        raw.len() + 10 + 64 * copy.locked_inputs().len()
    };
    let before = prior.encode();
    let role_only = bytes(None);
    let both = bytes(Some(paid()));
    let check = |limit| storage_room(&prior, &role(), Some(&paid()), true, |size| size <= limit);
    assert_eq!(check(role_only - 1), Err(Error::Invalid));
    assert_eq!(check(role_only), Ok(false));
    assert_eq!(check(both - 1), Ok(false));
    assert_eq!(check(both), Ok(true));
    assert_eq!(prior.encode(), before);
}

#[test]
fn candidate_preview_uses_one_parent_and_skips_completed_lanes() {
    let mut g = generation(&mut empty(), Some(paid())).unwrap();
    for n in 1..=140 {
        let h = header(n);
        assert!(g.preview(n, h.parent, h.blue, h.daa).is_err());
        let next = g.preview(n - 1, h.parent, h.blue, h.daa).unwrap();
        g.observe_lanes(h, [false; 3]).unwrap();
        let lanes = g.paid.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(next, [(n <= 101).then(|| lanes[0].status()), (n <= 112).then(|| lanes[1].status()), Some(g.role.status())]);
    }
    let mut g = generation(&mut empty(), None).unwrap();
    g.paid = Err(Error::Invalid);
    assert_eq!(g.preview(0, header(0).block, 104, 10).unwrap(), [None, None, Some(Status::Pending)]);
}

#[test]
fn simultaneous_lanes_cannot_borrow_scheduled_capacity() {
    let role = service(40, 140, 142, 90);
    let mut p = paid();
    for s in [&mut p.exec, &mut p.panel] {
        for d in &mut s.demand {
            d[8] = 1;
        }
    }
    assert_eq!(service_partition(12, [3; 6], 3, &role, Some(&p)), Ok(true));
    for axis in 0..6 {
        let mut cap = [3; 6];
        cap[axis] = if axis == 5 { 1 } else { 2 };
        assert_eq!(service_partition(12, cap, 3, &role, Some(&p)), Ok(false));
        assert_eq!(service_partition(12, cap, 3, &role, None), Ok(true));
    }
    assert_eq!(service_partition(12, [3; 6], 2, &role, Some(&p)), Ok(false));
    assert!(service_partition(12, [0; 6], 3, &role, None).is_err());
    assert!(service_partition(u64::MAX, [3; 6], 3, &role, None).is_err());
}

#[test]
fn scheduled_slice_is_reusable_at_the_exact_release_edge() {
    let mut role = service(113, 214, 216, 120);
    let p = paid();
    // Both paid lanes overlap, but the last PANEL slot ends at edge 114
    // exclusive. ROLE starts at 114 and can use the full partition.
    role.demand[0][2] = 2;
    assert_eq!(service_partition(0, [2; 6], 2, &role, Some(&p)), Ok(true));
    role.lane.start_edges -= 1;
    assert_eq!(service_partition(0, [2; 6], 2, &role, Some(&p)), Ok(false));
}

#[test]
fn selected_supply_checks_every_axis_and_preserves_role_when_paid_is_too_large() {
    for axis in 0..9 {
        let mut book = empty();
        let mut cap = [500_000; 9];
        cap[axis] = 1;
        let mut p = paid();
        // An independent duty outside all other windows.
        let mut extra = slot(400);
        extra.load[axis] = 2;
        let duties = [extra];
        p.funding.duties = &duties;
        let result = begin_limited(&mut book, header(0), 0, service(40, 140, 142, 90), role(), Some(p), cap);
        let progress = result.unwrap();
        assert!(progress.paid.is_err());
        assert!(book.contains(ROLE));
        assert!(!book.contains(PAID));
    }
}

#[test]
fn selected_supply_rechecks_live_tails_but_preserves_expired_history() {
    let mut book = empty();
    let cap = [1; 9];
    let mut past = slot(2);
    past.load[1] = 9;
    let mut live = slot(5);
    live.end = 10;
    live.load[0] = 0;
    book.reserve(id(1), &[past, live], &[]).unwrap();
    let prior = book.clone();
    assert!(book.reserve_from(id(2), &[slot(8)], &[], 8, cap).is_err());
    assert_eq!(book, prior);
    book.reserve_from(id(2), &[slot(10)], &[], 8, cap).unwrap();
    assert!(book.contains(id(1)));
    assert_eq!(Book::decode(&book.encode()).unwrap(), book);
}

#[test]
fn selected_exec_needs_both_cuts_and_first_eligible_edge() {
    let mut g = generation(&mut empty(), Some(paid())).unwrap();
    for n in 1..=99 {
        g.observe_lanes(header(n), [false; 3]).unwrap();
    }
    let cuts = g.paid.as_ref().unwrap().as_ref().unwrap().each_ref().map(|lane| lane.phase_positions()[4].unwrap().block);
    let child = header(101);
    assert!(g.exec_slot(99, header(99).block, child.blue, child.daa, cuts).is_err());
    g.observe_lanes(header(100), [false; 3]).unwrap();
    assert!(g.exec_slot(100, child.parent, child.blue + 500, child.daa, cuts).is_ok());
    assert!(g.exec_slot(100, header(99).block, child.blue, child.daa, cuts).is_err());
    assert!(g.exec_slot(100, child.parent, child.blue, 65, cuts).is_err());
    for i in 0..2 {
        let mut other = cuts;
        other[i] = id(999);
        assert!(g.exec_slot(100, child.parent, child.blue, child.daa, other).is_err());
    }
    g.observe_lanes(child, [true; 3]).unwrap();
    assert!(g.exec_slot(101, child.block, header(102).blue, header(102).daa, cuts).is_err());
}

#[test]
fn selected_panel_replays_the_same_exec_and_never_substitutes_occupancy() {
    for lost in [false, true] {
        let mut g = generation(&mut empty(), Some(paid())).unwrap();
        for n in 1..=111 {
            // Only an EXEC already verified from its receipt may leave
            // lane zero free when replaying its own publication.
            g.observe_lanes(header(n), [n == 101 && lost, n == 101, n == 101]).unwrap();
        }
        let cuts = g.paid.as_ref().unwrap().as_ref().unwrap().each_ref().map(|lane| lane.phase_positions()[4].unwrap().block);
        let child = header(112);
        let exec = header(101).block;
        assert_eq!(g.panel_slot(111, child.parent, child.blue + 500, child.daa, cuts, exec).is_ok(), !lost);
        assert!(g.panel_slot(111, child.parent, child.blue, child.daa, cuts, header(102).block).is_err());
        assert!(g.panel_slot(111, child.parent, child.blue, 70, cuts, exec).is_err());
        for i in 0..2 {
            let mut other = cuts;
            other[i] = id(999);
            assert!(g.panel_slot(111, child.parent, child.blue, child.daa, other, exec).is_err());
        }
        g.observe_lanes(child, [true; 3]).unwrap();
        assert!(g.panel_slot(112, child.block, header(113).blue, header(113).daa, cuts, exec).is_err());
    }
}

#[test]
fn preview_checks_interior_marker_collisions_without_adding_alternative_phases() {
    let window = |start| plan::Window { earliest: start, latest: start + 6, width: 1, load: [1; 9] };
    let schedule = plan::Plan { max_phase: 6, windows: [window(110), window(133), window(135)] };
    let exec = service(1, 101, 102, 65);
    let panel = service(1, 120, 121, 70);
    let mut limit = [500_000; 9];
    limit[0] = 1;
    let check = |role, partition| schedule.check_capacity(&[exec, panel, role], partition, 500_000, limit);
    let room = [500_000; 6];
    // At phase 0 Original occupies 116 and at phase 6 it occupies 110.
    // Neither endpoint collides with ROLE at 113, but phase 3 does.
    assert!(matches!(check(service(1, 113, 113, 90), room), Err(Error::Booking(book::Error::Capacity { edge: 113, axis: 0 }))));
    // Adjacent intervals are allowed. The G14 and Final envelopes overlap.
    assert_eq!(check(service(1, 117, 117, 90), room), Ok(()));
    let mut tight = room;
    tight[0] = 2;
    assert!(matches!(check(service(1, 117, 117, 90), tight), Err(Error::Booking(book::Error::Capacity { axis: 2, .. }))));
}
