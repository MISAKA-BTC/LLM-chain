use super::*;
fn policy() -> SchedulePolicy {
    let (_, a) = crate::palw_gc2::minimal_activation_v1::fixture();
    SchedulePolicy {
        exec_slot_mask: TxProfile::MARKET_1_EXEC_MASK,
        permit_lifetime_slots: 63,
        publication_lead_slots: 2,
        max_schedule_slots: 64,
        max_reservation_changes: 56,
        rate_clock: super::super::NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: 10000 },
        ..a.schedule
    }
}
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn rules(interval_ms: u64) -> Rules {
    Rules {
        version: crate::palw_tb1::carriage::RESERVED_MARKET_VERSION,
        origin_ms: 10000,
        interval_ms,
        slot_limit: 48000,
        order: [2, 0, 1, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 35,
        propagation_ms: 50,
        verification_ms: 20,
    }
}
#[test]
fn every_phase_and_subset_reverts_after_absolute_turn() {
    let p = policy();
    for start in 64u64..128 {
        for mask in 0u64..256 {
            let mut view = p.base_calendar();
            for (i, s) in (start..start + 64).filter(|s| s % 8 == 4).enumerate() {
                if mask & (1 << i) != 0 {
                    view.added.insert(s, h(1));
                }
            }
            assert_eq!((start..start + 64).filter(|&s| view.exec_slot(s)).count(), 56 - mask.count_ones() as usize);
            for s in start..start + 64 {
                assert_eq!(view.exec_slot(s + 64), p.exec_slot(s));
                assert_eq!(view.control_slot(s * MS + 999) == Some(s), !view.exec_slot(s));
                assert_eq!(view.exec_slot(s), s % 8 != 0 && view.owner(s).is_none());
            }
        }
    }
}
#[test]
fn existing_first_prefix_reverse_delete_and_protection() {
    let p = policy();
    let v = p.base_calendar();
    let w = [(55000, 92000)];
    assert!(v.reserve(h(1), 0, &w, &[], |_| Ok(true)).unwrap().is_empty());
    let fits = |t: &Effective<'_>| Ok(!t.exec_slot(68) && !t.exec_slot(84));
    assert_eq!(v.reserve(h(1), 0, &w, &[], fits).unwrap(), vec![68, 84]);
    assert!(v.reserve(h(1), 62000, &w, &[], fits).is_err());
    assert!(v.reserve(h(1), 0, &w, &[(64, 65)], fits).is_err());
    assert!(v.reserve(h(1), 0, &[(55000, 83999)], &[], fits).is_err());
    assert!(v.added.is_empty());
}
#[test]
fn fourth_opening_is_33_or_17_seconds_with_same_origin() {
    let p = policy();
    let mut view = p.base_calendar();
    let fourth = |v: &Effective<'_>| {
        let mut t = 0;
        for _ in 0..4 {
            t = v.next_control_timestamp(v.control_slot(t).unwrap()).unwrap() - 10000;
        }
        t
    };
    assert_eq!(fourth(&view), 33000);
    view.added.extend([(4, h(1)), (12, h(1))]);
    assert_eq!(fourth(&view), 17000);
    assert_eq!(view.next_control_timestamp(16), Some(35000));
}
#[test]
fn paid_windows_share_one_reservation_for_all_outages() {
    let p = policy();
    for step in [1000, 2000] {
        let r = rules(step);
        let duty = Duty { rules: &r, first: 13, end: 48000, active: 15 };
        let v = p.base_calendar();
        let b = v.job_booking(h(1), duty, 400000, 600000, &[]).unwrap().unwrap();
        let view = Effective::selected(&p, &[b]).unwrap();
        assert!(b.slots().unwrap().iter().all(|s| s % 8 == 4 && matches!(s,572..=628|844..=868)));
        for off in 0..4 {
            for start in [610000, 850000] {
                let route = view.route(duty, start, start + 30000, 5, Some(off), Some(2)).unwrap();
                assert_eq!(route.len(), 5);
                for t in &route {
                    assert_ne!(t.seat, off);
                    assert!(r.proposal_window(t.slot).unwrap().contains(&t.stamp));
                    assert_eq!(t.seat, r.seat(duty.first, t.slot).unwrap());
                    assert!(t.complete <= start + 30000);
                }
                assert!(route.windows(2).all(|t| t[0].slot < t[1].slot && t[0].control < t[1].control));
            }
        }
        assert!(v.job_booking(h(1), duty, 570000, 600000, &[]).is_err());
        assert!(v.job_booking(h(1), duty, 400000, 600000, &[(600, 631)]).is_err());
        assert!(v.job_booking(h(1), Duty { active: 7, ..duty }, 400000, 600000, &[]).is_err());
        assert!(view.job_booking(h(2), duty, 400000, 600000, &[]).is_err());
    }
}

#[test]
fn python_and_native_pin_the_same_genesis_domain() {
    assert_eq!(
        rules(1000).id().to_string(),
        "3bde6f8ed240ea82113a83b8f3ca7ad42fd92ee0e133598ee502383ee15b6013ff49c799319736002057f55bb605674791c1df02a70b4d039214492e3f756c3b"
    );
    assert_eq!(
        rules(2000).id().to_string(),
        "965536709e0c6b078cbb2042273d3e59a04cfad757b0d13733e21a2122b2dcd5b1476a54aca0c63c2dbcd9a79901b1850d37c1703dfbc57f0956ef67f4f2759c"
    );
}
