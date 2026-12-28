use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

fn h(x: u64) -> Hash64 {
    Hash64::from_u64_word(x)
}

fn bytes(value: impl borsh::BorshSerialize) -> Vec<u8> {
    borsh::to_vec(&value).unwrap()
}

fn draw() -> PanelReplayDuty {
    PanelReplayDuty {
        chain: [1; 64],
        original: h(1),
        original_block: h(2),
        certificate: h(3),
        deadline: 10,
        duty: [4; 64],
        selected: vec![h(5)],
    }
}

fn row(kind: u8) -> Vec<u8> {
    key(kind, &h(1).as_bytes())
}

fn route() -> Route {
    let mut route = Route::new(palw_kernel_route_policy_v1(h(11), h(12)), None, Default::default());
    route.aux.insert((TABLE, row(b'R')), bytes((h(2), 10u64)));
    route.aux.insert((TABLE, row(b'D')), bytes(draw()));
    route
}

fn delta(entries: Vec<PalwDeltaEntryV2>) -> PalwStateDeltaV2 {
    PalwStateDeltaV2 { point: PalwBlockContextV2 { block: h(6), daa_score: 9, blue_score: 20, subsidy: 0 }, entries }
}

fn update(key: Vec<u8>, old: Option<Vec<u8>>, new: Option<Vec<u8>>) -> PalwDeltaEntryV2 {
    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new }
}

#[test]
fn qf1_restart_requires_the_selected_original_deadline_and_replay_seat() {
    let mut r = route();
    r.aux.insert((TABLE, row(b'A')), bytes(h(6)));
    let mut restored: Route = borsh::from_slice(&bytes(&r)).unwrap();
    let mut legacy = draw();
    legacy.selected.push(h(7));
    restored.aux.insert((TABLE, row(b'D')), bytes(&legacy));
    validate_snapshot(&restored).unwrap();
    restored.aux.insert((TABLE, public_key(G14_EXCLUDED_ACTORS, h(1))), bytes((h(8), Some(h(7)))));
    assert!(validate_snapshot(&restored).is_err());
    for bad in [
        PanelReplayDuty { selected: vec![h(7)], ..draw() },
        PanelReplayDuty { selected: vec![h(8)], ..draw() },
        PanelReplayDuty { original_block: h(9), ..draw() },
        PanelReplayDuty { deadline: 11, ..draw() },
        PanelReplayDuty { original: h(10), ..draw() },
    ] {
        restored.aux.insert((TABLE, row(b'D')), bytes(bad));
        assert!(validate_snapshot(&restored).is_err());
    }
    restored.aux.insert((TABLE, row(b'D')), bytes(draw()));
    validate_snapshot(&restored).unwrap();
    restored.aux.remove(&(TABLE, row(b'D')));
    assert!(borsh::from_slice::<Route>(&bytes(&restored)).is_err());
    restored.aux.remove(&(TABLE, row(b'A')));
    validate_snapshot(&restored).unwrap(); // pending Original, no approval
}

#[test]
fn qf1_same_daa_reorg_cannot_reuse_a_sibling_approval_or_extend_the_window() {
    use crate::{config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode};
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route());
    let mut approval = delta(vec![update(row(b'A'), None, Some(bytes(h(6))))]);
    let child = apply_delta_v2(&state, &approval, &bundle.state).unwrap();
    assert_eq!(child.qf1_original_verification_at(h(1), 9), Some(Qf1OriginalVerification::ReplayApproved));
    let parent = revert_delta_v2(&child, &approval, &bundle.state).unwrap();
    assert_eq!(parent.kernel_route, state.kernel_route);
    assert_eq!(parent.qf1_original_verification_at(h(1), 9), Some(Qf1OriginalVerification::AwaitingReplay));
    assert_eq!(parent.qf1_original_verification_at(h(1), 10), Some(Qf1OriginalVerification::Unverified));
    assert_eq!(apply_delta_v2(&parent, &approval, &bundle.state).unwrap(), child);
    approval.point.block = h(7);
    assert!(check_delta(&parent, &approval).is_err());
    assert!(check_delta(&child, &approval).is_err());
    approval.point.block = h(6);
    approval.point.daa_score = 10;
    assert!(check_delta(&parent, &approval).is_err());
    assert!(check_delta(&child, &delta(vec![update(row(b'A'), Some(bytes(h(6))), None)])).is_err());
}

#[test]
fn qf1_restore_reconciles_unresolved_verdict_rows_in_both_directions() {
    let mut r = route();
    let ruling = Qf1TerminalRuling { original: h(1), case: h(6), verdict: [12; 64], deadline: 10, refuted: false };
    let verdict = key(b'V', &ruling.verdict);
    let status = bytes(CourtStatus { pending: 1, refuted: false });
    let mut d = delta(vec![update(verdict.clone(), None, Some(bytes(&ruling)))]);
    assert!(replay(Some(&r), &d).is_err());
    d.entries.push(update(row(b'O'), None, Some(status.clone())));
    replay(Some(&r), &d).unwrap();
    r.aux.insert((TABLE, verdict.clone()), bytes(&ruling));
    assert!(validate_snapshot(&r).is_err());
    r.aux.insert((TABLE, row(b'O')), status);
    validate_snapshot(&r).unwrap();
    let late = Qf1TerminalRuling { deadline: 11, ..ruling.clone() };
    r.aux.insert((TABLE, verdict.clone()), bytes(late));
    assert!(validate_snapshot(&r).is_err());
    r.aux.remove(&(TABLE, verdict));
    assert!(validate_snapshot(&r).is_err());
    r.aux.insert((TABLE, key(b'V', &[13; 64])), bytes(&ruling));
    assert!(validate_snapshot(&r).is_err());
}

#[test]
fn qf1_material_restore_keeps_request_identity_original_due_and_legacy_compaction() {
    let mut r = route();
    let case = PanelMaterialCase { request: h(4), deadline: 12, attempt: [3; 32], root: h(7), count: 4, index: 1, pending: true };
    let k = material_key(h(1), h(5));
    let count = public_key(MATERIAL_PENDING, h(1));
    r.aux.insert((TABLE, k.clone()), bytes(&case));
    validate_snapshot(&r).unwrap(); // historical per-coordinate lookup
    r.aux.insert((TABLE, count.clone()), bytes(0u64));
    assert!(validate_snapshot(&r).is_err());
    r.aux.insert((TABLE, count.clone()), bytes(1u64));
    validate_snapshot(&r).unwrap();
    let answered = PanelMaterialCase { pending: false, ..case.clone() };
    let mut d = delta(vec![update(k.clone(), Some(bytes(&case)), Some(bytes(&answered)))]);
    assert!(replay(Some(&r), &d).is_err());
    d.entries.push(update(count, Some(bytes(1u64)), Some(bytes(0u64))));
    replay(Some(&r), &d).unwrap();
    let late = PanelMaterialCase { deadline: 13, ..answered.clone() };
    d.entries[0] = update(k, Some(bytes(case)), Some(bytes(late)));
    assert!(replay(Some(&r), &d).is_err());
    let compact = bytes((h(4), 3u64, 12u64));
    assert!(material_change(Some(&bytes(&answered)), &compact, 12).is_err());
    assert_eq!(material_change(Some(&bytes(&answered)), &compact, 13).unwrap(), 0);
}

#[test]
fn qf1_overlapping_stops_preserve_unresolved_court_on_restart() {
    use crate::palw_tb1::mad2_admission::control::{Action, Control};
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(11), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1::default();
    let mut parent = PalwChainStateV2::genesis();
    let mut r = route();
    let ruling = Qf1TerminalRuling { original: h(1), case: h(6), verdict: [9; 64], deadline: 10, refuted: false };
    r.aux.insert((TABLE, key(b'V', &ruling.verdict)), bytes(&ruling));
    r.aux.insert((TABLE, row(b'O')), bytes(CourtStatus { pending: 1, refuted: false }));
    parent.kernel_route = Some(r);
    let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
    let model = h(21);
    let artifact = h(22);
    b.write_class(
        model,
        Some(PalwClassStateV2 {
            artifact_root: artifact,
            slash_value_per_pwu: 1,
            pwu_rule: PalwPwuRuleV2::DerivedV1 { pwu_per_inference: 1 },
            status: PalwClassStatusV2::Active,
            registered_daa: 0,
            registrant_bond: None,
            fused_attention: false,
        }),
    )
    .unwrap();
    let mut previous = None;
    for (i, action) in [
        Action::Stop { cause: h(30) },
        Action::Stop { cause: h(31) },
        Action::Release { stop: h(40) },
        Action::Release { stop: h(41) },
    ]
    .into_iter()
    .enumerate()
    {
        let point = PalwBlockContextV2 { block: h(40 + i as u64), daa_score: 10, blue_score: 40 + i as u64, subsidy: 0 };
        let control = Control {
            model,
            artifact,
            policy: h(33),
            version: 1,
            parent: previous.unwrap_or(h(39)),
            predecessor: previous,
            sequence: i as u64 + 1,
            deadline: 12,
            action,
        };
        crate::palw_state_v2::common_admission::apply_safety(&mut b, &point, &control).unwrap();
        previous = Some(point.block);
        b.state.set_last_point_for_tests(Some(point));
        let mut restored = b.state.clone();
        restored.kernel_route = Some(borsh::from_slice(&bytes(b.state.kernel_route.as_ref().unwrap())).unwrap());
        assert_eq!(restored.common_model_stopped(model), i < 3);
        assert_eq!(restored.qf1_original_receipt(h(1)), Some((h(2), 10)));
        assert_eq!(restored.qf1_original_verification(h(1)), Some(Qf1OriginalVerification::Unverified));
        assert!(restored.qf1_material_required_at_tip(h(1)).unwrap());
        assert_eq!(restored.qf1_retained_original_page(None).unwrap().0, vec![(h(1), h(2))]);
    }
}

#[test]
fn qf1_intake_replay_rejects_detached_admission_and_duplicate_selected_slot() {
    let mut r = route();
    let slot = |claim: Hash64| [b"I".as_slice(), h(55).as_byte_slice(), &3u64.to_be_bytes(), claim.as_byte_slice()].concat();
    let intake = Qf1PanelOriginal { original_block: h(6), deadline: 10, registration: h(55), funding_ref: h(56) };
    let mut d = delta(vec![update(slot(h(1)), None, Some(bytes(&intake)))]);
    assert!(replay(None, &d).is_err());
    d.entries.push(update(row(b'R'), None, Some(bytes((h(6), 10u64)))));
    replay(None, &d).unwrap();
    d.entries[1] = update(row(b'R'), None, Some(bytes((h(6), 11u64))));
    assert!(replay(None, &d).is_err());
    let selected = Qf1PanelOriginal { original_block: h(2), ..intake };
    r.aux.insert((TABLE, slot(h(1))), bytes(&selected));
    validate_snapshot(&r).unwrap();
    r.aux.insert((TABLE, key(b'R', &h(57).as_bytes())), bytes((h(2), 10u64)));
    r.aux.insert((TABLE, slot(h(57))), bytes(&selected));
    assert!(validate_snapshot(&r).is_err());
}

#[test]
fn qf1_evaluation_reply_needs_live_draw_and_no_pending_verdict() {
    let mut state = PalwChainStateV2::genesis();
    state.set_last_point_for_tests(Some(delta(vec![]).point));
    let mut r = route();
    let claim = h(1);
    state.kernel_route = Some(r.clone());
    assert!(state.qf1_evaluation_reply_open(claim));
    let ruling = Qf1TerminalRuling { original: claim, case: h(6), verdict: [9; 64], deadline: 10, refuted: false };
    r.aux.insert((TABLE, key(b'V', &ruling.verdict)), bytes(&ruling));
    r.aux.insert((TABLE, row(b'O')), bytes(CourtStatus { pending: 1, refuted: false }));
    state.kernel_route = Some(borsh::from_slice(&bytes(&r)).unwrap());
    assert!(!state.qf1_evaluation_reply_open(claim));
    state.kernel_route = Some(route());
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, row(b'A')), bytes(h(6)));
    assert!(!state.qf1_evaluation_reply_open(claim));
    state.kernel_route = Some(route());
    state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, row(b'D')));
    assert!(!state.qf1_evaluation_reply_open(claim));
    state.kernel_route = Some(route());
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { daa_score: 10, ..delta(vec![]).point }));
    assert!(!state.qf1_evaluation_reply_open(claim));
}

#[test]
fn only_current_nonpaying_g14_refutation_uses_an_idle_verdict_slot() {
    let mut state = PalwChainStateV2::genesis();
    state.set_last_point_for_tests(Some(delta(vec![]).point));
    let claim = h(1);
    let mut r = route();
    let ruling = Qf1TerminalRuling { original: claim, case: h(6), verdict: [9; 64], deadline: 10, refuted: true };
    let pending = (TABLE, key(b'V', &ruling.verdict));
    r.aux.insert(pending.clone(), bytes(&ruling));
    r.aux.insert((TABLE, row(b'O')), bytes(CourtStatus { pending: 1, refuted: false }));
    let excluded = (TABLE, public_key(G14_EXCLUDED_ACTORS, claim));
    let selected = |r: &Route, daa| {
        let mut state = PalwChainStateV2::genesis();
        state.set_last_point_for_tests(Some(delta(vec![]).point));
        state.kernel_route = Some(r.clone());
        state.next_winner_verdict(daa, &mut None).unwrap()
    };
    assert_eq!(selected(&r, 9), None);
    for (owner, producer) in [(h(5), Some(h(8))), (h(8), Some(h(5)))] {
        r.aux.insert(excluded.clone(), bytes((owner, producer)));
        assert_eq!(selected(&r, 9), None);
    }
    r.aux.insert(excluded, bytes((h(7), Some(h(8)))));
    state.kernel_route = Some(r.clone());
    assert_eq!(state.qf1_evaluation_actor(claim), Some(h(5)));
    assert!(!state.qf1_evaluation_reply_open(claim));
    assert_eq!(selected(&r, 9), Some(ruling.verdict));
    assert_eq!(selected(&r, 10), None);
    r.aux.insert(pending.clone(), bytes(Qf1TerminalRuling { refuted: false, ..ruling.clone() }));
    assert_eq!(selected(&r, 9), None);
    r.aux.insert(pending, bytes(&ruling));
    r.aux.insert((TABLE, public_key(PUBLIC_ORIGINAL, claim)), bytes(h(2)));
    assert_eq!(selected(&r, 9), None);
}
