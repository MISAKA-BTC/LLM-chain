use super::*;
use crate::{
    config::params::palw_t12_shipped_params,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2},
};

fn fixture() -> (PalwStateParamsV2, PalwChainStateV2, Gc2Profile, IsolatedMinimalActivationV1, PalwBlockContextV2) {
    let h = Hash64::from_u64_word;
    let (base, mut value) = crate::palw_gc2::minimal_activation_v1::fixture();
    let mut parent = PalwChainStateV2::genesis();
    parent.last_point = Some(PalwBlockContextV2 { block: value.adoption_anchor.block,
        daa_score: value.adoption_anchor.daa_score, blue_score: value.adoption_anchor.blue_score, subsidy: 0 });
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
    route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&ProtocolProfileRow { version: 1, manifest: *base.manifest() }).unwrap());
    parent.kernel_route = Some(route);
    value.adoption_anchor.palw_state = parent.state_root();
    let point = PalwBlockContextV2 { block: h(60), daa_score: value.activation_daa, blue_score: 101, subsidy: 0 };
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = params.palw_consensus_mode else { panic!("native fixture needs V2") };
    (bundle.state, parent, base, value, point)
}

#[test]
fn minimal_activation_uses_exact_parent_once_and_native_undo_preserves_old_rows() {
    let (params, parent, base, value, point) = fixture();
    let profile = base.with_minimal_activation(value).unwrap();
    parent.check_gc2_protocol_profile(Some(profile)).unwrap();
    let legacy = parent.kernel_route.as_ref().unwrap().aux.get(&(TABLE, PROFILE_KEY.to_vec())).unwrap().clone();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    fold_capacity(&mut b, &parent, &PalwBlockContextV2 { daa_score: value.activation_daa - 1, ..point }, Some(profile)).unwrap();
    assert!(b.entries.is_empty());
    fold_capacity(&mut b, &parent, &point, Some(profile)).unwrap();
    fold_capacity(&mut b, &parent, &point, Some(profile)).unwrap();
    assert_eq!(b.entries.len(), 1);
    fold(&mut b, &point, profile).unwrap();
    assert_eq!(b.entries.len(), 1);
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: b.state.last_point, new: Some(point) });
    b.state.last_point = Some(point);
    let expected = b.state.state_root();
    let delta = PalwStateDeltaV2 { point, entries: b.entries };
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(child.state_root(), expected);
    child.check_gc2_protocol_profile(Some(profile)).unwrap();
    assert!(child.check_gc2_protocol_profile(Some(base)).is_err());
    assert_eq!(child.kernel_route.as_ref().unwrap().aux.get(&(TABLE, PROFILE_KEY.to_vec())).unwrap(), &legacy);
    assert_eq!(revert_delta_v2(&child, &delta, &params).unwrap().state_root(), parent.state_root());
    let mut replacement = delta.clone();
    let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut replacement.entries[0] else { panic!("activation insertion absent") };
    *old = new.clone();
    assert!(apply_delta_v2(&parent, &replacement, &params).is_err());
    assert!(revert_delta_v2(&child, &replacement, &params).is_err());
}

#[test]
fn checkpoint_cannot_promote_preboundary_unconfigured_or_substituted_activation() {
    let (_, parent, base, value, point) = fixture();
    let profile = base.with_minimal_activation(value).unwrap();
    let mut checkpoint = parent.clone();
    checkpoint.kernel_route.as_mut().unwrap().aux.insert((TABLE, MINIMAL_ACTIVATION_KEY.to_vec()), borsh::to_vec(&value).unwrap());
    assert!(checkpoint.check_gc2_protocol_profile(Some(profile)).is_err());
    checkpoint.last_point = Some(point);
    checkpoint.check_gc2_protocol_profile(Some(profile)).unwrap();
    assert!(checkpoint.check_gc2_protocol_profile(None).is_err());
    assert!(checkpoint.check_gc2_protocol_profile(Some(base)).is_err());
    let mut other = value; other.profile.max_jobs_per_cycle += 1;
    checkpoint.kernel_route.as_mut().unwrap().aux.insert((TABLE, MINIMAL_ACTIVATION_KEY.to_vec()), borsh::to_vec(&other).unwrap());
    assert!(checkpoint.check_gc2_protocol_profile(Some(profile)).is_err());
}

#[test]
fn wrong_parent_block_root_or_missing_native_p2_cannot_activate() {
    let (params, parent, base, value, point) = fixture();
    let extras = PalwTransitionExtrasV1::default();
    for case in 0..3 {
        let mut wrong = parent.clone();
        match case {
            0 => wrong.last_point.as_mut().unwrap().block = Hash64::from_u64_word(900),
            1 => wrong.last_point.as_mut().unwrap().blue_score += 1,
            _ => { wrong.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, PROFILE_KEY.to_vec())); },
        }
        let profile = base.with_minimal_activation(value).unwrap();
        let mut b = TransitionBuilder::new(&wrong, &params, false, false, false, false, &extras);
        assert!(fold_capacity(&mut b, &wrong, &point, Some(profile)).is_err());
        assert!(b.entries.is_empty());
    }
    let mut wrong = value; wrong.adoption_anchor.palw_state = Hash64::from_u64_word(901);
    let profile = base.with_minimal_activation(wrong).unwrap();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    assert!(fold_capacity(&mut b, &parent, &point, Some(profile)).is_err());
    assert!(b.entries.is_empty());
}

fn recorded_activation(
    params: &PalwStateParamsV2, parent: &PalwChainStateV2, base: Gc2Profile,
    value: IsolatedMinimalActivationV1, point: PalwBlockContextV2,
) -> PalwStateDeltaV2 {
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(parent, params, false, false, false, false, &extras);
    fold_capacity(&mut builder, parent, &point, Some(base.with_minimal_activation(value).unwrap())).unwrap();
    builder.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point().copied(), new: Some(point) });
    PalwStateDeltaV2 { point, entries: builder.entries }
}

#[test]
fn minimal_activation_replay_authenticates_the_whole_parent_and_undo_root() {
    let (params, parent, base, value, point) = fixture();
    let delta = recorded_activation(&params, &parent, base, value, point);
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    for case in 0..3 {
        let mut wrong = parent.clone();
        match case {
            0 => wrong.last_point.as_mut().unwrap().block = Hash64::from_u64_word(700),
            1 => wrong.last_point.as_mut().unwrap().blue_score += 1,
            _ => { wrong.kernel_route.as_mut().unwrap().aux.insert((TABLE, b"unrelated-native-row".to_vec()), vec![1]); },
        }
        assert!(check_minimal_activation_replay_boundary(&wrong, &delta, false).is_err());
        assert!(apply_delta_v2(&wrong, &delta, &params).is_err());
        assert!(super::super::apply_delta_prefix_v2(&wrong, &delta, 1, &params).is_err());
    }
    let prefix = super::super::apply_delta_prefix_v2(&parent, &delta, 1, &params).unwrap();
    assert_eq!(prefix.last_point(), parent.last_point());
    assert_eq!(prefix.gc2_minimal_activation().unwrap(), Some(value));
    let mut altered = child.clone();
    altered.kernel_route.as_mut().unwrap().aux.insert((TABLE, b"unrelated-native-row".to_vec()), vec![2]);
    // The child point and insertion still match; undo must additionally bind
    // the entire restored parent root, including rows this delta did not touch.
    check_minimal_activation_replay_boundary(&altered, &delta, true).unwrap();
    assert!(revert_delta_v2(&altered, &delta, &params).is_err());
    let restored = revert_delta_v2(&child, &delta, &params).unwrap();
    assert_eq!(restored.state_root(), parent.state_root());
    assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap().state_root(), child.state_root());
}

#[test]
fn minimal_activation_journal_rejects_wrong_point_duplicates_and_replacements() {
    let (params, parent, base, value, point) = fixture();
    let delta = recorded_activation(&params, &parent, base, value, point);
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    for case in 0..6 {
        let mut changed = delta.clone();
        match case {
            0 => changed.point.daa_score = value.activation_daa - 1,
            1 => changed.point.block = Hash64::from_u64_word(701),
            2 => { changed.entries.insert(1, changed.entries[0].clone()); },
            3 => { changed.entries.push(changed.entries.last().unwrap().clone()); },
            4 => { changed.entries.pop(); },
            _ => {
                let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut changed.entries[0] else { panic!("missing activation") };
                *old = new.clone();
            },
        }
        assert!(check_minimal_activation_replay_boundary(&parent, &changed, false).is_err());
        assert!(apply_delta_v2(&parent, &changed, &params).is_err());
        assert!(revert_delta_v2(&child, &changed, &params).is_err());
    }
}

fn public_crossing_fixture() -> (PalwStateParamsV2, PalwChainStateV2, Gc2Profile, PublicMinimalActivationV1) {
    let (params, mut parent, _, _, _) = fixture();
    let (public, mut value) = crate::palw_gc2::public_minimal_activation_v1::fixture();
    let base = Gc2Profile::from_public_activation(public).unwrap();
    let anchor = value.adoption_anchor;
    parent.last_point = Some(PalwBlockContextV2 { block: anchor.block, daa_score: anchor.daa_score,
        blue_score: anchor.blue_score, subsidy: 0 });
    let route = parent.kernel_route.as_mut().unwrap();
    route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&ProtocolProfileRow { version: 1, manifest: public.manifest }).unwrap());
    route.aux.insert((TABLE, PUBLIC_ACTIVATION_KEY.to_vec()), borsh::to_vec(&public).unwrap());
    let cursor = crate::palw_state_v2::exec_carrier::CURSOR;
    route.aux.insert((TABLE, cursor.to_vec()), borsh::to_vec(&(2u8, anchor.block, 0u64, 7u64, false)).unwrap());
    value.common.adoption_anchor.palw_state = parent.state_root();
    (params, parent, base, value)
}

#[test]
fn public_minimal_crossing_replays_original_parent_without_rewriting_prior_obligations() {
    let (params, parent, base, value) = public_crossing_fixture();
    let anchor = value.adoption_anchor;
    let cursor = crate::palw_state_v2::exec_carrier::CURSOR;
    let profile = base.with_public_minimal_activation(value).unwrap();
    let point = PalwBlockContextV2 { block: Hash64::from_u64_word(901), daa_score: value.activation_daa,
        blue_score: anchor.blue_score + 1, subsidy: 0 };
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    let late = PalwBlockContextV2 { daa_score: anchor.daa_score + 181, ..point };
    assert!(fold_capacity(&mut b, &parent, &late, Some(profile)).is_err());
    assert!(b.entries.is_empty());
    fold_capacity(&mut b, &parent, &point, Some(profile)).unwrap();
    assert_eq!(b.entries.len(), 1);
    assert!(matches!(&b.entries[0], PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(_) }
        if key.as_slice() == PUBLIC_MINIMAL_KEY));
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point().copied(), new: Some(point) });
    let delta = PalwStateDeltaV2 { point, entries: b.entries };
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(child.gc2_minimal_contract().unwrap(), Some(MinimalContract::Public(value)));
    assert!(child.gc2_minimal_activation().unwrap().is_none());
    child.check_gc2_protocol_profile(Some(profile)).unwrap();
    assert!(child.check_gc2_protocol_profile(Some(base)).is_err());
    let restored = revert_delta_v2(&child, &delta, &params).unwrap();
    assert_eq!(restored.state_root(), parent.state_root());
    assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap().state_root(), child.state_root());
    for key in [PROFILE_KEY, PUBLIC_ACTIVATION_KEY, cursor] {
        let mut missing = parent.clone();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key.to_vec()));
        assert!(apply_delta_v2(&missing, &delta, &params).is_err());
    }
    let mut replaced = delta.clone();
    if let PalwDeltaEntryV2::KernelRouteRow { key, .. } = &mut replaced.entries[0] { *key = MINIMAL_ACTIVATION_KEY.to_vec(); }
    assert!(apply_delta_v2(&parent, &replaced, &params).is_err());
}

#[test]
fn public_minimal_funded_original_survives_checkpoint_rollback_and_redo() {
    use crate::palw_state_v2::{PalwStateCarriageV2, gc2_original_receipt::tests::install_funded_fault_source};

    let (params, mut parent, base, mut value) = public_crossing_fixture();
    let h = Hash64::from_u64_word;
    let claim = install_funded_fault_source(
        parent.kernel_route.as_mut().unwrap(), base.manifest(), h(700), 0, h(701), h(702), h(703),
        base.manifest().activation_daa,
    );
    value.common.adoption_anchor.palw_state = parent.state_root();
    let profile = base.with_public_minimal_activation(value).unwrap();
    let original = parent.gc2_original_source(claim).unwrap().unwrap();
    assert!(original.open_daa < value.activation_daa && original.deadline > value.activation_daa);
    let anchor = value.adoption_anchor;
    let child_point = PalwBlockContextV2 {
        block: h(901), daa_score: value.activation_daa, blue_score: anchor.blue_score + 1, subsidy: 0,
    };
    let tip_point = PalwBlockContextV2 {
        block: h(902), daa_score: child_point.daa_score + 1, blue_score: child_point.blue_score + 1, subsidy: 0,
    };

    // Compare the profile fold's reference state against replay of persisted deltas.
    let fold_block = |before: &PalwChainStateV2, point: PalwBlockContextV2, crossing: bool| {
        let extras = PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(before, &params, false, false, false, false, &extras);
        fold_capacity(&mut builder, before, &point, Some(profile)).unwrap();
        if crossing {
            assert!(matches!(builder.entries.as_slice(), [PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(_) }]
                if key.as_slice() == PUBLIC_MINIMAL_KEY));
        } else {
            assert!(builder.entries.is_empty());
        }
        let elapsed = before.selected_rate_clock_ms().unwrap().unwrap() + 1;
        builder.write_kernel_row_encoded_v1(TABLE, crate::palw_state_v2::exec_carrier::CURSOR,
            Some(&(2u8, point.block, 0u64, elapsed, false))).unwrap();
        builder.entries.push(PalwDeltaEntryV2::LastPoint { old: before.last_point().copied(), new: Some(point) });
        builder.state.last_point = Some(point);
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let encoded = borsh::to_vec(&delta).unwrap();
        (builder.state, borsh::from_slice::<PalwStateDeltaV2>(&encoded).unwrap())
    };
    let (child, crossing) = fold_block(&parent, child_point, true);
    let (tip, successor) = fold_block(&child, tip_point, false);

    let checkpoint = |state: &PalwChainStateV2| borsh::to_vec(&PalwStateCarriageV2::from_state(state)).unwrap();
    let verify = |state: &PalwChainStateV2, reference: &PalwChainStateV2, active: bool| {
        assert_eq!(state.last_point(), reference.last_point());
        assert_eq!(state.state_root(), reference.state_root());
        assert_eq!(checkpoint(state), checkpoint(reference));
        state.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(state.gc2_minimal_contract().unwrap(), active.then_some(MinimalContract::Public(value)));
        assert_eq!(state.gc2_original_source(claim).unwrap().as_ref(), Some(&original));
        let elapsed = 7 + reference.last_point().unwrap().blue_score - anchor.blue_score;
        assert_eq!(state.selected_rate_clock_ms().unwrap(), Some(elapsed));
        assert_eq!(state.safe_frontier(), parent.safe_frontier());
        assert!(state.pending_payouts_iter().eq(parent.pending_payouts_iter()));
    };
    // Begin at each independently encoded checkpoint, including the state on the far side
    // of the activation. The node's carriage importer checks its externally supplied root.
    for (state, active) in [(&parent, false), (&child, true), (&tip, true)] {
        let decoded = borsh::from_slice::<PalwStateCarriageV2>(&checkpoint(state)).unwrap();
        let restored = decoded.into_state(&params, Some(state.state_root())).unwrap();
        verify(&restored, state, active);
        if state.last_point() == Some(&tip_point) {
            let undo_child = revert_delta_v2(&restored, &successor, &params).unwrap();
            verify(&undo_child, &child, true);
            let undo_parent = revert_delta_v2(&undo_child, &crossing, &params).unwrap();
            verify(&undo_parent, &parent, false);
            let redo_child = apply_delta_v2(&undo_parent, &crossing, &params).unwrap();
            verify(&redo_child, &child, true);
            let redo_tip = apply_delta_v2(&redo_child, &successor, &params).unwrap();
            verify(&redo_tip, &tip, true);
            assert!(apply_delta_v2(&redo_tip, &crossing, &params).is_err());
        }
    }
}
