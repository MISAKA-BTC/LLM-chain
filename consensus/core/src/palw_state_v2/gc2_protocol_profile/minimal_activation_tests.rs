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
fn mainnet_market_minimal_restores_only_its_selected_court_and_undo_removes_exec() {
    use crate::palw_gc2::mainnet_contract_tests::{chain, market_exec_chain};
    let (params, mut parent, _, _) = public_crossing_fixture();
    let (stage, public, mut value) = market_exec_chain();
    let base = Gc2Profile::from_public_activation(public).unwrap();
    let anchor = value.adoption_anchor;
    parent.last_point = Some(PalwBlockContextV2 { block: anchor.block, daa_score: anchor.daa_score,
        blue_score: anchor.blue_score, subsidy: 0 });
    let route = parent.kernel_route.as_mut().unwrap();
    route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&ProtocolProfileRow { version: 1, manifest: public.manifest }).unwrap());
    route.aux.insert((TABLE, PUBLIC_ACTIVATION_KEY.to_vec()), borsh::to_vec(&public).unwrap());
    route.aux.insert((TABLE, PUBLIC_COURT_KEY.to_vec()), borsh::to_vec(&stage).unwrap());
    route.aux.insert((TABLE, crate::palw_state_v2::exec_carrier::CURSOR.to_vec()),
        borsh::to_vec(&(2u8, anchor.block, 0u64, 7u64, false)).unwrap());
    value.common.adoption_anchor.palw_state = parent.state_root();
    let profile = base.with_public_minimal_and_court(value, Some(&stage)).unwrap();
    let point = PalwBlockContextV2 { block: Hash64::from_u64_word(9801), daa_score: value.activation_daa,
        blue_score: anchor.blue_score + 1, subsidy: 0 };
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    fold_capacity(&mut builder, &parent, &point, Some(profile)).unwrap();
    builder.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point().copied(), new: Some(point) });
    let delta = PalwStateDeltaV2 { point, entries: builder.entries };
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    child.check_gc2_protocol_profile(Some(profile)).unwrap();
    assert!(child.check_gc2_protocol_profile(Some(base)).is_err());
    let mut swapped = child.clone();
    swapped.kernel_route.as_mut().unwrap().aux.insert((TABLE, PUBLIC_COURT_KEY.to_vec()), borsh::to_vec(&chain().0).unwrap());
    assert!(swapped.gc2_minimal_contract().is_err());
    let restored = revert_delta_v2(&child, &delta, &params).unwrap();
    assert_eq!(restored.state_root(), parent.state_root());
    assert!(restored.gc2_minimal_contract().unwrap().is_none());
    assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap().state_root(), child.state_root());
}

#[test]
fn public_minimal_crossing_replays_original_parent_without_rewriting_prior_obligations() {
    use crate::palw_state_v2::{
        PalwBondKeyV2, exec_carrier::{self, ConsumedCredit, CreditHold}, moe3_award::{AwardReceipt, row},
    };
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduleFreeze, ScheduledSpend};
    let (params, mut parent, base, mut value) = public_crossing_fixture();
    let cursor = exec_carrier::CURSOR;
    let id = Hash64::from_u64_word;
    let route = parent.kernel_route.as_mut().unwrap();
    route.aux.insert((TABLE, cursor.to_vec()), borsh::to_vec(&(2u8, value.adoption_anchor.block, 12u64, 12_000u64, false)).unwrap());
    // Two synthetic, indexed historical awards. One is still held for its round,
    // the other spent its published slot before the selected activation parent.
    for (round, consumed) in [(1u64, false), (2, true)] {
        let work = id(300 + round);
        let claim = id(310 + round);
        let miner = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(320 + round), 0));
        let award = AwardReceipt {
            source: id(330 + round), block: id(340 + round), work, model: id(8), reservation: id(350 + round),
            miner, coinbase: 100, purchase: 70, lp_cash: 20, panel: 5, bft: 5, bft_authority: id(10),
            bft_paid: false, deadline: value.adoption_anchor.daa_score - 3, market_terminal: None, unallocated_cash: 0, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0,
        };
        route.aux.insert((TABLE, row(b'r', claim.as_byte_slice())), borsh::to_vec(&award).unwrap());
        route.aux.insert((TABLE, row(b's', award.source.as_byte_slice())), borsh::to_vec(&claim).unwrap());
        route.aux.insert((TABLE, row(b'w', work.as_byte_slice())), borsh::to_vec(&claim).unwrap());
        route.aux.insert((TABLE, row(b'e', work.as_byte_slice())), borsh::to_vec(&(value.adoption_anchor.daa_score + 10)).unwrap());
        let purpose = ExecPurpose::Slice;
        let generation = value.schedule.generation;
        let freeze = ScheduleFreeze {
            network: Hash64::from_bytes(route.header.policy.network_domain), carrier_network: value.schedule.carrier_network,
            policy_generation: generation, generation, round, roster: id(12), purpose_domain: value.schedule.purpose_domain,
            credit_set: exec_carrier::credit_set_root(&std::collections::BTreeMap::from([(work, purpose)])),
            reservation: id(360 + round), allocation_policy: value.schedule.allocation_policy,
            first_slot: if consumed { 7 } else { 13 }, end_slot_exclusive: if consumed { 9 } else { 15 },
        };
        let block = id(370 + round);
        let hold = CreditHold { freeze: freeze.clone(), freeze_block: block, purpose };
        let lock = [exec_carrier::LOCK, work.as_byte_slice(), freeze.reservation.as_byte_slice()].concat();
        route.aux.insert((TABLE, lock), borsh::to_vec(&(block, generation, round, purpose)).unwrap());
        let seal = [exec_carrier::ROUND_FREEZE, &generation.to_be_bytes(), &round.to_be_bytes()].concat();
        if consumed {
            let seed = [31u8; 32];
            let allocation = id(32);
            route.aux.insert((TABLE, seal), borsh::to_vec(&(block, &freeze, 3u8, seed, allocation)).unwrap());
            let spend = ScheduledSpend { work, producer: miner, slot: 8, schedule_id: freeze.schedule_id(block, &seed, allocation),
                signed_anchor: id(23), signed_round: 3, permit_index: 0, header: [0; 32], purpose };
            let spent = ConsumedCredit { accepting: id(18), carrier: id(19), certificate_block: id(20),
                certificate_id: id(21), reservation: hold, spend };
            route.aux.insert((TABLE, [exec_carrier::USED, work.as_byte_slice()].concat()), borsh::to_vec(&spent).unwrap());
        } else {
            route.aux.insert((TABLE, seal), borsh::to_vec(&(block, &freeze, 2u8)).unwrap());
            route.aux.insert((TABLE, [exec_carrier::HELD, work.as_byte_slice()].concat()), borsh::to_vec(&hold).unwrap());
        }
    }
    exec_carrier::restore::check_snapshot(route).unwrap();
    value.common.adoption_anchor.palw_state = parent.state_root();
    let anchor = value.adoption_anchor;
    let profile = base.with_public_minimal_activation(value).unwrap();
    let point = PalwBlockContextV2 { block: Hash64::from_u64_word(901), daa_score: value.activation_daa,
        blue_score: anchor.blue_score + 1, subsidy: 0 };
    let extras = PalwTransitionExtrasV1::default();
    for name in ["parent block", "parent DAA", "parent blue", "parent root"] {
        let mut wrong = value;
        match name {
            "parent block" => wrong.common.adoption_anchor.block = Hash64::from_u64_word(986),
            "parent DAA" => wrong.common.adoption_anchor.daa_score -= 1,
            "parent blue" => wrong.common.adoption_anchor.blue_score -= 1,
            "parent root" => wrong.common.adoption_anchor.palw_state = Hash64::from_u64_word(987),
            _ => unreachable!(),
        }
        let wrong_profile = base.with_public_minimal_activation(wrong).unwrap();
        let mut trial = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        assert!(fold_capacity(&mut trial, &parent, &point, Some(wrong_profile)).is_err(), "{name}");
        assert!(trial.entries.is_empty(), "{name}");
        assert_eq!(trial.state.state_root(), anchor.palw_state, "{name}");
    }
    for daa in [anchor.daa_score - 1, value.activation_daa - 1, anchor.daa_score + 180] {
        let mut trial = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let candidate = PalwBlockContextV2 { daa_score: daa, ..point };
        fold_capacity(&mut trial, &parent, &candidate, Some(profile)).unwrap();
        if daa < value.activation_daa {
            assert!(value.check_child_daa(daa).is_err());
            assert!(trial.entries.is_empty());
            assert_eq!(trial.state.state_root(), anchor.palw_state);
        } else {
            assert_eq!(trial.entries.len(), 1);
            fold_capacity(&mut trial, &parent, &candidate, Some(profile)).unwrap();
            assert_eq!(trial.entries.len(), 1);
        }
    }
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
    assert!(parent.pending_schedule_freeze(value.schedule.generation, 1).unwrap().is_some());
    assert!(parent.exec_credit_hold(id(301)).is_some());
    assert!(parent.exec_credit_consumption(id(302)).is_some());
    let mut surviving = child.kernel_route.as_ref().unwrap().aux.clone();
    assert!(surviving.remove(&(TABLE, PUBLIC_MINIMAL_KEY.to_vec())).is_some());
    assert_eq!(surviving, parent.kernel_route.as_ref().unwrap().aux);
    exec_carrier::restore::check_snapshot(child.kernel_route.as_ref().unwrap()).unwrap();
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
    for name in ["duplicate", "replacement", "trailing byte"] {
        let mut corrupt = delta.clone();
        if name == "duplicate" {
            corrupt.entries.insert(1, corrupt.entries[0].clone());
        } else {
            let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut corrupt.entries[0] else { panic!("missing public row") };
            if name == "replacement" { *old = new.clone(); } else { new.as_mut().unwrap().push(0); }
        }
        assert!(apply_delta_v2(&parent, &corrupt, &params).is_err(), "{name}");
        assert!(revert_delta_v2(&child, &corrupt, &params).is_err(), "{name}");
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

    // These transitions carry no EXEC spend. Each control child closes
    // its own slot relative to the original authenticated cursor.
    let slot_ms = crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
    let origin = parent.selected_rate_clock_ms().unwrap().unwrap();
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
        let elapsed = before.selected_rate_clock_ms().unwrap().unwrap() + slot_ms;
        builder.write_kernel_row_encoded_v1(TABLE, crate::palw_state_v2::exec_carrier::CURSOR,
            Some(&(2u8, point.block, elapsed / slot_ms, elapsed, true))).unwrap();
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
        let elapsed = origin + (reference.last_point().unwrap().blue_score - anchor.blue_score) * slot_ms;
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

#[path = "public_crossing_accounting_tests.rs"]
mod public_crossing_accounting_tests;
