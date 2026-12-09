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
