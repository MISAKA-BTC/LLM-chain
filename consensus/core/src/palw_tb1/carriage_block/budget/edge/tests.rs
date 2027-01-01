use super::*;
use crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn limits() -> Load {
    Load::stage(TESTNET12_INITIAL_POLICY.partition)
}

fn position(edge: u64) -> Position {
    Position { edge, protected: Load::ZERO, reserved: Load::ZERO }
}

fn owner() -> Owner {
    Owner { id: h(500), fee_remaining: 100 }
}

fn demand(n: u64, eligible: &[u64]) -> Demand {
    Demand {
        id: h(n),
        owner: owner().id,
        priority: 0,
        eligible: eligible.to_vec(),
        after: vec![],
        inputs: vec![TransactionOutpoint::new(h(100 + n), 0)],
        cost: Load {
            resources: Resources([56_019, 181_236, 13, 71_000, 70_000, 123]),
            signatures: 13,
            fee_sompi: 5,
            markers: 1,
            ..Load::ZERO
        },
    }
}

#[test]
fn selected_depth_cannot_be_inferred_from_blue_daa_or_a_truncated_prefix() {
    let read = |id| {
        if id == h(6) {
            Ok((h(4), 50, 11))
        } else if id == h(4) {
            Ok((h(2), 9, 11))
        } else {
            Err(pending())
        }
    };
    assert_eq!(count_from_genesis(h(2), 10, h(2), 0, read).unwrap(), 0);
    assert_eq!(count_from_genesis(h(2), 10, h(6), 2, read).unwrap(), 2);
    for (genesis, limit) in [(h(2), 1), (h(1), 3)] {
        assert_eq!(count_from_genesis(genesis, 10, h(6), limit, read).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    for wrong in [(h(6), 50, 11), (h(2), 50, 11), (h(2), 48, 15), (h(2), 48, 8), (Hash64::default(), 48, 11)] {
        let result = count_from_genesis(h(2), 10, h(6), 2, |id| if id == h(6) { read(id) } else { Ok(wrong) });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

#[test]
fn absolute_position_requires_the_accepted_gc2_parent_and_header_identity() {
    use crate::{
        config::params::DEVNET_PARAMS,
        errors::consensus::{ConsensusError, ConsensusResult},
        header::{GC2_HEADER_VERSION, Gc2HeaderExtension, Header},
        palw_gc2::profile::fixture_profile,
    };
    use std::sync::Arc;
    struct History(Header, Hash64);
    impl ConsensusApi for History {
        fn get_header(&self, id: Hash64) -> ConsensusResult<Arc<Header>> {
            if id != self.0.hash {
                return Err(ConsensusError::MissingData(id));
            }
            Ok(Arc::new(self.0.clone()))
        }
        fn get_selected_parent_hash(&self, _: Hash64) -> ConsensusResult<Hash64> {
            Ok(self.1)
        }
    }
    let profile = fixture_profile(h(1));
    let mut p = DEVNET_PARAMS;
    p.palw_public_gc2 = Some(profile);
    p.genesis.hash = profile.manifest().genesis;
    p.genesis.daa_score = 0;
    let genesis = p.genesis.hash;
    let mut header = Header::new_finalized(
        GC2_HEADER_VERSION,
        vec![vec![genesis]].try_into().unwrap(),
        h(44),
        h(45),
        h(46),
        100,
        0x207fffff,
        17,
        crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
        20,
        0u64.into(),
        20,
        h(47),
    )
    .with_palw_state_root(h(48));
    header.gc2_extension = Gc2HeaderExtension { contract_id: profile.id(), security_parent: genesis, ordered_acceptance_root: h(9) };
    header.finalize();
    let id = header.hash;
    let mut history = History(header, genesis);
    assert_eq!(absolute_position(&p, &history, id).unwrap(), 1);
    assert_eq!(absolute_position(&p, &history, h(44)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    history.1 = h(10);
    assert_eq!(absolute_position(&p, &history, id).unwrap_err().kind(), io::ErrorKind::InvalidData);
    history.1 = genesis;
    history.0.blue_score += 1;
    assert_eq!(absolute_position(&p, &history, id).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn exact_room_on_each_axis_after_court_and_held_loads_never_wraps() {
    let z = Load::ZERO;
    for axis in 0..10 {
        let load = |n| {
            let mut v = [0; 10];
            v[axis] = n;
            Load::from_axes(v)
        };
        let limit = load(u64::MAX);
        assert_eq!(check(22, limit, load(u64::MAX - 7), load(2), load(4)), Ok(load(1)));
        assert_eq!(check(22, limit, load(u64::MAX - 7), load(2), load(5)), Ok(z));
        let err = check(22, limit, load(u64::MAX - 7), load(2), load(6)).unwrap_err();
        assert_eq!((err.edge, err.required, err.remaining), (22, 6, 5));
    }
}

#[test]
fn metered_original_uses_its_own_edge_and_cannot_displace_a_marker() {
    let z = Load::ZERO.resources;
    let stage = limits().resources;
    let charge = Charge { resources: demand(1, &[5]).cost.resources, storage_mass: 0, signatures: 13, fee_sompi: 5 };
    assert_eq!(check_charge(5, stage, z, z, charge).unwrap(), stage.subtract(charge.resources).unwrap());
    assert!(check_charge(0, stage, z, z, charge).is_err());
    let prior = Resources([1, 1, 0, 0, 0, 0]);
    assert!(check_charge(5, stage, z, prior, charge).is_err());
    assert!(check_charge(5, stage, prior, z, charge).is_err());
    assert!(check_charge(5, stage, z, z, Charge { storage_mass: 260_001, ..charge }).is_err());
}

#[test]
fn registration_lease_release_no_longer_need_a_static_split() {
    let mut join = demand(1, &[41]);
    join.cost.resources.0[..2].copy_from_slice(&[66_834, 224_496]);
    let mut lease = demand(2, &[42, 43]);
    lease.after.push(join.id);
    let mut release = demand(3, &[44, 45]);
    release.after.push(lease.id);
    release.cost.resources.0[..2].copy_from_slice(&[38_673, 111_852]);
    let e = check(43, limits(), Load::ZERO, release.cost, lease.cost).unwrap_err();
    assert_eq!(e, shortage(43, "transientMass", 181_236, 148_148));
    let positions: Vec<_> = (41..=46).map(position).collect();
    let batch = [release, join, lease];
    let placed = plan(limits(), &positions, &[owner()], &[], &batch).unwrap();
    assert_eq!(placed.iter().map(|p| p.edge).collect::<Vec<_>>(), [41, 43, 45]);
}

#[test]
fn canonical_order_backtracks_only_the_incoming_batch_and_checks_acceptance() {
    let a = demand(1, &[1, 2]);
    let b = demand(2, &[1]);
    let mut c = demand(3, &[3, 4]);
    c.after.push(a.id);
    let mut positions: Vec<_> = (1..=5).map(position).collect();
    let mut batch = [c, b, a];
    let expect = [
        Placement { id: h(1), edge: 2, child: 3 },
        Placement { id: h(2), edge: 1, child: 2 },
        Placement { id: h(3), edge: 4, child: 5 },
    ];
    assert_eq!(plan(limits(), &positions, &[owner()], &[], &batch).unwrap(), expect);
    batch.reverse();
    assert_eq!(plan(limits(), &positions, &[owner()], &[], &batch).unwrap(), expect);
    positions[3].protected.markers = 1;
    assert!(plan(limits(), &positions, &[owner()], &[], &batch).is_err());
    positions[3] = position(4);
    positions[1].reserved.markers = 1;
    assert!(plan(limits(), &positions, &[owner()], &[], &batch).is_err());
}

#[test]
fn original_eligibility_requires_distinct_carrier_and_observable_child() {
    let place = |positions: &[Position], edges: &[u64]| plan(limits(), positions, &[owner()], &[], &[demand(1, edges)]);
    let exact = [position(2), position(3)];
    assert_eq!(place(&exact, &[3]).unwrap_err().axis, "accepting child");
    for edges in [&[2, 2][..], &[3, 2], &[], &[1]] {
        assert!(place(&exact, edges).is_err());
    }
    assert!(place(&[position(2), position(4)], &[2]).is_err());
    let last = [position(u64::MAX - 1), position(u64::MAX)];
    assert_eq!(place(&last, &[u64::MAX]).unwrap_err().axis, "child overflow");
    assert_eq!(place(&last, &[u64::MAX - 1]).unwrap()[0].child, u64::MAX);
}

#[test]
fn payment_authority_and_stock_do_not_refresh_on_later_edges() {
    let mut positions = [position(1), position(2), position(3)];
    let mut batch = [demand(1, &[1]), demand(2, &[2])];
    let owner = owner();
    let fee_cap = Owner { fee_remaining: 9, ..owner };
    assert_eq!(plan(limits(), &positions, &[fee_cap], &[], &batch).unwrap_err(), shortage(2, "owner fee", 5, 4));
    assert!(plan(limits(), &positions, &[], &[], &batch).is_err());
    assert!(plan(limits(), &positions, &[owner, owner], &[], &batch).is_err());
    assert!(plan(limits(), &positions, &[owner], &batch[1].inputs, &batch).is_err());
    let mut cap = limits();
    cap.fee_sompi = 10;
    cap.resources.0[5] = 246;
    assert!(plan(cap, &positions, &[owner], &[], &batch).is_ok());
    positions[2].reserved.fee_sompi = 1;
    assert_eq!(plan(cap, &positions, &[owner], &[], &batch).unwrap_err(), shortage(3, "feeSompi", 10, 9));
    positions[2] = position(3);
    positions[2].protected.resources.0[5] = 1;
    assert_eq!(plan(cap, &positions, &[owner], &[], &batch).unwrap_err(), shortage(3, "retained", 246, 245));
    batch[1].inputs = batch[0].inputs.clone();
    assert_eq!(plan(limits(), &positions, &[owner], &[], &batch).unwrap_err().axis, "payment input");
}

#[test]
fn current_book_rejects_changed_inputs_and_capacity_without_changing_prior_owners() {
    let mut book = Book::new([1, u64::MAX, 100_000, 260_000, 260_000, u64::MAX, 134_217_728, 4_194_304, 246]).unwrap();
    let positions = [position(1), position(2), position(3), position(4)];
    let submit = |b: &mut Book, batch, n, e| reserve(b, h(batch), limits(), &positions, &[owner()], &[], &[demand(n, &[e])]);
    submit(&mut book, 10, 1, 1).unwrap();
    let first = Book::decode(&book.encode()).unwrap();
    assert!(submit(&mut book, 11, 2, 1).is_err());
    assert!(submit(&mut book, 11, 1, 2).is_err());
    assert!(submit(&mut book, 10, 2, 2).is_err());
    assert_eq!(book, first);
    submit(&mut book, 11, 2, 2).unwrap();
    assert!(submit(&mut book, 12, 3, 3).is_err());
    assert!(book.contains(h(10).as_bytes()) && book.contains(h(11).as_bytes()) && !book.contains(h(12).as_bytes()));
}

#[test]
fn search_bound_fails_closed_on_unplaceable_batch() {
    let positions: Vec<_> = (1..=10).map(position).collect();
    let edges: Vec<_> = (1..=8).collect();
    let batch: Vec<_> = (1..=9).map(|n| demand(n, &edges)).collect();
    assert_eq!(plan(limits(), &positions, &[owner()], &[], &batch).unwrap_err().axis, "search bound");
}

#[test]
fn w12_search_preserves_selected_markers_and_packet_work_across_reopen() {
    let mut cap = [u64::MAX; 9];
    cap[0] = 1;
    cap[5] = 70_013;
    cap[8] = 246;
    let mut book = Book::new(cap).unwrap();
    // Marker-free work on the first edge exceeds the packet work budget
    // by one. The following marker ends exactly at the next eligible edge.
    let work = Slot { start: 9, end: 10, load: [0, 0, 0, 0, 0, 1, 0, 0, 0] };
    let busy = Slot { start: 10, end: 11, load: [1, 0, 0, 0, 0, 0, 0, 0, 0] };
    book.reserve(h(400).as_bytes(), &[work, busy], &[]).unwrap();
    let mut restored = Book::decode(&book.encode()).unwrap();
    let positions: Vec<_> = (9..=14).map(position).collect();
    let first = demand(1, &[9, 10, 11, 12]);
    let mut next = demand(2, &[12, 13]);
    next.after.push(first.id);
    let submit = |book: &mut Book, batch: &[Demand]| reserve(book, h(401), limits(), &positions, &[owner()], &[], batch);
    let mut too_early = next.clone();
    too_early.eligible.pop();
    assert!(submit(&mut restored, &[first.clone(), too_early]).is_err());
    assert_eq!(restored, book);
    let placed = submit(&mut restored, &[next.clone(), first.clone()]).unwrap();
    assert_eq!(placed, [Placement { id: h(1), edge: 11, child: 12 }, Placement { id: h(2), edge: 13, child: 14 }]);
    assert_eq!(submit(&mut book, &[first, next]).unwrap(), placed);
    assert_eq!(restored.encode(), book.encode());
    let calendar = restored.remaining_by_edge().unwrap();
    assert_eq!(calendar[&9][8], 0);
    assert_eq!(calendar[&u64::MAX], cap);
    assert!(reserve(&mut restored, h(402), limits(), &[], &[], &[], &[]).is_err());
    assert_eq!(restored, book);
}
