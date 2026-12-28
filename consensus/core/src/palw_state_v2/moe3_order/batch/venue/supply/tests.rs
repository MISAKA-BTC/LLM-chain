use super::*;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn sample(i: u8) -> Grant {
    Grant {
        terms: (h(1), h(2), h(3)),
        model: h(4),
        opening: h(5),
        round: 39,
        boundary: i,
        start: 42_000_000,
        lane: 7,
        serial: serial(70, 7, i).unwrap(),
        lease: h(6),
        qualification: h(7),
        assigned: h(8),
        conflict: None,
        finished: None,
    }
}
#[test]
fn listing_grant_all_nine_half_open_windows_and_serial_exhaustion() {
    let mut used = BTreeSet::new();
    for i in 0..9 {
        let g = sample(i);
        let (lower, upper) = g.window().unwrap();
        let at = g.start + 750000 + 15000 * u64::from(i);
        for (now, open) in [(at - 1, false), (at, true), (at + 1, true), (at + 14999, true), (at + 15000, false)] {
            assert_eq!((lower..=upper).contains(&now), open);
        }
        for n in [69, 70, 71] {
            for lane in [0, 1, 255] {
                assert!(used.insert(serial(n, lane, i).unwrap()));
            }
        }
    }
    assert!(serial(u64::MAX, 0, 0).is_err());
    assert!(serial(1, 256, 0).is_err());
    assert!(serial(1, 0, 9).is_err());
    assert!(Grant { start: u64::MAX, ..sample(8) }.window().is_err());
    assert!(Grant { round: 40, ..sample(8) }.window().is_err());
}
#[test]
fn listing_market_freeze_commits_opening_assignment_and_generation_before_reorg() {
    let g = sample(2);
    let original = g.policy(h(9)).unwrap();
    for row in [
        Grant { terms: (h(10), h(2), h(3)), ..g },
        Grant { opening: h(10), ..g },
        Grant { model: h(10), ..g },
        Grant { round: 2, ..g },
        Grant { lease: h(10), ..g },
        Grant { assigned: h(10), ..g },
        Grant { qualification: h(10), ..g },
        Grant { serial: g.serial + 2560, ..g },
        sample(3),
    ] {
        assert_ne!(original, row.policy(h(9)).unwrap());
    }
    assert_ne!(original, g.policy(h(11)).unwrap());
    let close = fast_vss::PhaseCutV1 { block: h(12), blue_score: 70, daa_score: 70, clock_ms: g.window().unwrap().0 };
    let sibling = fast_vss::PhaseCutV1 { block: h(13), ..close };
    assert_ne!(g.frozen_policy(h(9), close).unwrap(), g.frozen_policy(h(9), sibling).unwrap());
    assert_eq!(original, Grant { finished: Some(h(12)), ..g }.policy(h(9)).unwrap());
}
#[test]
fn listing_native_grant_wire_and_corrupt_clock_are_not_unassigned() {
    let row = Grant { conflict: Some(h(11)), finished: Some(h(12)), ..sample(1) };
    let raw = borsh::to_vec(&row).unwrap();
    assert_eq!(raw.len(), 662);
    let key = index(GRANT, h(13));
    for len in [raw.len() - 1, raw.len()] {
        let mut reader = NativeWireReaderV1::new(&raw[..len], len as u64);
        assert_eq!(scan(&key, &mut reader).unwrap().is_ok(), len == raw.len());
    }
    assert!(Grant { serial: 5, ..row }.window().is_err());
}

#[test]
fn simultaneous_market_capacity_closes_once_and_keeps_old_opening_after_handover() {
    let (params, state, _, mut extras) = crate::palw_state_v2::fast_cycle::tests::fixture();
    let mut schedule = crate::palw_state_v2::moe3_order::fixture_market_stage().schedule;
    schedule.schedule_partition.0[5] = u64::MAX;
    schedule.max_reservation_changes = 18;
    extras.exec_schedule_policy = Some(schedule);
    extras.t13_market_1 = Some(sample(0).terms);
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let p = PalwBlockContextV2 { block: h(900), blue_score: 122, daa_score: 121, subsidy: 0 };
    for m in [h(21), h(22)] {
        assert!(market_room(&b.state, &schedule).unwrap());
        reserve_market(&mut b, &p, m, p.block).unwrap();
        assert_eq!(allocate(&mut b, &p, m, p.block, 0, 1000).unwrap(), None);
    }
    assert!(!market_room(&b.state, &schedule).unwrap());
    assert!(reserve_market(&mut b, &p, h(23), p.block).is_err());
    let q = PalwBlockContextV2 { block: h(901), blue_score: 123, ..p };
    end_market(&mut b, &q, h(21), p.block).unwrap();
    assert!(end_market(&mut b, &q, h(21), p.block).is_err());
    reserve_market(&mut b, &q, h(23), q.block).unwrap();
    assert_eq!(read::<Lane>(db(&b.state).unwrap(), LANE, h(21)).unwrap(), Some((p.block, 0, Some(q.block))));
    assert_eq!(read::<Lane>(db(&b.state).unwrap(), LANE, h(23)).unwrap(), Some((q.block, 0, None)));
    assert!(entries(db(&b.state).unwrap(), GRANT).next().is_none());
}

#[test]
fn listing_tb1_origin_and_lagging_market_keep_the_original_window() {
    let mut profile = crate::palw_fast_final600::test_native_profile();
    profile.origin_ms = 1_700_000_000_000;
    let g = sample(8);
    let (from, to) = g.window().unwrap();
    let (lo, hi) = g.absolute_window(&profile).unwrap();
    assert_eq!(profile.cycle_at(profile.consensus_time(g.start).unwrap()), Some(70));
    assert_eq!((lo, hi), (profile.origin_ms + from, profile.origin_ms + to));
    let clock = |elapsed| profile.consensus_time(elapsed).unwrap();
    assert_eq!(restore::project(&profile, from - 1, 1000, clock(from)).unwrap().0, lo);
    assert_eq!(restore::project(&profile, to - 1000, 1000, clock(to + 500_000)).unwrap().0, hi);
    assert_eq!(restore::project(&profile, to, 1000, clock(to + 1)).unwrap().0, hi + 1);
    assert!(restore::project(&profile, from, 1000, clock(from - 1)).is_err());
    assert!(restore::project(&profile, from, 1000, ConsensusTimeMs(from)).is_err());
    assert!(restore::project(&profile, from, 0, clock(from)).is_err());
    assert!(Grant { start: u64::MAX - profile.origin_ms, ..g }.absolute_window(&profile).is_err());

    let (_, mut state, _, _) = crate::palw_state_v2::fast_cycle::tests::fixture();
    let mut p = crate::palw_state_v2::moe3_order::fixture_market_stage().market.unwrap().book;
    p.listing = Some(Policy { reference: 1, low: 1, high: 1, max_matches: 1 });
    p.max_step_ms = 1000;
    let raw = to + 500_000;
    let encode = |last: u64| borsh::to_vec(&(37u64, last, p)).unwrap();
    let key = (TABLE, CLOCK.to_vec());
    state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), encode(to - 1000));
    assert_eq!(candidate_clock(&state, &profile, clock(raw)).unwrap().0, hi);
    assert_eq!(raw_through(&state, &profile, hi, clock(raw + 1).0).unwrap(), clock(raw).0);
    state.kernel_route.as_mut().unwrap().aux.insert(key, encode(to));
    let entry =
        |last| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: CLOCK.to_vec(), old: Some(encode(last)), new: Some(encode(to)) };
    assert_eq!(replay_clock(&state, &profile, &[entry(to - 1000)], raw).unwrap(), hi);
    assert_eq!(raw_through(&state, &profile, hi, clock(raw + 1).0).unwrap(), hi);
    assert!(replay_clock(&state, &profile, &[], raw).is_err());
    assert!(replay_clock(&state, &profile, &[entry(to - 999)], raw).is_err());
    assert!(replay_clock(&state, &profile, &[entry(to - 1000), entry(to - 1000)], raw).is_err());
}
