use super::{
    election::{Contract, Election, Lane, Purpose},
    start::{Capacity, Record, Selected, State, Stop},
    *,
};
use crate::{
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{
        common_keys::CommonDutyKeyBinding,
        common_role::{
            CommonRoleSeat, intent,
            promotion::{Registration, Roster},
        },
        stage_capacity::Resources,
    },
    tx::TransactionOutpoint,
};

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn at(n: u64) -> Position {
    Position { daa: n, blue: n * 2, edge: n }
}
fn w(a: u64, b: u64) -> Window {
    Window { open: at(a), close: at(b) }
}
fn contract() -> Contract {
    Contract {
        transition: Transition { network: id(1), genesis: id(2), predecessor: id(3), generation: 4 },
        rules: id(5),
        authority: id(6),
        holder_root: id(7),
        reservations: id(8),
        max_candidates: 8,
        closed: 10,
        calendar: Calendar {
            incumbent_until: at(40),
            certification: w(20, 30),
            ordinary: w(40, 50),
            replay: w(52, 55),
            same_successor: w(60, 70),
            recovery_registration: w(70, 90),
            recovery_start: w(90, 100),
            recovery_term: w(90, 150),
        },
        ordinary: Lane {
            candidates: id(9),
            vss: id(10),
            qualification: id(11),
            release_from: 12,
            release_until: 19,
            registrations: vec![w(25, 35)],
        },
        independent: Lane {
            candidates: id(12),
            vss: id(13),
            qualification: id(14),
            release_from: 12,
            release_until: 19,
            registrations: vec![w(70, 80), w(80, 90)],
        },
    }
}

#[test]
fn frozen_before_either_publication() {
    let c = contract();
    let normal = c.freeze(Purpose::Ordinary).unwrap();
    assert_ne!(normal, c.freeze(Purpose::Independent).unwrap());
    assert_ne!(Purpose::Ordinary.domain(), Purpose::Independent.domain());
    assert!(c.freeze(Purpose::Return).is_err());
    let mut changed = c.clone();
    changed.independent.candidates = id(101);
    assert_ne!(normal, changed.freeze(Purpose::Ordinary).unwrap());
    assert_eq!(c.transition.key(), changed.transition.key());
    changed.independent.vss = c.ordinary.vss;
    assert!(changed.validate().is_err());
    changed = c.clone();
    changed.closed = c.ordinary.release_from;
    assert!(changed.validate().is_err());
}

#[test]
fn no_expiry_from_one_clock_or_gap() {
    let c = contract();
    let record = Record::initial(&c).unwrap();
    for (edge, route) in [(40, Route::Ordinary), (52, Route::Replay), (60, Route::SameSuccessor), (90, Route::Independent)] {
        assert_eq!(record.route(&c, at(edge), at(edge - 1)), Ok(route));
    }
    for edge in [39, 50, 51, 55, 59, 70, 89, 100] {
        assert_eq!(record.route(&c, at(edge), at(edge - 1)), Err(Stop::Deadline));
    }
    for stable in [Position { daa: 69, ..at(70) }, Position { blue: 139, ..at(70) }, Position { edge: 69, ..at(70) }] {
        assert_eq!(record.route(&c, at(90), stable), Err(Stop::Deadline));
    }
}

fn binding(slot: u8, draw: &Election, c: &Contract) -> CommonDutyKeyBinding {
    let seat = draw.roster.ranked[slot as usize];
    CommonDutyKeyBinding {
        network: c.transition.network,
        assignment: draw.binding_id(),
        operator: seat.operator,
        bond: seat.bond,
        seat: slot,
        signing_key: [slot + 1; 2592],
        channels: [1, 2, 3].map(|n| id(100 * slot as u64 + n)),
    }
}

fn recovery(c: &Contract) -> (Election, Vec<Registration>) {
    let roster = Roster {
        round: Purpose::Independent.round(c.transition, c.rules, c.authority),
        freeze: c.freeze(Purpose::Independent).unwrap(),
        ranked: (0..4)
            .map(|i| CommonRoleSeat { operator: id(i + 50), bond: PalwBondKeyV2(TransactionOutpoint::new(id(i + 60), 0)) })
            .collect(),
        windows: c.independent.registrations.clone(),
    };
    let mut draw = Election { contract: c.id(), purpose: Purpose::Independent, result: id(81), roster, keys: vec![] };
    let mut rows = vec![];
    for slot in 0..4u8 {
        let keys = intent::key_id(&intent::binding_keys(&binding(slot, &draw, c)));
        draw.keys.push(keys);
        rows.push(Registration {
            slot,
            seat: draw.roster.ranked[slot as usize],
            keys,
            accepted: at(71 + u64::from(slot)),
            block: id(120 + u64::from(slot)),
        });
    }
    (draw, rows)
}
#[test]
fn independent_consumption_requires_all_receipts_and_never_authorizes_paid_work() {
    let c = contract();
    let pending = Record::initial(&c).unwrap();
    let (draw, rows) = recovery(&c);
    let root = draw.roster.registration_root(pending.key, &draw.keys, &rows).unwrap();
    let selected = || Selected {
        stable: at(89),
        candidate: at(90),
        block: id(91),
        registration_root: root,
        registrations: &rows,
        election: Some(&draw),
        certificate: None,
    };
    let mut room = Capacity {
        source: c.reservations,
        available: Resources([2; 6]),
        required: Resources([1; 6]),
        opportunities: [1; 3],
        remaining: [1; 3],
    };
    let check = |reg: &Registration| Ok(binding(reg.slot, &draw, &c));
    assert_eq!(pending.start(&c, None, &room, check), Err(Stop::History));
    assert_eq!(pending.start(&c, Some(Selected { election: None, ..selected() }), &room, check), Err(Stop::MissingElection));
    assert_eq!(pending.start(&c, Some(Selected { registrations: &rows[..3], ..selected() }), &room, check), Err(Stop::History));
    assert_eq!(
        pending.start(&c, Some(selected()), &room, |r| if r.slot == 3 { Err(Stop::Unfunded) } else { check(r) }),
        Err(Stop::Unfunded)
    );
    for i in 0..6 {
        room.available.0[i] = 0;
        assert_eq!(pending.start(&c, Some(selected()), &room, check), Err(Stop::Capacity));
        room.available.0[i] = 2;
    }
    let recovering = pending.start(&c, Some(selected()), &room, check).unwrap();
    assert_eq!(recovering.serving_assignment(), None);
    assert_eq!(recovering.start(&c, Some(selected()), &room, check), Err(Stop::Conflict));
    let reopened: Record = borsh::from_slice(&borsh::to_vec(&recovering).unwrap()).unwrap();
    assert_eq!(reopened, recovering);
    let State::Recovering(start) = reopened.state else { panic!() };
    let return_freeze = election::ReturnFreeze {
        closed: 100,
        certify: w(112, 118),
        start: w(126, 130),
        lane: Lane {
            candidates: id(222),
            vss: id(223),
            qualification: id(224),
            release_from: 101,
            release_until: 110,
            registrations: vec![w(118, 125)],
        },
    };
    let plan = return_freeze.plan(&c, start.assignment).unwrap();
    let prepared = reopened.prepare_return(&c, at(100), plan).unwrap();
    assert_eq!(prepared.prepare_return(&c, at(101), plan), Err(Stop::Conflict));
    assert_eq!(prepared.route(&c, at(126), at(125)), Ok(Route::ReturnToService));
    assert_eq!(prepared.expire(&c, at(149)), Err(Stop::Deadline));
    let expired = prepared.expire(&c, at(150)).unwrap();
    assert_eq!(expired.serving_assignment(), None);
    assert_eq!(expired.route(&c, at(151), at(150)), Err(Stop::Expired));
    assert_eq!(expired.key, pending.key);
    assert_eq!(expired.prepare_return(&c, at(151), plan), Err(Stop::Conflict));
}
