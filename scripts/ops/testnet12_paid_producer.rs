//! Read-only, before first enrollment. Usage: probe profile.json native.json car*.bin
//! Recheck the ordinary RPC inventory using a later selected child's committed state.
//! Exercise only the budget engine in memory. No signing or model authorization.
mod testnet12_mad2_native;
mod testnet12_tb1_shared;
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_bond_budget_v1::{PalwBudgetAskV1, PalwBudgetOriginV1, palw_bond_budget_export_cap_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan, settlement::Moe2PreDrawQuote},
    palw_producer_v2::{PalwProducerClassHoldV1, palw_producer_class_hold_v1},
    palw_state_v2::{
        PalwBondStatusV2, PalwRcoreGateV1::Work, palw_bond_committed_raw_v1, palw_bond_producer_floor_shortfall_v1,
        palw_rcore_gate_room_v1,
    },
    palw_tb1::common_role::funded_common_candidates,
    palw_tir_container_v1::palw_tir_bound_container_v1,
    palw_user_status_v1::{palw_capital_assignment_json_v1, palw_model_allocation_with_network_v1},
    palw_user_views_v1::palw_bond_key_text_v1 as name,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use testnet12_mad2_native::{check, cold, native_header};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let profile = std::fs::read(args.next().unwrap()).unwrap();
    check(&profile, "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9");
    let p = palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap();
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let d: Value = serde_json::from_slice(&std::fs::read(args.next().unwrap()).unwrap()).unwrap();
    let parent = native_header(&d["header"]);
    let child = native_header(&d["child"]);
    assert!(child.direct_parents().contains(&parent.hash));
    let s = &d["sample"];
    let cp = &s["cp"];
    assert_eq!(cp["block"], json!(parent.hash));
    assert_eq!(cp["daa"], parent.daa_score);
    assert_eq!(cp["blue"], parent.blue_score);
    assert_eq!(cp["palwCommitment"], json!(parent.palw_state_root));
    assert_eq!(cp["utxoCommitment"], json!(parent.utxo_commitment));
    let car = &d["carriage"];
    assert_eq!(car["parent"], cp["block"]);
    assert_eq!(car["root"], json!(child.palw_state_root));
    let mut copies = 0;
    let mut bytes = Vec::new();
    for path in args {
        let raw = std::fs::read(path).unwrap();
        assert_eq!(car["bytes"], raw.len());
        check(&raw, car["sha256"].as_str().unwrap());
        if copies == 0 {
            bytes = raw;
        } else {
            assert!(bytes == raw);
        }
        copies += 1;
    }
    assert!(matches!(copies, 3 | 4));
    let state = cold(&p, &bytes, child.palw_state_root);
    let pt = state.last_point().unwrap();
    assert_eq!((pt.block, pt.daa_score, pt.blue_score), (parent.hash, parent.daa_score, parent.blue_score));
    let reference: Value = serde_json::from_str(include_str!("../../docs/evidence/palw/devnet-seven-1216/registry.json")).unwrap();
    let model = &s["admission"]["model"];
    let item = reference["classes"].as_array().unwrap().iter().find(|r| r["classId"] == model["model"]).unwrap();
    let large = item["label"] == "SmolLM2-1.7B-Instruct";
    assert!(large || item["label"] == "SmolLM2-135M");
    let id: Hash64 = serde_json::from_value(item["classId"].clone()).unwrap();
    let class = state.class(&id).unwrap();
    assert_eq!(json!(class.artifact_root), item["artifactRoot"]);
    assert_eq!(model["registeredTirInventoryRoot"], item["artifactRoot"]);
    let binding = palw_tir_bound_container_v1(&state, id).unwrap();
    let observed = json!({"containerRoot":binding.container_root,"boundDaa":binding.bound_daa});
    assert_eq!(observed, model["containerBinding"]);
    if large {
        let record: Value =
            serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-fence-30835-rc1/mad2-seats-binding-321.json"))
                .unwrap();
        let receipt = &record["bindingReceipt"];
        assert_eq!(receipt["model"], item["classId"]);
        assert_eq!(receipt["container"], observed["containerRoot"]);
        assert_eq!(receipt["acceptingDaa"], binding.bound_daa);
    } else {
        assert_eq!(item["containerBinding"], observed);
    }
    let owner = class.registrant_bond.unwrap();
    assert_eq!(s["admission"]["model"]["activeContainerRegistrantBond"], name(&owner));
    let virtual_daa = cp["virtualDaa"].as_u64().unwrap();
    let now = virtual_daa.max(pt.daa_score + 1);
    assert_eq!(cp["nowDaa"], now);
    let cut = p.palw_current_protocol_cut();
    assert!(matches!(
        palw_producer_class_hold_v1(&state, id, virtual_daa, p.palw_common_admission_active_at(virtual_daa), cut),
        Some(PalwProducerClassHoldV1::MiningAuthorityNotEnrolled)
    ));
    assert_eq!(s["allocation"], palw_model_allocation_with_network_v1(&state, &b.state, None, now, Some(&p)).unwrap());
    let coins = &s["coins"];
    assert_eq!(coins["sink"], cp["block"]);
    assert_eq!(coins["virtualDaa"], virtual_daa);
    let balances: BTreeMap<_, _> = coins["outpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|coin| {
            assert_eq!(coin["present"], true);
            (coin["outpoint"].as_str().unwrap(), coin["amount"].as_u64().unwrap())
        })
        .collect();
    let facts = s["facts"].as_array().unwrap();
    assert_eq!(balances.len(), facts.len());
    let table: BTreeMap<_, _> = state.bonds_iter().map(|(key, row)| (name(key), (key, row))).collect();
    let mut known = BTreeSet::new();
    let mut owner_room = None;
    let mut room_count = 0;
    let exposure = s["probes"][0]["exposureSompi"].as_u64().unwrap();
    assert!(exposure > 0 && b.state.rcore_plus_active_at(virtual_daa));
    for f in facts {
        let bond = f["bond"].as_str().unwrap();
        assert!(known.insert(bond));
        let (k, row) = table[bond];
        assert_eq!(json!(row.operator_id), f["bondOperatorId"]);
        assert_eq!(row.collateral, f["bondCollateral"]);
        assert_eq!(json!(id), f["classId"]);
        assert_eq!(json!(class.artifact_root), f["artifactRoot"]);
        let committed = palw_bond_committed_raw_v1(&state, &b.state, k, virtual_daa, p.palw_settled_anchor_depth);
        let room = palw_rcore_gate_room_v1(&state, &b.state, k, virtual_daa, p.palw_settled_anchor_depth, Work);
        assert_eq!(f["bondCommitted"], committed.to_string());
        assert_eq!(f["bondClaimExposure"], exposure.to_string());
        if room >= u128::from(exposure) && f["bondProducerFloorShortfall"] == 0 {
            room_count += 1;
        }
        if *k == owner {
            owner_room = Some(room.to_string());
        }
        assert!(balances[bond] >= row.collateral);
        let key_hex: String = row.pubkey.iter().map(|b| format!("{b:02x}")).collect();
        check(&serde_json::to_vec(&key_hex).unwrap(), f["keyDigest"].as_str().unwrap());
        assert_eq!(
            palw_bond_producer_floor_shortfall_v1(&state, &b.state, k, virtual_daa).unwrap_or(0),
            f["bondProducerFloorShortfall"]
        );
        assert_eq!(palw_capital_assignment_json_v1(&state, &b.state, k, now).unwrap(), f["capital"]);
    }
    let mut pool_sizes = vec![];
    for pool in std::iter::once(&s["pool"]).chain(s["probes"].as_array().unwrap()) {
        let exposure = pool["exposureSompi"].as_u64().unwrap();
        let eligible = funded_common_candidates(&p, &state, exposure, 4096, |o| {
            balances.get(format!("{}:{}", o.transaction_id, o.index).as_str()).copied()
        })
        .unwrap();
        let actual: BTreeMap<_, _> = eligible.iter().map(|x| (name(&x.bond), json!(x.operator))).collect();
        let expected: BTreeMap<_, _> = pool["seats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (format!("{}:{}", x["transactionId"].as_str().unwrap(), x["index"].as_u64().unwrap()), x["operator"].clone()))
            .collect();
        assert_eq!(expected.len(), pool["seats"].as_array().unwrap().len());
        assert_eq!(actual, expected);
        assert_eq!(actual.len() + usize::from(!large), facts.len());
        assert_eq!(actual.contains_key(&name(&owner)), large);
        pool_sizes.push(json!({"exposureSompi":exposure,"matches":actual.len()}));
    }
    let mirror = b.state.bond_budget().unwrap();
    let policy = mirror.allocation_at(now).unwrap();
    let epoch = mirror.allocation_epoch_at(now).unwrap();
    let from = mirror.allocation.as_ref().unwrap().0;
    let boundary = |i: u64| from + i * policy.epoch_daa;
    assert_eq!(epoch, s["allocation"]["epoch"]["index"]);
    assert_eq!(boundary(epoch + 1), s["allocation"]["nextAllocationEpochDaa"]);
    assert!(policy.average.is_some() && p.palw_common_admission_active_at(now));
    let base = state.bond_budget().unwrap();
    let mut timelines = BTreeSet::new();
    let manifest: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-mad2-service-seats-public.json")).unwrap();
    let committee: BTreeSet<_> = manifest["serviceSeats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seat| {
            let x = &seat["bond"];
            format!("{}:{}", x["transactionId"].as_str().unwrap(), x["index"].as_u64().unwrap())
        })
        .collect();
    assert_eq!(committee.len(), 4);
    assert!(committee.iter().all(|k| known.contains(k.as_str())));
    let shared = testnet12_tb1_shared::review(&p, &state, s, &committee);
    let mut other_limits = Vec::new();
    let mut role_leases = 0;
    state
        .visit_tb1_role_leases(now, now + 1, |_, _, _| {
            role_leases += 1;
            Ok(())
        })
        .unwrap();
    let mut count = 0;
    let amount = 100_000_000;
    // Exercise the funding-only budget on a separate clone, including when
    // the real quote is blocked. No valid Job, signature or receipt is synthesized.
    let mut holds = BTreeMap::<String, usize>::new();
    let mut accepted = 0;
    let mut limits = BTreeMap::<u64, usize>::new();
    let mut full_results = BTreeMap::<String, usize>::new();
    let rate = u128::from(palw_bond_budget_export_cap_v1(&mirror.policy, 1000));
    assert!(rate > 0);
    assert!(base.allocation_bootstrapping_v1());
    let mut owner_cases = 0;
    for (bond, (key, row)) in &table {
        if !known.contains(bond.as_str()) {
            continue;
        }
        assert!(matches!(row.status, PalwBondStatusV2::Active) && base.assignment_row(key).is_none());
        if **key != owner || large {
            let quote = Moe2PreDrawQuote {
                funding_bond: **key,
                model: id,
                artifact_root: class.artifact_root,
                policy: mirror.policy.digest(),
                quote_anchor: parent.hash,
                valid_from: now,
                deadline: now + 1,
                limits: Moe2QuantityLimits {
                    max_reward: amount,
                    max_purchase_sompi: 0,
                    min_out: 0,
                    max_purchase_units: 0,
                    max_lp_sompi: 0,
                    max_lp_units: 0,
                },
                plan: Moe2WorkerPlan::Moe3Atoms,
                price_limits: Moe2PriceLimits { max_output_slippage_bps: 0, max_purchase_impact_bps: 0 },
            };
            let err = quote.budget_ask_at(&p, &state, now).expect_err("no effective authorization");
            *holds.entry(format!("{err:?}")).or_default() += 1;
            let offer = child.hash;
            let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: quote.deadline + 1, offer, source_anchor: parent.hash };
            let ask = |value: u64| PalwBudgetAskV1 {
                block_units: 0,
                final_weight: 0,
                reward_sompi: value,
                liability_sompi: (u128::from(value) * 1000).div_ceil(rate),
            };
            // Hold demand increases with value. Require the whole reward, as bind() does.
            let preview = |value| {
                base.preview_claim_for_origin_v1(&mirror.policy, row.collateral, **key, Some(id), ask(value), origin)
                    .is_ok_and(|v| v.reward_sompi == value)
            };
            let mut low = 0u64;
            let mut high = u64::MAX;
            while low < high {
                let mid = low + (high - low).div_ceil(2);
                if preview(mid) {
                    low = mid;
                } else {
                    high = mid - 1;
                }
            }
            *limits.entry(low).or_default() += 1;
            if **key != owner && !committee.contains(bond) {
                other_limits.push(low);
            }
            for value in BTreeSet::from([amount, low, low.checked_add(1).unwrap()]) {
                if value == 0 {
                    continue;
                }
                let mut scratch = base.clone();
                let mut writes = vec![];
                let mut reserve = || {
                    scratch.reserve_claim_v1(
                        &mirror.policy,
                        row.collateral,
                        offer,
                        **key,
                        Some(id),
                        now,
                        ask(value),
                        origin,
                        &mut writes,
                    )
                };
                let outcome = match reserve() {
                    Ok(grant) if grant.reward_sompi == value => {
                        assert!(reserve().is_err());
                        assert_eq!(scratch.claim_row(&offer).unwrap().model, Some((id, epoch)));
                        "full".to_string()
                    }
                    Ok(_) => "clipped".to_string(),
                    Err(e) => format!("{e:?}"),
                };
                assert_eq!(outcome == "full", value <= low);
                if value == amount {
                    *full_results.entry(outcome).or_default() += 1;
                }
                assert!(base.claim_row(&offer).is_none());
            }
            if low >= amount {
                accepted += 1;
            }
        }
        // The public first-assignment funding CLI uses only the registered
        // owner. The other cases test the generic budget engine exclusively.
        for submitted in [epoch, epoch + 1] {
            if **key == owner {
                owner_cases += 1;
            }
            let mut budget = base.clone();
            let mut journal = vec![];
            let capital_of =
                |k: &_| state.bond(k).map(|b| (b.collateral, matches!(b.status, PalwBondStatusV2::Active))).unwrap_or((0, false));
            let roll = |budget: &mut kaspa_consensus_core::palw_bond_budget_v1::PalwBondBudgetStateV1, i: u64, j: &mut Vec<_>| {
                let at = boundary(i);
                budget.roll_epoch_v3(
                    policy,
                    i,
                    at,
                    capital_of,
                    &BTreeMap::new(),
                    |m, c| if state.model_mining_authorized_at_cut(*m, at, cut) { c } else { 0 },
                    j,
                );
            };
            if submitted > epoch {
                roll(&mut budget, submitted, &mut journal);
            }
            let exists = |m: &Hash64| state.class(m).is_some() || state.model_line(m).is_some();
            assert!(
                budget.assign(policy, **key, &[(id, row.collateral + 1)], 1, row.collateral, submitted, exists, &mut journal).is_err()
            );
            budget.assign(policy, **key, &[(id, amount)], 1, row.collateral, submitted, exists, &mut journal).unwrap();
            assert!(budget.assign(policy, **key, &[(id, amount)], 1, row.collateral, submitted, exists, &mut journal).is_err());
            let promotion = submitted + 1 + u64::from(policy.seasoning_epochs);
            for i in submitted..=promotion + 1 {
                if i > submitted {
                    roll(&mut budget, i, &mut journal);
                }
                let r = budget.assignment_row(key).unwrap();
                assert_eq!(r.sequence, 1);
                if i < promotion {
                    assert_eq!(r.pending.as_deref(), Some(&[(id, amount)][..]));
                    assert!(r.effective.is_empty());
                } else {
                    assert!(r.pending.is_none());
                    assert_eq!(r.effective, [(id, amount)]);
                }
                // Live authorization is deliberately left unchanged and verifier additions omitted.
                assert!(budget.model_row(&id).is_none());
            }
            timelines.insert((submitted, promotion, boundary(promotion)));
            count += 1;
        }
    }
    assert_eq!(count, 2 * facts.len());
    assert_eq!(owner_cases, 2);
    assert_eq!(state.state_root(), child.palw_state_root);
    let runs: Vec<_> = timelines
        .into_iter()
        .map(|(submitted, promotion, daa)| {
            json!({"submittedEpoch":submitted,
    "exclusiveSubmissionEndDaa":boundary(submitted+1),"promotionEpoch":promotion,"promotionDaa":daa})
        })
        .collect();
    let conditions = json!({
    "nonCommitteeSampleFull":other_limits.iter().filter(|x|**x>=amount).count(),
    "nonCommitteePositive":other_limits.iter().filter(|x|**x>0).count(),
    "nonCommitteeChecked":other_limits.len(),
    "roleLeasesAtNextDaa":role_leases,"tb1CommonRoles":p.palw_tb1_common_roles_active_at(now),
    "tb1RecoveryEnabled":p.palw_common_recovery_active_at(now),
    "tb1InitialRecoveryRecorded":state.tb1_common_initial_recovery().unwrap().is_some(),
    "tb1BootstrapPlan":p.palw_tb1_bootstrap_plan_at(now).is_some(),
    "tb1PanelPolicy":p.palw_tb1_panel_policy_at(now).is_some(),
    "paidRegistrationTarget":p.palw_paid_registration_target(now).is_some(),
    "fastJobProfile":p.palw_fast_final600_at(now).is_some(),"postFinalPolicy":p.palw_post_final_policy_at(now).is_some(),
    "winnerServiceCapacity":p.palw_winner_service_capacity_at(now).is_some(),
    "gc2Manifest":state.gc2_protocol_manifest().unwrap().is_some(),
    "gc2PublicActivation":state.gc2_public_activation().unwrap().is_some(),
    "leases":state.fast_cycle_leases().unwrap().len(),
    "pendingFastJobs":state.fast_cycle_pending_jobs().unwrap().len(),
    });
    let result = json!({"parent":pt.block,"parentBlue":pt.blue_score,"child":child.hash,"childBlue":child.blue_score,
    "childDaa":child.daa_score,"carriage":car,"copies":copies,"verifiedBonds":known.len(),"poolsOnObservedCoins":pool_sizes,
    "model":id,"containerBinding":observed,"ownerWorkRoomSompi":owner_room.unwrap(),"floorAndRoomAtVirtualDaa":room_count,
    "epochDaa":policy.epoch_daa,"seasoningEpochs":policy.seasoning_epochs,"averageEpochs":policy.average_epochs(),
    "unsignedBudgetCases":count,"registrantCases":owner_cases,
    "operatingConditions":conditions,"sharedSeats":shared,
    "maxFullRewardSompiHistogram":limits,"testAmountResults":full_results,
    "unattributedIncome":base.has_unattributed_income_v1(),"quoteHolds":holds,"budgetOnlyReservations":accepted,"emptyAllocationBootstrap":base.allocation_bootstrapping_v1(),"simulatedSompi":amount,"timelines":runs,"unauthorizedModelRow":false,
    "publicSigning":false,"activationVerified":false});
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
}
