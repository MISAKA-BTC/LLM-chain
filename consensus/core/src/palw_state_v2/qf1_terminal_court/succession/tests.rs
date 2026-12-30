use super::*;
mod fixture;
use fixture::{at, cut, edge, id, origin, publication, rebind};

fn frame(o: &Origin, events: &[Event]) -> Vec<u8> {
    let mut body = borsh::to_vec(o).unwrap();
    for event in events {
        event.serialize(&mut body).unwrap();
    }
    borsh::to_vec(&body).unwrap()
}

fn restore(o: &Origin, events: &[Event]) -> io::Result<SelectedSuccession> {
    native::decode(&frame(o, events), o.contract.transition.key())
}

#[test]
fn paired_freeze_binds_the_selected_cut_both_candidate_lists_and_the_original_terms() {
    let o = origin();
    let restored = restore(&o, &[]).unwrap();
    assert_eq!(restored.last(), o.edge);
    assert_eq!(restored.contract(), &o.contract);
    assert_eq!(restored.record(), &Record::initial(&o.contract).unwrap());
    assert!(restored.record().serving_assignment().is_none());
    for purpose in [Purpose::Ordinary, Purpose::Independent, Purpose::Return] {
        assert!(restored.election(purpose).is_none());
        assert!(restored.selected_seats(purpose, at(30)).is_err());
    }
    for i in 0..2 {
        let mut bad = o.clone();
        bad.population.candidates[i].pop();
        assert!(restore(&bad, &[]).is_err());
        let mut bad = o.clone();
        bad.population.candidates[i].swap(0, 1);
        assert!(restore(&bad, &[]).is_err());
    }
    let changes: [fn(&mut Origin); 8] = [
        |x| x.population.candidates.swap(0, 1),
        |x| x.population.root = id(999),
        |x| x.population.cut = cut(19),
        |x| x.edge.stable.block = id(998),
        |x| x.contract.closed += 1,
        |x| x.contract.ordinary.registrations[0].open = at(33),
        |x| x.contract.independent.qualification = id(997),
        |x| x.contract.calendar.recovery_term.close = at(151),
    ];
    for change in changes {
        let mut bad = o.clone();
        change(&mut bad);
        assert!(restore(&bad, &[]).is_err());
    }
}

#[test]
fn edge_replay_preserves_stability_parent_and_blue_progress_even_at_equal_daa() {
    let previous = edge(21);
    let mut next = edge(22);
    next.child.at.daa = previous.child.at.daa;
    next.valid(Some(previous)).unwrap();
    assert!(covers(previous.child.at, previous.child.at));
    assert!(!after(previous.child.at, previous.child.at));
    assert!(previous.valid(Some(previous)).is_err());
    let mut bad = next;
    bad.child.at.blue = previous.child.at.blue;
    assert!(bad.valid(Some(previous)).is_err());
    let mut bad = next;
    bad.child.at.daa -= 1;
    assert!(bad.valid(Some(previous)).is_err());
    // A multi-edge jump can have an unchanged stable cut. Its selected
    // parent cannot be the old child and its blue advance must cover the gap.
    let jump = Edge { stable: previous.stable, ..edge(25) };
    jump.valid(Some(previous)).unwrap();
    let reused = Edge { child: Cut { block: previous.child.block, ..jump.child }, ..jump };
    assert!(reused.valid(Some(previous)).is_err());
    let mut bad = jump;
    bad.child.at.blue = previous.child.at.blue + 3;
    assert!(bad.valid(Some(previous)).is_err());
    assert!(Edge { parent: previous.child.block, ..jump }.valid(Some(previous)).is_err());
    assert!(Edge { stable: cut(19), ..jump }.valid(Some(previous)).is_err());
    let mut bad = jump;
    bad.stable.block = id(999);
    assert!(bad.valid(Some(previous)).is_err());
    let mut bad = jump;
    bad.stable = previous.child;
    bad.stable.at.blue += 1;
    assert!(bad.valid(Some(previous)).is_err());
}

#[test]
fn reservation_checks_all_resources_and_charges_the_outer_frame() {
    let o = origin();
    let room = o.budget.room(&o.contract, at(41), at(50)).unwrap();
    assert_eq!(room.remaining, [9, 18, 9]);
    assert_eq!(room.required, o.budget.demand);
    assert_eq!(room.source, o.contract.reservations);
    assert!(o.budget.room(&o.contract, at(41), Position { blue: 81, ..at(50) }).is_err());
    let mut changed = o.clone();
    changed.budget.opportunities[1] += 1;
    assert!(changed.budget.room(&o.contract, at(41), at(50)).is_err());
    assert!(restore(&changed, &[]).is_err());
    for i in 0..6 {
        let mut bad = o.clone();
        bad.budget.demand.0[i] = 0;
        rebind(&mut bad);
        assert!(restore(&bad, &[]).is_err());
    }
    for i in 0..3 {
        let mut bad = o.clone();
        bad.budget.opportunities[i] = 0;
        rebind(&mut bad);
        assert!(restore(&bad, &[]).is_err());
    }
    let mut exact = o.clone();
    let size = o.retained_limit().unwrap();
    let initial = frame(&o, &[]).len() as u64;
    assert!(initial < size);
    exact.budget.demand.0[5] = initial;
    rebind(&mut exact);
    assert!(restore(&exact, &[]).is_err());
    exact.budget.demand.0[5] = size;
    rebind(&mut exact);
    assert_eq!(exact.retained_limit().unwrap(), size);
    restore(&exact, &[]).unwrap();
    exact.budget.demand.0[5] -= 1;
    rebind(&mut exact);
    assert!(restore(&exact, &[]).is_err());
}

#[test]
fn rejects_noncanonical_frames_displaced_keys_and_unearned_expiry() {
    let o = origin();
    let raw = frame(&o, &[]);
    let key = o.contract.transition.key();
    assert!(native::decode(&raw, id(99)).is_err());
    for n in [0, 3, 4, raw.len() - 1] {
        assert!(native::decode(&raw[..n], key).is_err());
    }
    let mut bad = raw.clone();
    bad[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(native::decode(&bad, key).is_err());
    let mut body = raw[4..].to_vec();
    body.pop();
    assert!(native::decode(&borsh::to_vec(&body).unwrap(), key).is_err());
    let mut body = raw[4..].to_vec();
    edge(25).serialize(&mut body).unwrap();
    body.push(u8::MAX);
    assert!(native::decode(&borsh::to_vec(&body).unwrap(), key).is_err());
    for n in [30, 151] {
        assert!(restore(&o, &[Event { edge: edge(n), action: Action::Expire }]).is_err());
    }
}

#[test]
fn signed_publications_replay_both_rankings_without_granting_duties() {
    let o = origin();
    let events = [publication(&o, Purpose::Ordinary, 25), publication(&o, Purpose::Independent, 26)];
    let prefix = restore(&o, &events[..1]).unwrap();
    assert!(prefix.election(Purpose::Independent).is_none());
    let restored = restore(&o, &events).unwrap();
    assert_eq!(restored.last(), events[1].edge);
    assert_eq!(restored.record().state, State::Pending);
    assert_eq!(restored.record().serving_assignment(), None);
    assert_eq!(prefix.election(Purpose::Ordinary).unwrap().result(), restored.election(Purpose::Ordinary).unwrap().result());
    for (i, purpose) in [Purpose::Ordinary, Purpose::Independent].into_iter().enumerate() {
        let draw = restored.election(purpose).unwrap();
        assert_eq!(draw.ranked_keys().len(), 8);
        let mut seats = draw.roster().ranked.clone();
        seats.sort_by_key(|s| s.operator);
        assert_eq!(seats, o.population.candidates[i]);
        assert!(restored.selected_seats(purpose, at(24)).is_err());
        let [first, last] = draw.roster().windows.as_slice() else { panic!("expected two registration windows") };
        let initial = restored.selected_seats(purpose, first.open).unwrap();
        assert_eq!(initial.status, Status::Waiting(0));
        assert_eq!(initial.ranks, [0, 1, 2, 3]);
        let promoted = restored.selected_seats(purpose, first.close).unwrap();
        assert_eq!(promoted.status, Status::Waiting(1));
        assert_eq!(promoted.ranks, [4, 5, 6, 7]);
        assert_eq!(promoted.vacancies.len(), 4);
        assert_eq!(restored.selected_seats(purpose, last.close).unwrap().status, Status::Exhausted);
    }
    // No registration and no incumbent certificate. Even after all ordinary
    // paths expire the independent draw alone cannot start a committee.
    for n in [41, 53, 61, 91, 151] {
        assert!(restored.start(edge(n)).is_err());
    }
}

#[test]
fn replay_requires_correct_certificate_time_stability_unique_lane_and_signature() {
    let o = origin();
    let first = publication(&o, Purpose::Ordinary, 25);
    let mut stale = first.clone();
    stale.edge.stable = o.edge.stable;
    stale.edge.valid(Some(o.edge)).unwrap();
    assert!(restore(&o, &[stale]).is_err());
    let mut displaced = first.clone();
    displaced.edge = edge(26);
    assert!(restore(&o, &[displaced]).is_err());
    let duplicate = publication(&o, Purpose::Ordinary, 26);
    assert!(restore(&o, &[first.clone(), duplicate]).is_err());
    let mut raw = frame(&o, &[first]);
    let key = o.contract.transition.key();
    native::decode(&raw, key).unwrap();
    // The last retained supporting release ends with its original signature.
    *raw.last_mut().unwrap() ^= 1;
    assert!(native::decode(&raw, key).is_err());
}
