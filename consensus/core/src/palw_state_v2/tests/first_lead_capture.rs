//! Offline Testnet12 parent replay. No public block, transaction or award is produced.
use super::*;
use crate::{
    config::params::{
        palw_t12_shipped_params, OverrideParams, Params, PALW_T12_GENESIS_BLOCK_SUBSIDY_SOMPI, PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI,
    },
    palw_bond_budget_v1::{
        first_lead, PalwBudgetAskV1, PalwBudgetOriginV1, PalwBudgetWriteV1, PalwHoldModeV1, PALW_BUDGET_BLOCK_UNIT_V1,
    },
    palw_mode_v2::PalwConsensusMode,
    palw_native_resource_v1::NativeRetainedV1,
};
use sha2::{Digest, Sha256};

fn profile(key: &str) -> Params {
    let bytes = std::fs::read(std::env::var(key).unwrap()).unwrap();
    palw_t12_shipped_params().override_params(serde_json::from_slice::<OverrideParams>(&bytes).unwrap()).unwrap()
}

fn restore(p: &Params, bytes: &[u8], root: Hash64) -> PalwChainStateV2 {
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
    let car: PalwStateCarriageV2 = borsh::from_slice(bytes).unwrap();
    let point = car.last_point.unwrap();
    let state = NativeRetainedV1::retain_existing_v1(car)
        .unwrap()
        .try_restore_checked_v1(
            point.block,
            &bundle.state,
            Some(root),
            p.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score)),
            p.palw_canonical_work_daa(),
            |s| s.check_gc2_configured_state(p).map_err(|e| PalwStateV2Error::CarriageInconsistent(e.to_string())),
        )
        .unwrap()
        .into_unreserved_legacy_v1()
        .unwrap();
    assert_eq!(state.state_root(), root);
    assert!(borsh::to_vec(&PalwStateCarriageV2::from_state(&state)).unwrap() == bytes);
    state
}

fn selected_parent_fixture() -> (Vec<u8>, Hash64, Hash64) {
    let bytes = std::fs::read(std::env::var("T12_FIRST_PARENT").unwrap()).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), "6a3319de242aa7ff7722cd6a7d21e32e9f913235d6a572bebcf8c726d5632148");
    let root: Hash64 = "258fbd35c4cb2af10ea03b2e998fb16542c7de6790bcb0ae4903f70d4dae136c97d2b05e163ffbf7bff4a130841a781cdd964ba5b62f7b5a5532fccec3a29128".parse().unwrap();
    let model: Hash64 = "f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370".parse().unwrap();
    (bytes, root, model)
}

#[test]
#[ignore = "requires pinned DAA 33240 parent and the corresponding two profiles"]
fn first_lead_t12_selected_parent_budget_fold() {
    use super::super::palw_bond_budget_fold_v1::tick_bond_budget_v1;
    let (bytes, root, model) = selected_parent_fixture();
    let prior = profile("T12_PRIOR_PROFILE");
    let next = profile("T12_FIRST_PROFILE");
    let parent = restore(&next, &bytes, root);
    assert!(restore(&prior, &bytes, root) == parent);
    assert_eq!(parent.last_point().unwrap().daa_score, 33240);
    let PalwConsensusMode::ConsensusV2(bundle) = &next.palw_consensus_mode else { panic!() };
    let params = &bundle.state;
    let mirror = params.bond_budget().unwrap();
    let fence = next.palw_first_lead_t12.unwrap();
    let book = parent.bond_budget().unwrap();
    let (&bond, row) = book.assignments.iter().find(|(_, r)| r.pending.iter().flatten().any(|(m, _)| *m == model)).unwrap();
    assert_eq!(row.pending.as_deref(), Some(&[(model, 20_165_333_013)][..]));
    assert_eq!(first_lead::t12::migration(&parent, book, mirror, 21, fence).unwrap().get(&model), Some(&0));

    // Only advance the budget clock. This is not a prediction of intervening blocks.
    let at = first_lead::t12::FROM;
    let point = PalwBlockContextV2 {
        subsidy: PALW_T12_GENESIS_BLOCK_SUBSIDY_SOMPI,
        ..ctx(33520, at, parent.last_point().unwrap().blue_score + 1)
    };
    let mut extras = PalwTransitionExtrasV1::default();
    extras.private_common_admission = next.palw_common_admission_active_at(at);
    extras.current_protocol_cut = next.palw_current_protocol_cut();
    extras.escrow_carve = if next.palw_dns_retired_at(at) {
        Some(crate::palw_reward_v2::PalwRewardParamsV2::new(920).unwrap())
    } else {
        crate::config::params::palw_overlay_escrow_carve_at_v1(next.palw_overlay_carve_fence(), at, at)
    };
    let price = params.worker_carve_at(point.subsidy, extras.escrow_carve);
    assert_eq!(price, PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI);
    let mut b = TransitionBuilder::new(&parent, params, false, false, true, false, &extras);
    tick_bond_budget_v1(&mut b, &point).unwrap();
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point, new: Some(point) });
    b.state.last_point = Some(point);
    let delta = PalwStateDeltaV2 { point, entries: b.entries };
    let child = b.state;
    let rolled = restore(&next, &borsh::to_vec(&PalwStateCarriageV2::from_state(&child)).unwrap(), child.state_root());
    let back = revert_delta_v2(&rolled, &delta, params).unwrap();
    assert_eq!(back.state_root(), root);
    assert!(back == parent);
    assert!(apply_delta_v2(&back, &delta, params).unwrap() == rolled);
    let mut budget = rolled.bond_budget().unwrap().clone();
    let first = first_lead::selected_plan(params, &rolled, &budget, at, model).unwrap().unwrap();
    assert!(first.usable(&budget, at));
    let view = |s: &PalwChainStateV2| {
        crate::palw_user_status_v1::palw_model_allocation_with_network_v1(s, params, Some(&model), at, Some(&next)).unwrap()
    };
    let quoted = view(&rolled);
    assert_eq!(quoted["firstLeadPool"]["ordinaryAccruedSompi"], 0);
    assert_eq!(quoted["models"][0]["firstLead"]["usable"], true);
    let units = PALW_BUDGET_BLOCK_UNIT_V1;
    assert!(budget.model_blocks_available_v1(&model, at) < units);
    let ask = PalwBudgetAskV1 { block_units: units, reward_sompi: price, liability_sompi: u128::from(price), ..Default::default() };
    let origin = PalwBudgetOriginV1::Attempt;
    let builder = TransitionBuilder::new(&rolled, params, false, false, true, false, &extras);
    builder.plan_bond_budget_v1(&point, bond, Some(model), ask, origin, units).unwrap().unwrap();
    // Exercise the exact reservation writer independently of creating a signed claim.
    let mode = PalwHoldModeV1::for_origin(origin);
    let capital = rolled.bond(&bond).unwrap().collateral;
    let mut journal = Vec::new();
    first.transfer(&mut budget, &mirror.policy, capital, h64(9001), bond, at, ask, mode, &mut journal).unwrap();
    assert_eq!(budget.models[&model].reserved_sompi, 0);
    assert_eq!(first.decision(&budget), Some("assigned"));
    assert!(!first.matches(&budget, at, ask));
    let debit = budget.claim_row(&h64(9001)).unwrap();
    assert_eq!(debit.model, Some((model, u64::MAX)));
    let mut reduced = debit.reserved;
    reduced.reward_sompi -= 1;
    let mut shrink = budget.clone();
    shrink.models.get_mut(&model).unwrap().reserved_sompi = 7;
    shrink.shrink_same_block(&h64(9001), reduced, at, &mut vec![]).unwrap();
    assert_eq!(shrink.models[&model].reserved_sompi, 7);
    let accepted = budget.clone();
    let count = journal.len();
    assert!(first.transfer(&mut budget, &mirror.policy, capital, h64(9002), bond, at, ask, mode, &mut journal).is_err());
    assert!(count == journal.len() && budget == accepted);
    for undo in [true, false] {
        for i in 0..count {
            let PalwBudgetWriteV1::Row { table, key, old, new } = &journal[if undo { count - i - 1 } else { i }] else { panic!() };
            budget.apply_row(*table, key, old, new, undo).unwrap();
        }
        assert!(&budget == if undo { rolled.bond_budget().unwrap() } else { &accepted });
    }
    let mut second = TransitionBuilder::new(&rolled, params, false, false, true, false, &extras);
    second.state.bond_budget = Some(budget);
    assert!(matches!(
        second.plan_bond_budget_v1(&point, bond, Some(model), ask, origin, units),
        Err(PalwStateV2Error::BondBudgetExhausted {bond: rejected, why})
            if rejected == bond && why == crate::palw_bond_budget_v1::PalwBudgetRefusalV1::ModelBlockOpportunity.to_string()
    ));
    let used = view(&second.state);
    assert_eq!(used["models"][0]["firstLead"]["usable"], false);
    assert_eq!(used["models"][0]["firstLead"]["decision"], "assigned");
    // Hold assignment and verifier inputs fixed, not the moving average.
    // This checks ordinary admission, not future rewards or service availability.
    let policy = mirror.allocation_at(at).unwrap();
    let verifier = rolled.bond_budget_verifier_capital_v1();
    let capital_of =
        |k: &PalwBondKeyV2| rolled.bond(k).map_or((0, false), |b| (b.collateral, matches!(b.status, PalwBondStatusV2::Active)));
    let mut ready = None;
    for daa in at + 1..at + 720 * 8 {
        let budget = second.state.bond_budget.as_mut().unwrap();
        let index = mirror.allocation_epoch_at(daa).unwrap();
        if budget.header.allocation.unwrap().index != index {
            let authorized = |m| rolled.model_mining_authorized_at_cut(m, daa, next.palw_current_protocol_cut());
            budget.roll_epoch_v3(
                policy,
                index,
                daa,
                capital_of,
                &verifier,
                |m, value| if authorized(*m) { value } else { 0 },
                &mut vec![],
            );
            let rule = first_lead::approved_rule(params, &rolled, budget, daa, None).unwrap().unwrap();
            rule.apply(budget, mirror, daa, authorized, &mut vec![]).unwrap();
            let plan = first_lead::selected_plan(params, &rolled, budget, daa, model).unwrap().unwrap();
            assert_eq!(plan.first_id, first.first_id);
            assert_eq!(plan.decision(budget), Some("assigned"));
            assert!(!plan.usable(budget, daa));
        }
        budget.accrue(price, &mut vec![]);
        if daa == at + 506 || (daa - at) % 720 == 719 {
            eprintln!(
                "DAA {daa} epoch {index} weight {} sum {} units {}",
                budget.models[&model].weight,
                budget.header.allocation.unwrap().sum_a,
                budget.model_blocks_available_v1(&model, daa)
            );
        }
        let room = budget.model_blocks_available_v1(&model, daa);
        let available = budget.model_available(&model);
        let later = PalwBlockContextV2 { daa_score: daa, ..point };
        let check = second.plan_bond_budget_v1(&later, bond, Some(model), ask, origin, units);
        if room < units {
            assert!(matches!(check,Err(PalwStateV2Error::BondBudgetExhausted {bond: rejected, why})
                if rejected == bond && why == crate::palw_bond_budget_v1::PalwBudgetRefusalV1::ModelBlockOpportunity.to_string()));
        } else {
            let plan = check.unwrap().unwrap();
            assert_eq!(plan.reservation().reward_sompi, price.min(available));
            ready = Some(daa);
            break;
        }
    }
    eprintln!("selected parent: first Lead at {at}, ordinary block threshold with fixed capital inputs {ready:?}");
    assert!(ready.is_some_and(|daa| daa >= at + 720));
}

#[test]
#[ignore = "requires pinned DAA 33240 parent and old public profile"]
fn first_lead_t12_selected_parent_ordinary_only() {
    // The saved observations at 33,229 and 33,278 differ by 98 carves
    // over 49 DAA. Keep the one-carve baseline and compare that cadence.
    let slow = ordinary_capacity(1);
    let recent = ordinary_capacity(2);
    assert_eq!(slow.0, recent.0, "subsidies must not change block opportunities");
    assert_eq!(slow.0, 34_948);
    if let Some(daa) = slow.1 {
        assert!(recent.1.is_some_and(|faster| faster <= daa));
    }
}

fn ordinary_capacity(carves_per_daa: u64) -> (u64, Option<u64>) {
    let (bytes, root, model) = selected_parent_fixture();
    let prior = profile("T12_PRIOR_PROFILE");
    assert!(prior.palw_first_lead_t12.is_none());
    let parent = restore(&prior, &bytes, root);
    let parent_point = parent.last_point().unwrap();
    assert_eq!(parent_point.daa_score, 33_240);
    let PalwConsensusMode::ConsensusV2(bundle) = &prior.palw_consensus_mode else { panic!() };
    let params = &bundle.state;
    assert!(params.first_lead_testnet12.is_none());
    let mirror = params.bond_budget().unwrap();
    let book = parent.bond_budget().unwrap();
    let (&bond, row) = book.assignments.iter().find(|(_, r)| r.pending.iter().flatten().any(|(m, _)| *m == model)).unwrap();
    assert_eq!(row.pending.as_deref(), Some(&[(model, 20_165_333_013)][..]));

    // Freeze the parent bond and verifier capital inputs used by the role budget roll.
    // Advance the average on each epoch boundary with the given reference carves per DAA.
    // This projects admission capacity only. Real inference, selected blocks, and
    // live role service and capital changes require separate observation.
    let verifier = parent.bond_budget_verifier_capital_v1();
    let capital_of =
        |k: &PalwBondKeyV2| parent.bond(k).map_or((0, false), |b| (b.collateral, matches!(b.status, PalwBondStatusV2::Active)));
    let cut = prior.palw_current_protocol_cut();
    let units = PALW_BUDGET_BLOCK_UNIT_V1;
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, current_protocol_cut: cut, ..Default::default() };
    let mut builder = TransitionBuilder::new(&parent, params, false, false, true, false, &extras);
    let boundary = first_lead::t12::FROM;
    let post_final = prior.palw_post_final_policy_at(boundary).unwrap();
    let rate = u128::from(crate::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(&mirror.policy, 1_000));
    assert_eq!(rate, 250);
    let liability_floor = u128::from(post_final.miner_liability_sompi);
    // Invert the EXEC quote rule ceil(reward * 1,000 / rate) >= liability_floor.
    let minimum_reward = u64::try_from((liability_floor - 1) * rate / 1_000 + 1).unwrap();
    let quote_liability = |reward: u64| (u128::from(reward) * 1_000).div_ceil(rate);
    assert_eq!(minimum_reward, 444_562_014_000);
    assert_eq!(minimum_reward, post_final.max_reward_sompi);
    assert!(quote_liability(minimum_reward - 1) < liability_floor);
    assert!(quote_liability(minimum_reward) >= liability_floor);
    assert!(quote_liability(PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI) < liability_floor);
    let mut exec_reward_room = None;
    let mut peak_reward_room = 0;
    let mut block_daa = None;
    let mut model_full_reward_daa = None;
    let mut first_paid = None;
    let mut first_full = None;
    for daa in parent_point.daa_score + 1..boundary + 720 * 8 {
        assert!(prior.palw_common_admission_active_at(daa));
        let authorized = |m| parent.model_mining_authorized_at_cut(m, daa, cut);
        let policy = mirror.allocation_at(daa).unwrap();
        assert!(policy.average.is_some_and(|average| average.verifier_capital && average.block_opportunity));
        let epoch = mirror.allocation_epoch_at(daa).unwrap();
        let carve = if prior.palw_dns_retired_at(daa) {
            Some(crate::palw_reward_v2::PalwRewardParamsV2::new(920).unwrap())
        } else {
            crate::config::params::palw_overlay_escrow_carve_at_v1(prior.palw_overlay_carve_fence(), daa, daa)
        };
        let price = params.worker_carve_at(PALW_T12_GENESIS_BLOCK_SUBSIDY_SOMPI, carve);
        assert_eq!(price, PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI);
        let budget = builder.state.bond_budget.as_mut().unwrap();
        if budget.header.allocation.unwrap().index < epoch {
            budget.roll_epoch_v3(
                policy,
                epoch,
                daa,
                capital_of,
                &verifier,
                |m, value| if authorized(*m) { value } else { 0 },
                &mut vec![],
            );
        }
        for _ in 0..carves_per_daa {
            budget.accrue(price, &mut vec![]);
        }
        let room = budget.model_blocks_available_v1(&model, daa);
        let available = budget.model_available(&model);
        assert!(first_lead::selected_plan(params, &parent, budget, daa, model).unwrap().is_none());
        if daa == boundary {
            assert_eq!(epoch, 21);
            assert!(authorized(model));
            assert_eq!(budget.assignments[&bond].effective.as_slice(), &[(model, 20_165_333_013)]);
            assert_eq!(budget.model_block_room_v1(policy, &model, daa), Some(room));
            assert!(room < units);
        }
        if daa < boundary || !authorized(model) {
            continue;
        }
        assert_eq!(prior.palw_post_final_policy_at(daa), Some(post_final));
        peak_reward_room = peak_reward_room.max(available);
        // EXEC reserves zero block units. This measures only the model reward
        // axis, without asserting any signed quote, bond, or window is eligible.
        if available >= minimum_reward {
            exec_reward_room.get_or_insert((daa, available));
        }
        if first_full.is_some() && exec_reward_room.is_some() {
            break;
        }
        if available >= price {
            model_full_reward_daa.get_or_insert(daa);
        }
        if first_full.is_some() || room < units {
            continue;
        }
        block_daa.get_or_insert(daa);
        let point = PalwBlockContextV2 {
            subsidy: PALW_T12_GENESIS_BLOCK_SUBSIDY_SOMPI,
            ..ctx(daa, daa, parent_point.blue_score + daa - parent_point.daa_score)
        };
        let ask =
            PalwBudgetAskV1 { block_units: units, reward_sompi: price, liability_sompi: u128::from(price), ..Default::default() };
        let plan = builder.plan_bond_budget_v1(&point, bond, Some(model), ask, PalwBudgetOriginV1::Attempt, units).unwrap().unwrap();
        let reserved = plan.reservation().reward_sompi;
        assert_eq!(reserved, price.min(available));
        if reserved > 0 {
            first_paid.get_or_insert((daa, reserved));
        }
        if reserved == price {
            first_full = Some(daa);
            if exec_reward_room.is_some() {
                break;
            }
        }
    }
    eprintln!(
        "{carves_per_daa} carves per DAA, DAA {boundary} crossed under old profile, fixed parent capital: ordinary block {block_daa:?},          model full reward {model_full_reward_daa:?}, first paid ordinary (DAA, sompi) {first_paid:?},          first full reward ordinary {first_full:?}"
    );
    eprintln!(
        "ordinary EXEC model reward threshold {minimum_reward} sompi, first projected (DAA, room) {exec_reward_room:?}, peak sampled room {peak_reward_room} sompi"
    );
    let (exec_daa, _) = exec_reward_room.expect("ordinary EXEC model reward capacity within the replay horizon");
    assert!(exec_daa >= model_full_reward_daa.unwrap());
    let (paid_daa, _) = first_paid.expect("ordinary paid capacity within the replay horizon");
    assert!(paid_daa > boundary);
    assert!(block_daa.unwrap() <= paid_daa);
    let full_daa = first_full.expect("ordinary full reward capacity within the replay horizon");
    assert!(full_daa >= paid_daa && full_daa >= model_full_reward_daa.unwrap());
    (block_daa.unwrap(), exec_reward_room.map(|(daa, _)| daa))
}

#[test]
#[ignore = "requires pinned DAA 33240 parent and four-peer opening census"]
fn first_exec_t12_selected_parent_roll_before_fence() {
    use crate::palw_bond_budget_v1::{first_exec, first_lead::ExecHistory};
    use super::super::palw_bond_budget_fold_v1::tick_bond_budget_v1;
    let (bytes, root, model) = selected_parent_fixture();
    let prior = profile("T12_PRIOR_PROFILE");
    let parent = restore(&prior, &bytes, root);
    let mut f = profile("T12_FIRST_PROFILE").palw_first_lead_t12.unwrap();
    let cut = prior.palw_current_protocol_cut();
    // The frozen ledger supplies the real budget and voting inputs. The
    // following synthetic empty interval is not a public non-use certificate.
    let mut cohort = vec![];
    for id in parent.class_ids() {
        let Some((block, vote)) = parent.effective_admission_receipt_at_cut(id, 33520, cut) else { continue };
        let Some(rank) = f.openings.iter().position(|v| v.is_some_and(|(_, k)| k == block)) else { continue };
        if vote.yes && vote.proposal.generation == 1 && parent.moe3_market(id).is_some() && !parent.moe3_legacy_market_pending(id) {
            cohort.push((rank as u64, id));
        }
    }
    cohort.sort_unstable();
    let mask = 1u8 << cohort.iter().position(|x| x.1 == model).unwrap();
    let block = h64(33520);
    f.activation_daa = 33620;
    f.exec_history = Some(ExecHistory {
        through_daa: 33520, selected_block: block, unused_mask: mask,
        census: first_exec::census_digest(block, 33520, &cohort, mask),
    });
    let mut config: OverrideParams = serde_json::from_slice(&std::fs::read(std::env::var("T12_PRIOR_PROFILE").unwrap()).unwrap()).unwrap();
    config.palw_first_lead_t12 = Some(f);
    let next = palw_t12_shipped_params().override_params(config).unwrap();
    assert_eq!(next.consensus_params_id_at_role_cut(33619), prior.consensus_params_id());
    assert_ne!(next.consensus_params_id(), prior.consensus_params_id());
    let PalwConsensusMode::ConsensusV2(bundle) = &next.palw_consensus_mode else { panic!() };
    let params = &bundle.state;
    let extras = PalwTransitionExtrasV1 {
        private_common_admission: true, current_protocol_cut: cut,
        escrow_carve: Some(crate::palw_reward_v2::PalwRewardParamsV2::new(920).unwrap()), ..Default::default()
    };
    let mut state = parent;
    let price = next.palw_post_final_policy_at(33620).unwrap().max_reward_sompi;
    for daa in [33520, 33620, 33621] {
        let point = PalwBlockContextV2 {
            block: h64(daa), subsidy: PALW_T12_GENESIS_BLOCK_SUBSIDY_SOMPI,
            ..ctx(daa, daa, state.last_point().unwrap().blue_score + 1)
        };
        let mut b = TransitionBuilder::new(&state, params, false, false, true, false, &extras);
        tick_bond_budget_v1(&mut b, &point).unwrap();
        // Include the normal block's cohort bookkeeping before committing the
        // point. No synthetic Claim or service receipt is added on this edge.
        super::super::palw_claim_local_execution_cohort_census_v15::observe_fold_v15(&mut b, &state, &point).unwrap();
        b.entries.push(PalwDeltaEntryV2::LastPoint { old: state.last_point, new: Some(point) });
        b.state.last_point = Some(point);
        super::super::palw_claim_local_execution_cohort_census_v15::finish_compact_observations_v15(&mut b);
        let delta = PalwStateDeltaV2 { point, entries: b.entries };
        let child = b.state;
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&child)).unwrap();
        let restored = restore(&next, &bytes, child.state_root());
        assert!(f.exec_checkpoint_matches(daa, restored.bond_budget()), "checkpoint at {daa}");
        assert!(restored.bond_budget() == child.bond_budget(), "restored budget at {daa}");
        let back = revert_delta_v2(&restored, &delta, params).unwrap();
        assert!(back == state, "undo at {daa}");
        let redo = apply_delta_v2(&back, &delta, params).unwrap();
        assert_eq!(redo.state_root(), child.state_root(), "replayed root at {daa}");
        assert!(redo.bond_budget() == child.bond_budget(), "replayed budget at {daa}");
        assert!(borsh::to_vec(&PalwStateCarriageV2::from_state(&redo)).unwrap() == bytes, "replayed carriage at {daa}");
        assert!(redo == restored, "restored vs replayed derived state at {daa}");
        assert!(redo.execution_cohort_census_v15 == child.execution_cohort_census_v15, "cohort cache at {daa}");
        assert!(redo.deadlines == child.deadlines, "deadline cache at {daa}");
        assert!(redo == child, "replayed vs incremental state at {daa}");
        let book = child.bond_budget().unwrap();
        let view = first_exec::view(book, model, false);
        assert!(first_lead::selected_plan(params, &child, book, daa, model).unwrap().is_none());
        if daa == 33520 {
            assert!(view.is_none());
        } else {
            let v = view.unwrap();
            assert_eq!(v["rewardSompi"], price);
            assert_eq!(v["budgetReady"], false);
            let held = if daa == 33620 { PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI } else { price };
            assert_eq!(v["fundedSompi"], held);
            let epoch = book.header.allocation.unwrap();
            assert_eq!(first_lead::ordinary(book, epoch.index, epoch.accrued_sompi, false), epoch.accrued_sompi - held);
        }
        state = child;
    }
}
