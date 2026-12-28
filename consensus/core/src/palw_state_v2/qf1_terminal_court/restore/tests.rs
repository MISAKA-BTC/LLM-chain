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
    assert!(check_delta(&parent, &approval, false).is_err());
    assert!(check_delta(&child, &approval, true).is_err());
    approval.point.block = h(6);
    approval.point.daa_score = 10;
    assert!(check_delta(&parent, &approval, false).is_err());
    assert!(check_delta(&child, &delta(vec![update(row(b'A'), Some(bytes(h(6))), None)]), true).is_err());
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

fn deferred_final() -> (PalwChainStateV2, PalwStateDeltaV2) {
    let mut r = route();
    let claim = h(1);
    let subject = h(7);
    let terms = PostFinalTerms { last_final_daa: 9, notice_width_daa: 1, miner_liability_sompi: 20, panel_liability_sompi: 15 };
    let receipt = PublicFinalReceipt {
        claim,
        approval: h(8),
        actor: h(5),
        duty: draw().duty,
        miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(20), 0)),
        payout: h(21),
        final_daa: 9,
    };
    r.aux.insert((TABLE, row(b'A')), bytes(receipt.approval));
    r.aux.insert((TABLE, row(b'b')), bytes(receipt.miner));
    r.aux.insert((TABLE, public_key(PUBLIC_ORIGINAL, claim)), bytes(h(2)));
    let policy = crate::palw_tb1::winner_clock::Policy {
        from_daa: 1,
        notice: 5,
        hard: 11,
        material: 12,
        liability: 12,
        data: 1,
        reexecution: 1,
        filing: 1,
        adjudication: 1,
        inclusion: 1,
        daa_per_service_unit: 1,
        replay_units_per_daa: 1,
        network_stock_bytes: 1000,
        evidence_bytes: 100,
        source_body_bytes: 100,
        max_position_tiles: 1,
    };
    let clock = Deadlines {
        accepted: 5,
        notice_until: 10,
        hard_until: 16,
        material_until: 17,
        liability_until: 17,
        evidence_bytes: 100,
        source_body_bytes: 100,
        max_position_tiles: 1,
    };
    r.aux.insert((TABLE, public_key(CLOCKS, claim)), bytes(clock));
    r.aux.insert((TABLE, public_key(LOCAL_SIGNED_REGISTRATION, claim)), bytes((policy, h(22))));
    r.aux.insert((TABLE, public_key(POST_FINAL_CONTRACT, claim)), bytes((terms, h(22))));
    r.aux.insert((TABLE, public_key(DEFERRED_AWARD_CONTRACT, claim)), bytes((h(23), 11u64, 1u64)));
    let mut parent = PalwChainStateV2::genesis();
    parent.kernel_route = Some(r);
    let add = |k, raw| update(k, None, Some(raw));
    let anchor: G14Anchor = (claim, subject, h(6), 9, 20);
    (
        parent,
        delta(vec![
            add(public_key(POST_FINAL_SUBJECT, claim), bytes(subject)),
            add(g14_anchor_key(1), bytes(anchor)),
            add(public_key(G14_CLAIM_ANCHOR, claim), bytes(1u64)),
            add(public_key(PUBLIC_FINAL, subject), bytes(receipt)),
            add(attempt_key(&[9; 32]), bytes(subject)),
            add(key(b'W', h(24).as_byte_slice()), bytes((subject, 1u64))),
        ]),
    )
}

#[test]
fn g14_anchor_replay_requires_the_atomic_selected_final_in_both_directions() {
    use crate::{config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode};
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let (parent, mut d) = deferred_final();
    let child = apply_delta_v2(&parent, &d, &bundle.state).unwrap();
    validate_snapshot(child.kernel_route.as_ref().unwrap()).unwrap();
    let restored = revert_delta_v2(&child, &d, &bundle.state).unwrap();
    assert_eq!(restored.kernel_route, parent.kernel_route);
    assert_eq!(apply_delta_v2(&restored, &d, &bundle.state).unwrap(), child);
    for i in 0..d.entries.len() {
        let entry = d.entries.remove(i);
        assert!(apply_delta_v2(&parent, &d, &bundle.state).is_err());
        assert!(revert_delta_v2(&child, &d, &bundle.state).is_err());
        d.entries.insert(i, entry);
    }
    d.point.block = h(100);
    assert!(check_delta(&parent, &d, false).is_err());
    assert!(check_delta(&child, &d, true).is_err());
}

#[test]
fn g14_anchor_replay_rejects_gaps_non_tip_undo_and_cross_claim_ownership() {
    let (mut parent, mut d) = deferred_final();
    d.entries[1] = update(g14_anchor_key(2), None, Some(bytes((h(1), h(7), h(6), 9u64, 20u64))));
    d.entries[2] = update(public_key(G14_CLAIM_ANCHOR, h(1)), None, Some(bytes(2u64)));
    assert!(check_delta(&parent, &d, false).is_err());
    let rows = &mut parent.kernel_route.as_mut().unwrap().aux;
    let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &d.entries[3] else { panic!() };
    let mut receipt: PublicFinalReceipt = borsh::from_slice(raw).unwrap();
    receipt.claim = h(30);
    rows.insert((TABLE, public_key(POST_FINAL_SUBJECT, h(30))), bytes(h(31)));
    rows.insert((TABLE, public_key(PUBLIC_FINAL, h(31))), bytes(receipt));
    rows.insert((TABLE, public_key(G14_CLAIM_ANCHOR, h(30))), bytes(1u64));
    rows.insert((TABLE, public_key(DEFERRED_AWARD_CONTRACT, h(30))), bytes((h(23), 11u64, 1u64)));
    let prior = |blue: u64| bytes((h(30), h(31), h(32), 9u64, blue));
    parent.kernel_route.as_mut().unwrap().aux.insert((TABLE, g14_anchor_key(1)), prior(20));
    assert!(check_delta(&parent, &d, false).is_err());
    parent.kernel_route.as_mut().unwrap().aux.insert((TABLE, g14_anchor_key(1)), prior(19));
    check_delta(&parent, &d, false).unwrap(); // same DAA, strictly later selected block
    parent.kernel_route.as_mut().unwrap().aux.insert((TABLE, g14_anchor_key(3)), prior(21));
    assert!(check_delta(&parent, &d, true).is_err());
    parent.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, g14_anchor_key(3)));
    d.entries[4] = update(attempt_key(&[9; 32]), None, Some(bytes(h(31))));
    assert!(check_delta(&parent, &d, false).is_err());
}

#[test]
fn g14_restart_checks_retained_approval_work_attempt_and_lost_marker() {
    let (parent, d) = deferred_final();
    let mut r = parent.kernel_route.unwrap();
    for entry in d.entries {
        let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(value), .. } = entry else { panic!() };
        r.aux.insert((TABLE, key), value);
    }
    validate_snapshot(&r).unwrap();
    for k in [row(b'A'), row(b'b'), public_key(POST_FINAL_SUBJECT, h(1)), key(b'W', h(24).as_byte_slice()), attempt_key(&[9; 32])] {
        let raw = r.aux.remove(&(TABLE, k.clone())).unwrap();
        assert!(validate_snapshot(&r).is_err());
        r.aux.insert((TABLE, k), raw);
    }
    r.aux.insert((TABLE, row(b'A')), bytes(h(31)));
    assert!(validate_snapshot(&r).is_err());
    r.aux.insert((TABLE, row(b'A')), bytes(h(8)));
    r.aux.insert((TABLE, key(b'W', h(25).as_byte_slice())), bytes((h(7), 1u64)));
    assert!(validate_snapshot(&r).is_err());
}

#[test]
fn g14_replay_keeps_pre_deferred_contract_and_distinguishes_tb1_recovery() {
    let (mut parent, mut d) = deferred_final();
    d.entries.drain(1..3);
    assert!(check_delta(&parent, &d, false).is_err());
    parent.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, public_key(DEFERRED_AWARD_CONTRACT, h(1))));
    check_delta(&parent, &d, false).unwrap();
    let mut journal = anchors::Journal::default();
    journal.record(TB1_RECOVERY_KEY, None, Some(&[0; 128])).unwrap();
    journal.check(&PalwChainStateV2::genesis(), &d.point, false).unwrap();
}

#[test]
fn g14_final_replay_restores_the_signed_notice_without_changing_other_deadlines() {
    let (mut parent, mut d) = deferred_final();
    let claim = h(1);
    let r = parent.kernel_route.as_mut().unwrap();
    let k = public_key(CLOCKS, claim);
    let after: Deadlines = r.aux_row(TABLE, &k).unwrap();
    let before = Deadlines { notice_until: 11, ..after };
    let policy_key = public_key(LOCAL_SIGNED_REGISTRATION, claim);
    let (mut policy, registration): (crate::palw_tb1::winner_clock::Policy, Hash64) = r.aux_row(TABLE, &policy_key).unwrap();
    policy.notice = 6;
    r.aux.insert((TABLE, policy_key), bytes((policy, registration)));
    r.aux.insert((TABLE, k.clone()), bytes(before));
    assert!(check_delta(&parent, &d, false).is_err());
    d.entries.push(update(k.clone(), Some(bytes(before)), Some(bytes(after))));
    check_delta(&parent, &d, false).unwrap();
    for changed in [Deadlines { hard_until: 15, ..after }, Deadlines { notice_until: 9, ..after }] {
        *d.entries.last_mut().unwrap() = update(k.clone(), Some(bytes(before)), Some(bytes(changed)));
        assert!(check_delta(&parent, &d, false).is_err());
    }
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

#[test]
fn qf1_replay_preserves_the_first_adverse_filing_and_exact_verdict() {
    let ruling = Qf1TerminalRuling { original: h(1), case: h(5), verdict: [14; 64], deadline: 10, refuted: true };
    let filing = Qf1FilingSource { transaction: h(7), funding: None };
    let receipt = Qf1RefutationReceipt { case: h(5), decision: h(6), verdict_marker: ruling.verdict, filing };
    let pending = bytes(CourtStatus { pending: 1, refuted: false });
    let decided = bytes(CourtStatus { pending: 0, refuted: true });
    let attachment = |tag| key(tag, &ruling.verdict);
    let source = bytes(filing);
    let relation = bytes(Qf1TerminalRelation::Stop.code());
    let mut parent = route();
    for (tag, value) in [(b'K', source.clone()), (b'X', relation.clone()), (b'V', bytes(&ruling))] {
        parent.aux.insert((TABLE, attachment(tag)), value);
    }
    parent.aux.insert((TABLE, row(b'O')), pending.clone());
    validate_snapshot(&parent).unwrap();
    let mut child = route();
    child.aux.insert((TABLE, row(b'O')), decided.clone());
    child.aux.insert((TABLE, row(b'F')), bytes(receipt));
    validate_snapshot(&child).unwrap();
    let resolution = |result| {
        delta(vec![
            update(row(b'F'), None, Some(bytes(result))),
            update(attachment(b'K'), Some(source.clone()), None),
            update(attachment(b'V'), Some(bytes(&ruling)), None),
            update(attachment(b'X'), Some(relation.clone()), None),
            update(row(b'O'), Some(pending.clone()), Some(decided.clone())),
        ])
    };
    for selected in [&parent, &child] {
        replay(Some(selected), &resolution(receipt)).unwrap();
        for altered in [
            Qf1RefutationReceipt { case: h(8), ..receipt },
            Qf1RefutationReceipt { verdict_marker: [15; 64], ..receipt },
            Qf1RefutationReceipt { filing: Qf1FilingSource { transaction: h(8), ..filing }, ..receipt },
        ] {
            assert!(replay(Some(selected), &resolution(altered)).is_err());
        }
        let mut missing = resolution(receipt);
        missing.entries.remove(0);
        assert!(replay(Some(selected), &missing).is_err());
    }
    let mut lost = resolution(receipt);
    lost.entries.remove(3);
    assert!(replay(Some(&parent), &lost).is_err());
    let mut invalid = parent.clone();
    invalid.aux.insert((TABLE, attachment(b'X')), vec![255]);
    assert!(validate_snapshot(&invalid).is_err());
    invalid = parent.clone();
    invalid.aux.insert((TABLE, attachment(b'V')), bytes(Qf1TerminalRuling { refuted: false, ..ruling.clone() }));
    assert!(validate_snapshot(&invalid).is_err());
    child.aux.insert((TABLE, attachment(b'K')), source.clone());
    assert!(validate_snapshot(&child).is_err());
    child.aux.remove(&(TABLE, attachment(b'K')));
    child.aux.insert((TABLE, row(b'F')), vec![1]);
    assert!(validate_snapshot(&child).is_err());
    // Historical cases without an authenticated filing keep their own result.
    parent.aux.remove(&(TABLE, attachment(b'K')));
    let mut legacy = resolution(receipt);
    legacy.entries.drain(..2);
    replay(Some(&parent), &legacy).unwrap();
}

#[test]
fn qf1_immediate_refutation_requires_a_paid_source_and_current_decision() {
    let (state, _) = deferred_final();
    let funding = Some((crate::tx::TransactionOutpoint::new(h(22), 1), h(23)));
    let filing = Qf1FilingSource { transaction: h(24), funding };
    let receipt = Qf1RefutationReceipt { case: h(6), decision: h(6), verdict_marker: [1; 64], filing };
    let record = |receipt| {
        delta(vec![
            update(row(b'F'), None, Some(bytes(receipt))),
            update(row(b'O'), None, Some(bytes(CourtStatus { pending: 0, refuted: true }))),
        ])
    };
    replay(state.kernel_route.as_ref(), &record(receipt)).unwrap();
    for wrong in [
        Qf1RefutationReceipt { case: h(4), ..receipt },
        Qf1RefutationReceipt { decision: h(4), ..receipt },
        Qf1RefutationReceipt { filing: Qf1FilingSource { funding: None, ..filing }, ..receipt },
    ] {
        assert!(replay(state.kernel_route.as_ref(), &record(wrong)).is_err());
    }
    assert!(replay(Some(&route()), &record(receipt)).is_err());
}
