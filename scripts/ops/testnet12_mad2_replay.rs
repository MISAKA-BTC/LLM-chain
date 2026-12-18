//! Offline T12 PALW state replay, pinned to three historical heartbeat transitions.
//! Usage: replay profile.json history.json car-N-{0,1,2,3}.bin
//! The capture directory also contains parent.json, acceptance.json and readiness.bin.
//! No signing, mining, submission, full block validation or deployable activation file.
//! Only the facts needed for the selected state transitions are reconstructed here.
//! The replay fails unless the ordinary states reproduce all observed bytes.
use kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1;
use kaspa_consensus_core::{
    Hash64,
    config::params::{Params, palw_t12_shipped_params},
    palw_gc2::capacity_v1::CapacityAnchorV1,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBlockContextV2 as Point, PalwBlockWorkV3, PalwChainStateV2 as State, PalwStateCarriageV2 as Car,
        PalwStateDeltaV2 as Delta, PalwStateV2Error, PalwTransitionExtrasV1, PositiveCaseReplayInputV2, apply_delta_v2,
        apply_palw_transition_retained_v8, revert_delta_v2,
    },
    palw_tb1::{
        mad2_admission::registration,
        mad2_first::{self, FirstEnrollmentV1 as Stage},
    },
};
use kaspa_consensus_core::{
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2, palw_model_registry_v1::*, palw_state_v2::PalwConsensusObjectV2 as Obj,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn check(data: &[u8], pin: &str) {
    assert_eq!(format!("{:x}", Sha256::digest(data)), pin);
}

fn cold(p: &Params, bytes: &[u8], root: Hash64) -> State {
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let car: Car = borsh::from_slice(bytes).unwrap();
    let d = car.last_point.unwrap().daa_score;
    let point = car.last_point.unwrap().block;
    let state = NativeRetainedV1::retain_existing_v1(car)
        .unwrap()
        .try_restore_checked_v1(
            point,
            &b.state,
            Some(root),
            p.palw_uncertified_weightless.is_some_and(|f| f.is_active(d)),
            p.palw_canonical_work_daa(),
            |state| state.check_gc2_configured_state(p).map_err(|e| PalwStateV2Error::CarriageInconsistent(e.to_string())),
        )
        .unwrap()
        .into_unreserved_legacy_v1()
        .unwrap();
    assert_eq!(state.state_root(), root);
    assert_eq!(encode(&state).as_slice(), bytes);
    state
}

fn encode(s: &State) -> Vec<u8> {
    borsh::to_vec(&Car::from_state(s)).unwrap()
}

fn fold(p: &Params, s: &State, point: &Point, header: &Value, objects: &[Obj]) -> Result<(State, Delta), String> {
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let d = point.daa_score;
    let timestamp = header["timestamp"].as_u64().unwrap();
    let mut x = PalwTransitionExtrasV1::default();
    let profile = p.public_model_profile_at(d).unwrap();
    x.mad2_first_activation = p.palw_mad2_first;
    x.private_common_admission = p.palw_common_admission_active_at(d);
    x.testnet_common_tb1 = x.private_common_admission && p.palw_common_recovery_active_at(d) && p.palw_tb1_common_roles_active_at(d);
    x.testnet_winner_contracts = x.testnet_common_tb1 && p.palw_ticket_qualified_panel_active_at(d);
    x.current_protocol_cut = p.palw_current_protocol_cut();
    x.common_admission_from_daa = p.palw_common_admission_v1_fence().map(|v| v.daa_score());
    x.model_review_limit_daa = Some(profile.max_retirement_review_daa);
    x.model_evidence_window_daa = Some(profile.evidence_window_daa);
    assert!(x.private_common_admission && x.testnet_common_tb1);
    x.common_admission_kernel = registration::active_kernel(p, d);
    x.panel_economy_active = p.palw_panel_economy_fence().is_some_and(|f| f.is_active(d));
    x.work_priced_reward_active = p.palw_work_priced_reward_fence().is_some_and(|f| f.is_active(d));
    x.panel_reward_multiple_permille = p.palw_panel_reward_multiple_permille_at(d);
    x.share_growth_final_active = p.palw_share_growth_final_fence().is_some_and(|f| f.is_active(d));
    x.audit_2026_09_11_active = p.palw_audit_2026_09_11_fence().is_some_and(|f| f.is_active(d));
    x.audit_2026_09_11_deep_active = p.palw_audit_2026_09_11_deep_fence().is_some_and(|f| f.is_active(d));
    x.economic_safety =
        p.palw_economic_safety.filter(|f| f.is_active(d)).map(|_| kaspa_consensus_core::palw_state_v2::PalwEconomicSafetyFoldV1 {
            target_time_per_block_ms: p.target_time_per_block(),
            permit_value_sompi: kaspa_consensus_core::palw_economic_safety_v1::PALW_T12_PERMIT_FEE_CEILING_SOMPI,
            maturity_daa: p.palw_exec_quantum_maturity_v1(),
        });
    x.round_lane = p.palw_execution_lane.filter(|lane| lane.activation.is_active(d)).map(|lane| {
        kaspa_consensus_core::palw_execution_lane_v1::PalwExecLaneFoldV1 {
            schedule_span_daa: lane.schedule_span_daa_at(d),
            execution_quantum: if p.palw_execution_quanta_at(d) {
                kaspa_consensus_core::palw_execution_quanta_v1::PALW_EXECUTION_QUANTUM_V1
            } else {
                0
            },
            span_open_round: kaspa_consensus_core::palw_execution_lane_v1::palw_execution_round_v1(timestamp, p.genesis.timestamp),
        }
    });
    x.audit_2026_09_23_active = p.palw_audit_2026_09_23_fence().is_some_and(|f| f.is_active(d));
    if x.audit_2026_09_23_active {
        x.settled_anchor_depth = p.palw_settled_anchor_depth;
    }
    x.epoch_budget_release_active = p.palw_epoch_budget_release.is_some_and(|f| f.is_active(d));
    x.economic_payout = p.palw_economic_payout_at(d).map(|v| v.fold_v1(header["bits"].as_u64().unwrap().try_into().unwrap()));
    x.escrow_carve = if p.palw_dns_retired_at(d) {
        Some(kaspa_consensus_core::palw_reward_v2::PalwRewardParamsV2::new(920).unwrap())
    } else {
        kaspa_consensus_core::config::params::palw_overlay_escrow_carve_at_v1(p.palw_overlay_carve_fence(), d, d)
    };
    x.readiness_v2_active = p.palw_readiness_v2_at(d);
    x.seat_gate_possession_daa = p.palw_seat_gate_possession_daa();
    assert!(p.palw_model_registry_at(d) && x.readiness_v2_active);
    let globals = palw_registry_globals_of_bundle_v1(b);
    let span_daa = p.palw_execution_lane.unwrap().schedule_span_daa;
    let mut works = palw_genesis_model_works_v1(&b.genesis_objects);
    let catalog = palw_rc_typed_class_works_v1();
    for genesis in &b.genesis_objects {
        match genesis {
            Obj::ClassRegistered { class_id, .. } => {
                if let Some(value) = catalog.get(class_id) {
                    works.entry(*class_id).or_insert(*value);
                }
                assert!(works.contains_key(class_id), "missing canonical work for {class_id}");
            }
            Obj::ClassRegisteredTirV1 { class_id, admission, .. } => {
                let program = admission.class.decode_program().unwrap();
                let value = kaspa_consensus_core::palw_tir_work_v1::palw_tir_model_work_v2(
                    &program,
                    &admission.canonical,
                    b.state.tir_fence2_active_at(0),
                )
                .unwrap();
                works.insert(*class_id, value);
            }
            _ => {}
        }
    }
    x.activation_pool = p.palw_activation_pool_at(d);
    x.admission_independence_daa = p.palw_admission_independence_daa();
    x.work_target_active = p.palw_work_target_at(d);
    x.canonical_work_daa = p.palw_canonical_work_daa();
    x.model_immutable_active = p.palw_model_immutable_v1_fence().is_some_and(|f| f.is_active(d));
    x.model_lines_active = p.palw_model_lines_fence().is_some_and(|f| f.is_active(d));
    x.work_target = Some(kaspa_consensus_core::palw_work_target_v1::PalwWorkTargetFoldV1 {
        rate_sompi_per_giga: p.palw_economic_payout_at(d).unwrap().rate_sompi_per_giga,
        block_bits: header["bits"].as_u64().unwrap().try_into().unwrap(),
        max_factor: b.state.class_daa_max_factor(),
        works: works.clone(),
    });
    x.model_registry = Some(PalwModelRegistryFoldV1 {
        globals,
        span_daa,
        genesis_works: works,
        grace_until_daa: PalwModelRegistryFoldV1::grace_until_v1(p.palw_model_registry.unwrap().daa_score(), span_daa, &globals),
        admission_audit_period_daa: p.palw_admission_audit_period_daa,
        readiness_v2_active: x.readiness_v2_active,
        bond_maturity: p.palw_bond_maturity_registry_fold_at(d),
    });
    x.bmr1_policy = p.palw_bmr1_policy.filter(|v| d >= v.from_daa);
    let positive = PositiveCaseReplayInputV2 {
        selected_parent: s.last_point().unwrap().block,
        live_case_cap: p.palw_positive_assignment_v2_at(d).map_or(0, |f| f.policy.live.global as usize),
        load: &mut |_, _| panic!("Unexpected positive case in pinned history"),
    };
    let (after, delta, skips, _) = apply_palw_transition_retained_v8(
        s,
        &b.state,
        Some(&b.admission),
        point,
        objects,
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        p.palw_unavailable_abstains.is_some_and(|f| f.is_active(d)),
        p.palw_capability_bound_at(d),
        p.palw_uncertified_weightless.is_some_and(|f| f.is_active(d)),
        p.palw_da_court.is_some_and(|f| f.is_active(d)),
        &x,
        positive,
        None,
        None,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert!(skips.is_empty());
    Ok((after.into_unreserved_legacy_v1().unwrap(), delta.into_unreserved_legacy_v1().unwrap()))
}

use kaspa_consensus_core::{
    header::Header,
    merkle::{calc_hash_merkle_root, chained_accepted_id_root},
    palw_lifecycle_objects_v2::palw_lifecycle_objects_from_accepted_txs_in_context_v2 as extract,
    tx::Transaction,
};

fn native_header(value: &Value) -> Header {
    let rpc: kaspa_rpc_core::RpcHeader = serde_json::from_value(value.clone()).unwrap();
    let expected = rpc.hash;
    let header: Header = rpc.try_into().unwrap();
    assert_eq!(header.hash, expected);
    header
}

fn transactions(value: &Value, header: &Header) -> Vec<Transaction> {
    let txs: Vec<Transaction> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let t: kaspa_rpc_core::RpcTransaction = serde_json::from_value(v.clone()).unwrap();
            let tx: Transaction = t.try_into().unwrap();
            assert_eq!(json!(tx.id()), v["verboseData"]["transactionId"]);
            tx
        })
        .collect();
    assert_eq!(calc_hash_merkle_root(txs.iter()), header.hash_merkle_root);
    txs
}

fn capture(path: &std::path::Path, p: &Params, rows: &[Value], tx: &PalwLifecycleTxPayloadV2) -> Vec<Header> {
    let parent = std::fs::read(path.with_file_name("parent.json")).unwrap();
    check(&parent, "0bc10e217be64cfc6a8c3e7dc6f60cfb94dbdb0e2706ced3ad9389b335a364b4");
    let mut prev = native_header(&serde_json::from_slice(&parent).unwrap());
    assert_eq!((prev.daa_score, prev.blue_score), (31711, 129697));
    let wire = std::fs::read(path.with_file_name("acceptance.json")).unwrap();
    check(&wire, "fc7fdd9c48bed0afb29be892ee6b79a79fbd37687a6208cdfd4375122bbddc19");
    let data: Value = serde_json::from_slice(&wire).unwrap();
    let merged = native_header(&data["mergedHeader"]);
    let side = transactions(&data["mergedTxs"], &merged);
    let headers: Vec<_> = rows.iter().map(|r| native_header(&r["header"])).collect();
    assert_eq!(side.len(), 2);
    assert!(side[0].is_coinbase() && !side[1].is_coinbase());
    for (i, h) in headers.iter().enumerate() {
        assert_eq!(json!(prev.hash), rows[i]["parent"]);
        assert!(h.direct_parents().contains(&prev.hash));
        if i < 3 {
            let mut accepted = transactions(&data["selected"][i], &prev);
            assert_eq!(accepted.len(), 1);
            assert!(accepted[0].is_coinbase());
            if i == 1 {
                assert!(h.direct_parents().contains(&merged.hash));
                accepted.push(side[1].clone());
            }
            let ids = accepted.iter().map(|t| t.id()).collect::<Vec<_>>();
            let group = &data["accepted"][i];
            assert_eq!(group["acceptingBlockHash"], json!(h.hash));
            assert_eq!(group["acceptedTransactionIds"], json!(ids));
            assert_eq!(chained_accepted_id_root(prev.accepted_id_merkle_root, ids), h.accepted_id_merkle_root);
            let parsed = extract(&accepted, &p.palw_lifecycle_kind_fences_v1(), h.daa_score);
            assert!(parsed.skipped.is_empty());
            assert_eq!(parsed.objects.len(), usize::from(i == 1));
            if i == 1 {
                assert_eq!(parsed.objects[0].carrier, side[1].id());
                assert!(parsed.objects[0].object == tx.object);
            }
        }
        prev = h.clone();
    }
    headers
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let raw = std::fs::read(args.next().unwrap()).unwrap();
    check(&raw, "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9");
    let prior = palw_t12_shipped_params().override_params(serde_json::from_slice(&raw).unwrap()).unwrap();
    let path = std::path::PathBuf::from(args.next().unwrap());
    let raw_rows = std::fs::read(&path).unwrap();
    check(&raw_rows, "0e73dadf07d7231cf82edea82eccbe71d5dded72dd3b81f4ee596a5b5970b63f");
    let rows: Vec<Value> = serde_json::from_slice(&raw_rows).unwrap();
    let payload = std::fs::read(path.with_file_name("readiness.bin")).unwrap();
    check(&payload, "dc728a1867e4ce24d830e3b145277ec2f1b0f567cfe90dbbe47c4f4116422cba");
    let tx: PalwLifecycleTxPayloadV2 = borsh::from_slice(&payload).unwrap();
    assert_eq!(tx.version, 1);
    kaspa_consensus_core::palw_lifecycle_objects_v2::validate_palw_lifecycle_tx(&payload, false).unwrap();
    assert_eq!(rows.len(), 4);
    let headers = capture(&path, &prior, &rows, &tx);
    let mut states = vec![];
    for (k, r) in rows.iter().enumerate() {
        let data = std::fs::read(args.next().unwrap()).unwrap();
        check(&data, r["carriage"]["sha256"].as_str().unwrap());
        let root: Hash64 = serde_json::from_value(r["header"]["palwStateRoot"].clone()).unwrap();
        let s = cold(&prior, &data, root);
        let pt = s.last_point().unwrap();
        assert_eq!(json!(pt.block), r["parent"]);
        assert_eq!(r["kind"], "LEGACY_HEARTBEAT");
        assert_eq!(r["block"], r["header"]["hash"]);
        if k > 0 {
            let prev = &rows[k - 1];
            assert_eq!(prev["block"], r["parent"]);
            assert_eq!(prev["header"]["daaScore"], pt.daa_score);
            assert_eq!(prev["header"]["blueScore"], pt.blue_score);
        }
        s.check_mad2_first(None).unwrap();
        states.push(s);
    }
    assert!(args.next().is_none());
    let Obj::SeatReadinessProvedV2 { bond, class_id, span, proof, signature } = &tx.object else { panic!() };
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(b"testnet-12", Some(prior.genesis.hash));
    let message = palw_seat_readiness_message_v2(network, &borsh::to_vec(bond).unwrap(), class_id, *span, proof);
    let owner = &states[1].bond(bond).unwrap().pubkey;
    let verify = |sig: &[u8]| {
        kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1(
            owner,
            message.as_byte_slice(),
            sig,
            PALW_SEAT_READINESS_V2_MLDSA87_CONTEXT,
        )
    };
    assert!(verify(signature));
    let mut invalid = signature.clone();
    invalid[0] ^= 1;
    assert!(!verify(&invalid));
    let objects = |i: usize| if i == 1 { std::slice::from_ref(&tx.object) } else { &[] };
    use kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::KernelRouteRow;
    let PalwConsensusMode::ConsensusV2(b) = &prior.palw_consensus_mode else { panic!() };
    let anchor = |s: &State| {
        let p = s.last_point().unwrap();
        CapacityAnchorV1 { block: p.block, daa_score: p.daa_score, blue_score: p.blue_score, palw_state: s.state_root() }
    };
    let target = states[2].last_point().unwrap();
    let cut = target.daa_score;
    let actual = anchor(&states[1]);
    let stale = anchor(&states[0]);
    assert_eq!((stale.daa_score, stale.blue_score), (31711, 129697));
    assert_eq!(actual.daa_score, stale.daa_score);
    assert!(actual.blue_score > stale.blue_score && actual.block != stale.block && actual.palw_state != stale.palw_state);
    assert_eq!(cut, actual.daa_score + 1);
    let install = |a| {
        let stage = Stage::new(&prior, cut, a).unwrap();
        let mut configured = prior.clone();
        configured.install_mad2_first_activation(stage).unwrap();
        configured
    };
    let cfg = install(actual);
    let stage = cfg.palw_mad2_first.unwrap();
    let expiry = stage.end().unwrap();
    for bad in [
        stale,
        CapacityAnchorV1 { palw_state: stale.palw_state, ..actual },
        CapacityAnchorV1 { block: stale.block, ..actual },
        CapacityAnchorV1 { blue_score: stale.blue_score, ..actual },
    ] {
        let other = install(bad);
        assert!(mad2_first::enrollment_profile(&other, &states[1], cut).is_err());
        let why = fold(&other, &states[1], target, &rows[1]["header"], objects(1)).unwrap_err();
        assert!(why.contains("MAD2 first enrollment"), "{why}");
    }
    assert!(mad2_first::enrollment_profile(&cfg, &states[1], cut).unwrap().unwrap().service_until_exclusive == expiry);
    let mut result = vec![];
    let mut candidate = states[0].clone();
    let mut journals = vec![];
    for (i, pair) in states.windows(2).enumerate() {
        let point = pair[1].last_point().unwrap();
        let run = |p, s| fold(p, s, point, &rows[i]["header"], objects(i));
        let (out, base) = run(&prior, &pair[0]).unwrap();
        assert_eq!(out.state_root(), pair[1].state_root());
        assert!(encode(&out) == encode(&pair[1]));
        // The cut writes its first new root AFTER its header. Its successor must
        // commit to that new state and therefore cannot keep its old identifier.
        let observed = &headers[i];
        assert_eq!(observed.hash, point.block);
        assert_eq!(observed.palw_state_root, pair[0].state_root());
        assert!(observed.direct_parents().contains(&candidate.last_point().unwrap().block));
        let changed = observed.clone().with_palw_state_root(candidate.state_root());
        assert_eq!(changed.hash != observed.hash, i == 2);
        assert_eq!(changed.palw_state_root, candidate.state_root());
        let adjusted = Point { block: changed.hash, ..*point };
        let (next, delta) = fold(&cfg, &candidate, &adjusted, &rows[i]["header"], objects(i)).unwrap();
        let bytes = borsh::to_vec(&delta).unwrap();
        let delta: Delta = borsh::from_slice(&bytes).unwrap();
        let mut rest = delta.clone();
        let stage_bytes = borsh::to_vec(&stage).unwrap();
        rest.entries.retain(|e| {
            !matches!(e, KernelRouteRow { key, old: None, new: Some(v), .. }
               if key == b"MAD2/first-boundary/v1" && v == &stage_bytes)
        });
        if i == 2 {
            assert_eq!(rest.point, adjusted);
            rest.point = *point;
            let mut count = 0;
            for e in &mut rest.entries {
                if let kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::LastPoint { new, .. } = e {
                    assert_eq!(*new, Some(adjusted));
                    *new = Some(*point);
                    count += 1;
                }
            }
            assert_eq!(count, 1);
        }
        assert!(rest == base);
        assert_eq!(delta.entries.len() - rest.entries.len(), usize::from(i == 1));
        let expected = if i == 0 { None } else { Some(stage) };
        let restored = cold(&cfg, &encode(&next), next.state_root());
        assert_eq!(restored.mad2_first_boundary().unwrap(), expected);
        restored.check_mad2_first(Some(stage)).unwrap();
        assert!(restored.mad2_admission_authority().is_none());
        if i == 0 {
            assert_eq!(out.state_root(), restored.state_root());
        } else {
            assert_ne!(out.state_root(), restored.state_root());
            assert!(out.check_gc2_configured_state(&cfg).is_err());
            assert!(restored.check_gc2_configured_state(&prior).is_err());
            assert_eq!(mad2_first::enrollment_profile(&cfg, &restored, expiry - 1).unwrap().unwrap().service_until_exclusive, expiry);
            assert!(mad2_first::enrollment_profile(&cfg, &restored, expiry).is_err());
        }
        if i == 1 {
            assert!(apply_delta_v2(&states[0], &delta, &b.state).is_err());
            let mut duplicate = delta.clone();
            duplicate.entries.push(delta.entries.iter().find(|e| matches!(e, KernelRouteRow { .. })).unwrap().clone());
            assert!(apply_delta_v2(&candidate, &duplicate, &b.state).is_err());
            assert!(revert_delta_v2(&pair[1], &delta, &b.state).is_err());
            assert!(apply_delta_v2(&restored, &delta, &b.state).is_err());
        }
        let retained = NativeRetainedV1::try_from_clone_v1(&restored).unwrap();
        let back = retained.try_delta_v1(&delta, &b.state, true).unwrap();
        back.check_gc2_configured_state(&cfg).unwrap();
        assert!(encode(&back) == encode(&candidate));
        let replay = back.into_delta_v1(&delta, &b.state, false).unwrap();
        replay.check_gc2_configured_state(&cfg).unwrap();
        assert!(encode(&replay) == encode(&next));
        result.push(json!({"daa":point.daa_score,"blue":point.blue_score,"observedBlock":point.block,"offlineBlock":adjusted.block,"selectedParent":candidate.last_point().unwrap().block,
            "observedRoot":out.state_root(),"offlineRoot":next.state_root(),
            "baselineFoldEntries":base.entries.len(),"offlineEntries":delta.entries.len(),
            "journalSha256":format!("{:x}",Sha256::digest(&bytes))}));
        journals.push(delta);
        candidate = restored;
    }
    let mut rewound = candidate.clone();
    for d in journals.iter().rev() {
        rewound = revert_delta_v2(&rewound, d, &b.state).unwrap();
    }
    assert!(encode(&rewound) == encode(&states[0]));
    for d in &journals {
        rewound = apply_delta_v2(&rewound, d, &b.state).unwrap();
    }
    assert!(encode(&rewound) == encode(&candidate));
    println!(
        "{}",
        json!({"historicalReplayOnly":true,"publicActivation":false,"fullBlockValidation":false,"headerRecommittedAfterBoundary":true,"registration":false,
        "transitions":result,"signedReadinessClass":class_id,"span":span,"wrongAnchorsRejected":4,
        "registrationWindowEndExcluded":expiry,"completeRewindAndRedo":true})
    );
}
