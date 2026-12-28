use super::*;
use super::super::{apply_delta_v2, revert_delta_v2};

fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
}
fn finish(mut b: TransitionBuilder<'_>, p: PalwBlockContextV2, elapsed: u64)
    -> (PalwChainStateV2, PalwStateDeltaV2)
{
    let raw = borsh::to_vec(&(2u8, p.block, 0u64, elapsed, true)).unwrap();
    b.write_kernel_row(TABLE, super::super::exec_carrier::CURSOR.to_vec(), Some(raw)).unwrap();
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: b.state.last_point, new: Some(p) });
    b.state.last_point = Some(p);
    (b.state, PalwStateDeltaV2 { point: p, entries: b.entries })
}
fn initial(capacity: Option<u64>) -> (
    PalwStateParamsV2, PalwChainStateV2, PalwChainStateV2, PalwStateDeltaV2,
    LiveWindow, NativeTargetSnapshotV1, u64,
) {
    let (params, parent, verified, extras) = super::super::fast_cycle::tests::fixture_with_retained_stock(capacity);
    let id = verified.receipt().id();
    let profile = verified.receipt().profile;
    let p = point(121);
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    super::super::fast_cycle::bind(&mut b, &p, &verified).unwrap();
    let original_stock = super::super::fast_cycle::retained_stock(&b.state, id).unwrap();
    let s = NativeTargetSnapshotV1 {
        version: 1, profile: profile.id(), policy: profile.retarget.unwrap(), lease_source: id,
        sequence: 0, accepted: p, opened_ms: profile.origin_ms, target: profile.retarget.unwrap().initial_target,
        previous: None, update: None, completed_winners: Vec::new(),
    };
    let w = LiveWindow {
        version: 1, profile, lease_source: id, snapshot: s.id(), last_clock_ms: s.opened_ms,
        winners: BTreeMap::new(), incomplete: false, hold: None,
    };
    assert!(can_write(&b.state, &w, Some(&s)).unwrap());
    commit_window(&mut b, &w, Some(&s)).unwrap();
    let (child, delta) = finish(b, p, 0);
    (params, parent, child, delta, w, s, original_stock)
}

#[test]
fn target_snapshot_rejects_a_sibling_at_equal_blue_and_reopens_on_rollback() {
    let (_, _, mut child, _, w, s, _) = initial(None);
    let original = s.accepted;
    for changed in [
        PalwBlockContextV2 { block: h(999), ..original },
        PalwBlockContextV2 { daa_score: original.daa_score + 1, ..original },
    ] {
        child.last_point = Some(changed);
        assert!(validate_state(&child).is_err());
        assert!(child.check_current_fast_job_target(&w.profile, w.snapshot).is_err());
    }
    for valid in [PalwBlockContextV2 { block: h(999), blue_score: original.blue_score + 1, ..original }, original] {
        child.last_point = Some(valid);
        validate_state(&child).unwrap();
        child.check_current_fast_job_target(&w.profile, w.snapshot).unwrap();
    }
}

#[test]
fn target_frames_are_charged_to_real_lease_and_replay_undo_preserve_state() {
    let (params, parent, child, delta, w, s, original_stock) = initial(None);
    validate_state(&child).unwrap();
    super::super::fast_cycle::validate_state(&child).unwrap();
    assert_eq!(child.natural_target_current_snapshot().unwrap(), Some(s));
    child.check_current_fast_job_target(&w.profile, w.snapshot).unwrap();
    assert!(child.check_current_fast_job_target(&w.profile, h(999)).is_err());
    assert_eq!(super::super::fast_cycle::retained_stock(&child, w.lease_source).unwrap() - original_stock,
        retained_bytes(&child, w.lease_source).unwrap());
    check_delta(&child, &delta).unwrap();
    let replay = apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(replay.state_root(), child.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &params).unwrap().state_root(), parent.state_root());
}

#[test]
fn exhausted_stock_can_record_capacity_hold_without_growing_v1_codec() {
    let (_, _, reference, _, reference_window, _, _) = initial(None);
    let capacity = super::super::fast_cycle::retained_stock(&reference, reference_window.lease_source).unwrap();
    let (params, _, parent, _, mut w, _, _) = initial(Some(capacity));
    assert_eq!(super::super::fast_cycle::available_retained_stock(&parent, w.lease_source).unwrap(), 0);
    let old_raw = borsh::to_vec(&w).unwrap();
    let mut larger = w.clone();
    larger.winners.insert(h(900), NativeWinnerV1 { claim: h(900), original_block: h(122),
        registration: h(901), offer: h(902), target_snapshot: w.snapshot, accepted_clock_ms: w.last_clock_ms });
    assert!(!can_write(&parent, &larger, None).unwrap());
    w.incomplete = true;
    w.hold = Some(TargetHoldReasonV1::ObservationCapacity);
    let held_raw = borsh::to_vec(&w).unwrap();
    assert_eq!(held_raw.len(), old_raw.len() + 1);
    assert_eq!(frame_size(LIVE, Some(&old_raw)).unwrap(), frame_size(LIVE, Some(&held_raw)).unwrap());
    w.last_clock_ms += 1;
    assert!(can_write(&parent, &w, None).unwrap());
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    write_live(&mut b, &w).unwrap();
    let (child, delta) = finish(b, point(122), 1);
    assert_eq!(super::super::fast_cycle::retained_stock(&child, w.lease_source).unwrap(), capacity);
    assert_eq!(child.natural_target_current_snapshot().unwrap().unwrap().id(), w.snapshot);
    assert!(child.check_current_fast_job_target(&w.profile, w.snapshot).is_err());
    let replay = apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(replay.state_root(), child.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &params).unwrap().state_root(), parent.state_root());
}

#[test]
fn closing_window_is_immutable_and_zero_target_hold_cannot_freeze_positive_target() {
    let (params, _, parent, _, mut w, prior, _) = initial(None);
    let elapsed = prior.policy.observation_window_ms;
    let update = retarget(&prior.policy, prior.target, WindowMeasurementV1::Complete { elapsed_ms: elapsed, winners: 0 }).unwrap();
    let s = NativeTargetSnapshotV1 { version: 1, profile: prior.profile, policy: prior.policy,
        lease_source: prior.lease_source, sequence: 1, accepted: point(122), opened_ms: prior.opened_ms + elapsed,
        target: update.next, previous: Some(prior.id()), update: Some(update), completed_winners: Vec::new() };
    w.last_clock_ms = s.opened_ms;
    w.snapshot = s.id();
    assert!(can_write(&parent, &w, Some(&s)).unwrap());
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    commit_window(&mut b, &w, Some(&s)).unwrap();
    let (child, delta) = finish(b, point(122), elapsed);
    check_delta(&child, &delta).unwrap();
    let replay = apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(replay.state_root(), child.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &params).unwrap().state_root(), parent.state_root());
    assert!(!can_write(&child, &w, Some(&s)).is_ok());
    let mut corrupt = child.clone();
    let mut fake = s.clone();
    fake.update.as_mut().unwrap().reason = TargetUpdateReasonV1::Held(TargetHoldReasonV1::ExplicitZeroTarget);
    fake.target = prior.target;
    let route = corrupt.kernel_route.as_mut().unwrap();
    route.aux.remove(&(TABLE, key(s.id())));
    route.aux.insert((TABLE, key(fake.id())), borsh::to_vec(&fake).unwrap());
    w.snapshot = fake.id();
    route.aux.insert((TABLE, LIVE.to_vec()), borsh::to_vec(&w).unwrap());
    assert!(validate_state(&corrupt).is_err());
}

#[test]
fn native_clock_delta_must_cover_live_window_and_its_same_block_snapshot() {
    let (params, parent, child, mut delta, w, _, _) = initial(None);
    let entry = delta.entries.iter_mut().find(|entry| matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { table, key, .. } if *table == TABLE && key.as_slice() == LIVE)).unwrap();
    let PalwDeltaEntryV2::KernelRouteRow { new, .. } = entry else { unreachable!() };
    let mut changed = w.clone();
    changed.last_clock_ms += 1;
    *new = Some(borsh::to_vec(&changed).unwrap());
    assert!(check_delta(&parent, &delta).is_err());
    let extras = PalwTransitionExtrasV1::default();
    let b = TransitionBuilder::new(&child, &params, false, false, false, false, &extras);
    let (_, omitted) = finish(b, point(122), 1);
    assert!(apply_delta_v2(&child, &omitted, &params).is_err());
}
