//! Exercises the core release transition with restorable Original/selected receipt fixtures.
//! The node admission suite covers authentication at ingress; the history used here is private to this test.
use super::worker_forfeiture::tests::{install_selected_gate_c_fixture, restorable_gc2_maturity_version};
use super::*;
use crate::{
    acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
    config::params::palw_t12_shipped_params,
    header::{GC2_HEADER_VERSION, Header},
    muhash::MuHashExtensions,
    palw_gc2::{
        header::{Gc2AcceptedLink, Gc2AcceptedWalkV1, PinnedGc2Header, SecurityParentFold, finalize_template},
        order::effective_acceptance_order,
        profile::Gc2Profile,
    },
    palw_native_resource_v1::NativeChainStateV1,
    palw_state_v2::{apply_delta_v2, gc2_original_receipt::tests::install_scoped_source, revert_delta_v2},
    palw_tb1::{
        publication::ExecCertificateReceipt,
        winner_clock::{Deadlines, Policy},
    },
    utxo::{
        utxo_collection::UtxoCollection,
        utxo_diff::UtxoDiff,
        utxo_view::{UtxoView, UtxoViewComposition},
    },
};
use kaspa_muhash::MuHash;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn accepted_link(profile: Gc2Profile, parent: Hash64, parent_root: Hash64, daa: u64) -> Gc2AcceptedLink {
    let order = effective_acceptance_order(profile, parent, &[parent], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))).unwrap();
    let accepted = [MergesetBlockAcceptanceData {
        block_hash: parent,
        accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(daa + 10), index_within_block: 0 }],
    }];
    let fold =
        SecurityParentFold { order: &order, parent_palw_commitment: parent_root, utxo_commitment: h(49), acceptance: &accepted };
    let mut header = Header::new_finalized(
        GC2_HEADER_VERSION,
        vec![vec![parent]].try_into().unwrap(),
        h(44),
        h(45),
        h(49),
        100 + daa,
        0x207fffff,
        daa,
        crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
        daa,
        0u64.into(),
        daa,
        h(47),
    )
    .with_palw_state_root(parent_root);
    finalize_template(profile, &mut header, &fold).unwrap();
    PinnedGc2Header::read(profile, &header, header.hash).unwrap().bind_accepted_fold(&fold).unwrap()
}
fn point(block: Hash64, daa: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block, daa_score: daa, blue_score: daa, subsidy: 0 }
}
#[test]
fn gc2_selected_descendants_release_the_actual_coinbase_and_undo_at_the_original_parent() {
    release_and_undo(None);
}

#[test]
fn first_gc2_maturity_issues_one_active_schedule_credit_and_undo_removes_it() {
    release_and_undo(Some(super::exec_credit::tests::policy(201)));
}

fn release_and_undo(schedule: Option<crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy>) {
    use crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2;
    let (mut state, claim, _, award, funding, entry, genesis) = restorable_gc2_maturity_version(true);
    let source = state.gc2_original_source(claim).unwrap().unwrap();
    let manifest = state.gc2_protocol_manifest().unwrap().unwrap();
    let profile = Gc2Profile::from_retained_original(manifest, &source.work, state.gc2_public_activation().unwrap()).unwrap();
    let mut params = palw_t12_shipped_params();
    params.isolated_gc2 = Some(profile);
    let fold_params =
        PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap().with_fp_quanta(8, 64).unwrap();
    install_selected_gate_c_fixture(&mut state, claim);
    let clock = Deadlines {
        accepted: 30,
        notice_until: 35,
        hard_until: 40,
        material_until: 90,
        liability_until: 100,
        evidence_bytes: 1000,
        source_body_bytes: 1000,
        max_position_tiles: 10,
    };
    let policy = Policy {
        from_daa: 20,
        notice: 5,
        hard: 10,
        material: 60,
        liability: 70,
        data: 1,
        reexecution: 1,
        filing: 1,
        adjudication: 1,
        inclusion: 1,
        daa_per_service_unit: 1,
        replay_units_per_daa: 1,
        network_stock_bytes: 100000,
        evidence_bytes: 1000,
        source_body_bytes: 1000,
        max_position_tiles: 10,
    };
    let close = source.work.execution_anchor;
    if schedule.is_some() {
        // Give the existing native-maturity fixture a live producer/model and
        // its original TB1 close; no certificate or positive-work gate is bypassed.
        state.classes.insert(
            award.model,
            PalwClassStateV2 {
                artifact_root: h(970),
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        state.bonds.insert(
            award.miner,
            PalwBondStateV2 {
                pubkey: vec![1; 2592],
                operator_id: h(971),
                collateral: 100,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: h(972),
                capable_classes: [award.model].into_iter().collect(),
            },
        );
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, key(b'z', award.model.as_byte_slice())), borsh::to_vec(&h(970)).unwrap());
        route.aux.insert((TABLE, [b"TB1WCLS1".as_slice(), close.as_byte_slice()].concat()), borsh::to_vec(&h(973)).unwrap());
    }
    let cert = ExecCertificateReceipt { certificate: h(901), parent: h(902), close, freeze_id: h(903).as_bytes(), seed: [4; 32] };
    let route = state.kernel_route.as_mut().unwrap();
    for (prefix, id, bytes) in [
        (b"G14CLK01".as_slice(), claim, borsh::to_vec(&clock).unwrap()),
        (b"G14LREG1".as_slice(), claim, borsh::to_vec(&(policy, source.work.registration_id)).unwrap()),
        (b"S".as_slice(), close, borsh::to_vec(&cert).unwrap()),
        (b"I".as_slice(), close, borsh::to_vec(&cert.certificate()).unwrap()),
    ] {
        route.aux.insert((TABLE, [prefix, id.as_byte_slice()].concat()), bytes);
    }
    crate::palw_state_v2::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut state, &fold_params).unwrap();
    let a = accepted_link(profile, award.block, h(910), 81);
    state.set_last_point_for_tests(Some(point(a.block(), 81)));
    let state_a = NativeChainStateV1::from_owner_reserved_v1(state.clone(), None);
    let a_root = palw_committed_state_root_v2(&state_a, &params);
    let b = accepted_link(profile, a.block(), a_root, 85);
    let one = install_scoped_source(
        state.kernel_route.as_mut().unwrap(),
        &manifest,
        a.block(),
        3,
        h(121),
        h(122),
        h(123),
        82,
        true,
        (a_root, a.effective_order()),
    );
    install_selected_gate_c_fixture(&mut state, one);
    state.set_last_point_for_tests(Some(point(b.block(), 85)));
    let state_b = NativeChainStateV1::from_owner_reserved_v1(state.clone(), None);
    let b_root = palw_committed_state_root_v2(&state_b, &params);
    let tip = accepted_link(profile, b.block(), b_root, 90);
    let two = install_scoped_source(
        state.kernel_route.as_mut().unwrap(),
        &manifest,
        b.block(),
        4,
        h(125),
        h(126),
        h(127),
        86,
        true,
        (b_root, b.effective_order()),
    );
    install_selected_gate_c_fixture(&mut state, two);
    state.set_last_point_for_tests(Some(point(tip.block(), 90)));
    let extras =
        PalwTransitionExtrasV1 { testnet_winner_contracts: schedule.is_some(), exec_schedule_policy: schedule, ..Default::default() };
    let mut builder = TransitionBuilder::new(&state, &fold_params, false, false, false, false, &extras);
    let next = point(h(950), 201);
    builder.entries.push(PalwDeltaEntryV2::LastPoint { old: state.last_point().copied(), new: Some(next) });
    builder.state.set_last_point_for_tests(Some(next));
    let mut base = UtxoCollection::default();
    base.insert(funding.outpoint, entry.clone());
    let mut visited = 0;
    let effect = maturity::advance_deferred_maturity_with_gc2(
        &mut builder,
        &state,
        tip.block(),
        next.block,
        genesis,
        DeferredMaturityBudget { max_original_depth: 30, max_progress_bytes: 6630, max_custody_bytes: 6986 },
        |_| Ok(()),
        |parent, child| Ok(parent == award.block && child == tip.block()),
        &base,
        |request| {
            let mut witness = request.begin_witness()?;
            for id in [one, two] {
                let work = state.gc2_original_source(id)?.unwrap().subject.work_key;
                let selected = request.selected_work(work)?.unwrap();
                let mut walk = Gc2AcceptedWalkV1::new(profile, tip.block());
                assert!(walk.push(tip));
                let (target, opened) = if id == one {
                    assert!(walk.push(b));
                    (a, &state_a)
                } else {
                    (b, &state_b)
                };
                let proof = walk.finish(target).unwrap();
                witness.consider(request, selected, &proof, opened, &params)?;
                visited += 1;
            }
            Ok(witness.finish(request))
        },
    )
    .unwrap()
    .expect("positive selected work released the original custody");
    assert_eq!(visited, 2);
    assert_eq!(
        builder.state.winner_exec_credit(award.work).map(|(_, owner, expiry)| (owner, expiry)),
        schedule.map(|policy| (claim, next.daa_score + policy.credit_lifetime_daa))
    );
    if schedule.is_some() {
        let route = builder.state.kernel_route.as_ref().unwrap();
        crate::palw_state_v2::exec_carrier::restore::check_snapshot(route).unwrap();
        let mut missing = route.clone();
        missing.aux.remove(&(TABLE, maturity_receipt::claim_key(maturity_receipt::MATURE, claim)));
        assert!(crate::palw_state_v2::exec_carrier::restore::check_snapshot(&missing).is_err());
        let mut substituted = route.clone();
        let raw = substituted.aux.get_mut(&(TABLE, maturity_receipt::claim_key(maturity_receipt::MATURE, claim))).unwrap();
        // The native GC2 record ends in the two selected WorkKey witnesses.
        // Replacing the second by the first cannot preserve a right on restore.
        let end = raw.len();
        let first = raw[end - 128..end - 64].to_vec();
        raw[end - 64..].copy_from_slice(&first);
        assert!(crate::palw_state_v2::exec_carrier::restore::check_snapshot(&substituted).is_err());
    }
    let custody = builder.state.moe3_deferred_custody_view(claim).unwrap().unwrap();
    let expected = match custody.phase {
        DeferredCustodyPhase::Matured => "matured",
        DeferredCustodyPhase::MarketFilled => "marketFilled",
        DeferredCustodyPhase::MarketExpiredV2 => "marketExpired",
        DeferredCustodyPhase::MarketRetainedV1 => "marketRetained",
        phase => panic!("unexpected released custody phase {phase:?}"),
    };
    assert_eq!(builder.state.moe3_gc2_award_observation(claim).unwrap().unwrap()["status"], expected);
    let before = MuHash::from_utxo(&funding.outpoint, &entry);
    let mut after = before.clone();
    let mut diff = UtxoDiff::default();
    effect.stage(&base, &mut diff, &mut after).unwrap();
    assert!((&base).compose(&diff).get(&funding.outpoint).is_none());
    assert_ne!(before.clone().finalize(), after.finalize());
    builder.state.check_moe3_maturity_utxos(genesis, |out| (&base).compose(&diff).get(&out)).unwrap();
    let delta = PalwStateDeltaV2 { point: next, entries: builder.entries.clone() };
    assert_eq!(apply_delta_v2(&state, &delta, &fold_params).unwrap(), builder.state);
    assert_eq!(revert_delta_v2(&builder.state, &delta, &fold_params).unwrap(), state);
    assert_eq!(diff.with_diff(&diff.as_reversed()).unwrap(), UtxoDiff::default());
}
