use super::*;
use crate::palw_tb1::common_role::handover::restart::ledger::RestartWindows;

fn rules(interval_ms: u64) -> Rules {
    Rules {
        version: 1,
        origin_ms: 10_000,
        interval_ms,
        slot_limit: 32,
        order: [2, 0, 1, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 10,
        propagation_ms: 20,
        verification_ms: 15,
    }
}

#[test]
fn accepted_switch_never_reuses_a_partial_slot_or_resets_at_a_later_tip() {
    for delta in [1_000, 2_000] {
        let r = rules(delta);
        let stop = calendar_end(&r).unwrap();
        assert_eq!(range(&r, None, stop).unwrap(), (0, 32));
        assert_eq!(range(&r, Some(r.origin_ms - 1), stop).unwrap(), (0, 32));
        let at = r.origin_ms + 5 * delta;
        for activation in [at, at + 1, at + delta - 1] {
            let (first, end) = range(&r, Some(activation), stop).unwrap();
            assert_eq!((first, end), (6, 32));
            assert!(r.seat(first, 5).is_err());
            assert_eq!(r.seat(first, 6).unwrap(), 2);
            assert_eq!(r.seat(first, 23).unwrap(), 0);
        }
        assert_eq!(range(&r, Some(at + delta), stop).unwrap(), (7, 32));
        assert!(range(&r, Some(stop - 1), stop).is_err());
        assert!(range(&r, Some(stop), stop).is_err());
    }
}

#[test]
fn finite_lease_keeps_its_last_fractional_slot_and_exclusive_deadline() {
    let r = rules(1_000);
    let anchor = Some(10_200);
    assert_eq!(range(&r, anchor, 15_000).unwrap(), (1, 5));
    assert_eq!(range(&r, anchor, 15_001).unwrap(), (1, 6));
    assert!(range(&r, anchor, 11_000).is_err());
    assert!(range(&r, anchor, 9_999).is_err());
    assert_eq!(after(10).unwrap(), 11);
    assert!(after(u64::MAX).is_err());
    assert!(calendar_end(&Rules { origin_ms: u64::MAX, ..r }).is_err());
}

#[test]
fn normal_handover_and_conditional_restart_do_not_bridge_the_gap() {
    let windows = RestartWindows { normal_until_offset: 10, from_offset: 19, until_offset: 23 };
    for daa in [100, 109] {
        assert_eq!(contracts::restart_end(100, windows, daa).unwrap(), 110);
    }
    for daa in [119, 122] {
        assert_eq!(contracts::restart_end(100, windows, daa).unwrap(), 123);
    }
    for daa in [99, 110, 118, 123, u64::MAX] {
        assert!(contracts::restart_end(100, windows, daa).is_err());
    }
    assert!(contracts::restart_end(100, RestartWindows { from_offset: 9, ..windows }, 101).is_err());
    assert!(contracts::restart_end(u64::MAX - 21, windows, u64::MAX - 20).is_err());
}

#[test]
fn missing_carrier_keeps_its_slot_empty_and_is_not_a_role_replacement() {
    use payload::Kind;
    let r = rules(1_000);
    let no_seat_two = 0b1011;
    assert!(check_seats(Kind::Share, no_seat_two, &r, 2, 2).is_err());
    assert!(check_seats(Kind::Share, no_seat_two, &r, 2, 3).is_ok());
    assert!(check_seats(Kind::Share, 0b0011, &r, 2, 3).is_err());
    for kind in [Kind::InitialLease, Kind::NextLease, Kind::Handover] {
        assert!(check_seats(kind, no_seat_two, &r, 2, 3).is_err());
        assert!(check_seats(kind, 0b1111, &r, 2, 3).is_ok());
    }
}
