//! Offline only. Arguments: RC3 profile, capture directory, original issuer result, later capture directory.
//! --isolated-decisions and --isolated-capital use new test bonds and private committee assignments.
//! --isolated-two-models continues each 1.7B vote with an independent 135M vote.
//! --check-later-terms compares later ledger conditions offline, preserving the original handoff.
//! Optional --isolated-ballots uses disjoint fixture keys and a private test domain.
//! Never rewrap or sign the public pair or write a mining candidate. The trial is a PALW
//! transition at a pinned observation, not validation of a publishable block.
mod testnet12_mad2_ballot_replay;
mod testnet12_mad2_decision_replay;
mod testnet12_mad2_fold;
mod testnet12_mad2_later_terms;
mod testnet12_mad2_native;
mod testnet12_mad2_opening;
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    hashing::tx::hash,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_spk},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBlockContextV2, PalwConsensusObjectV2 as Obj, PalwStateDeltaV2, Qf1TerminalUpdate, apply_delta_v2, revert_delta_v2,
    },
    palw_tb1::{mad2_authority as auth, mad2_first},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs::read, path::PathBuf};
use testnet12_mad2_native::{check, cold, encode, native_header};

fn amount(row: &Value, point: TransactionOutpoint) -> u64 {
    assert_eq!(row["outpoint"], format!("{}:{}", point.transaction_id, point.index));
    assert_eq!(row["present"], true);
    assert!(row["blockDaaScore"].as_u64().unwrap() < 32121);
    row["amount"].as_u64().unwrap()
}

fn fee(tx: &Transaction, row: &Value) -> Result<u64, String> {
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err("fee shape".into()) };
    let key = input.signature_script.last_chunk::<MLDSA87_PUBKEY_LEN>().ok_or("fee key")?;
    let spk = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
    if spk != change.script_public_key
        || row["scriptHex"] != faster_hex::hex_string(spk.script())
        || row["scriptVersion"] != spk.version()
        || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || change.value == 0
    {
        return Err("fee destination".into());
    }
    let value = amount(row, input.previous_outpoint);
    let daa = row["blockDaaScore"].as_u64().unwrap();
    assert!(row["isCoinbase"] == true && daa + 600 <= 32121);
    let entry = UtxoEntry::new(value, spk, daa, true);
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    kaspa_pq_validator_core::palw_carrier::verify_retained_fee_carrier(unsigned, entry, &MLDSA87VerificationKey::new(*key), tx)?;
    value.checked_sub(change.value).ok_or_else(|| "overspend".into())
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    let two_models = args.next_if(|s| s == "--isolated-two-models").is_some();
    let capital = !two_models && args.next_if(|s| s == "--isolated-capital").is_some();
    let decisions = two_models || capital || args.next_if(|s| s == "--isolated-decisions").is_some();
    let isolated = !decisions && args.next_if(|s| s == "--isolated-ballots").is_some();
    let terms = !decisions && !isolated && args.next_if(|s| s == "--check-later-terms").is_some();
    let [profile, directory, issue, later]: [PathBuf; 4] = args.map(PathBuf::from).collect::<Vec<_>>().try_into().unwrap();
    let profile = read(profile).unwrap();
    check(&profile, "4c0b41eb0a59eef38c841be0a83dd270a967b6b1af5f452c9c0c94091021a9ed");
    let params = palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let data = read(directory.join("data.json")).unwrap();
    check(&data, "809cb70c34f1337d81109c1551288f006e9c7ff49f2d920198e908a77d2f7639");
    let data: Value = serde_json::from_slice(&data).unwrap();
    let original = read(issue).unwrap();
    check(&original, "ee49b7e831e62696134dabe8bc41d26e8837c7a66fae2fbf94c187bb52411252");
    check(&original, data["originalSha256"].as_str().unwrap());
    let issued: Value = serde_json::from_slice(&original).unwrap();
    let reply = &issued["reply"];
    let envelope = &reply["signedStage"];
    let stage = params.palw_mad2_first.unwrap();
    assert_eq!(json!(stage.id().unwrap()), data["stage"]);
    assert_eq!(stage.end(), Some(36197));
    let mut peers = BTreeSet::new();
    for peer in data["peers"].as_array().unwrap() {
        assert_eq!(peer["genesis"], json!(params.genesis.hash));
        assert_eq!(peer["params"], json!(params.consensus_params_id()));
        assert_eq!(peer["schedule"], json!(params.consensus_schedule_id()));
        assert!(peers.insert(peer["peer"].as_str().unwrap()));
    }
    assert_eq!(peers.len(), 4);
    let headers = data["headers"].as_array().unwrap().iter().map(native_header).collect::<Vec<_>>();
    assert_eq!(headers.len(), 3);
    assert_eq!(envelope["genesis"], json!(params.genesis.hash));
    assert_eq!(envelope["pinned_block"], json!(headers[0].hash));
    assert_eq!(envelope["source_parent"], data["branch"][0]["parent"]);
    assert_eq!(reply["selectedParent"], envelope["source_parent"]);
    assert_eq!(reply["templateParent"], envelope["pinned_block"]);
    assert_eq!(data["point"]["block"], envelope["pinned_block"]);
    assert_eq!(data["point"]["parent"], envelope["source_parent"]);
    let [state, observed] = std::array::from_fn(|i| {
        let car = &data["carriages"][i];
        let (parent, child) = (&headers[i], &headers[i + 1]);
        assert!(child.direct_parents().contains(&parent.hash));
        assert_eq!(car["parent"], json!(parent.hash));
        assert_eq!(car["root"], json!(child.palw_state_root));
        let first = read(directory.join(format!("car{i}-0.bin"))).unwrap();
        check(&first, car["sha256"].as_str().unwrap());
        for k in 1..4 {
            assert!(read(directory.join(format!("car{i}-{k}.bin"))).unwrap() == first);
        }
        let state = cold(&params, &first, child.palw_state_root);
        let point = state.last_point().unwrap();
        assert_eq!((point.block, point.daa_score, point.blue_score), (parent.hash, parent.daa_score, parent.blue_score));
        state.check_mad2_first(Some(stage)).unwrap();
        assert_eq!(state.mad2_first_boundary().unwrap(), Some(stage));
        assert!(state.mad2_admission_authority().is_none());
        state
    });
    // Verify the real heartbeat transition byte for byte before injecting an offline event.
    let point = *observed.last_point().unwrap();
    assert_eq!((point.daa_score, point.blue_score), (32121, 131019));
    let fold = |ctx, update| testnet12_mad2_fold::fold(&params, &state, ctx, &data["headers"][1], &[], update);
    let (plain, _) = fold(&point, None).unwrap();
    assert!(encode(&plain) == encode(&observed));
    let coins = data["coins"]["outpoints"].as_array().unwrap();
    assert_eq!(coins.len(), 6);
    assert!(coins.iter().map(|c| c["outpoint"].as_str().unwrap()).collect::<BTreeSet<_>>().len() == 6);
    let txs: Vec<Transaction> = envelope["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let rpc: kaspa_rpc_core::RpcTransaction = serde_json::from_value(t.clone()).unwrap();
            let tx: Transaction = rpc.try_into().unwrap();
            assert_eq!(json!(tx.id()), data["ids"][i]);
            assert_eq!(json!(hash(&tx)), data["pairHashes"][i]);
            assert_eq!(fee(&tx, &coins[4 + i]).unwrap(), [489762, 721562][i]);
            let mut bad = tx.clone();
            bad.inputs[0].signature_script[10] ^= 1;
            assert!(fee(&bad, &coins[4 + i]).is_err());
            tx
        })
        .collect();
    assert_eq!(txs.len(), 2);
    assert!(txs[0].payload.starts_with(auth::TAG) && txs[1].payload.starts_with(auth::BOND_CONSENT_TAG));
    let network = palw_network_domain_v2_for(b"testnet-12", Some(params.genesis.hash)).as_bytes();
    let daa = point.daa_score;
    let plan = params.palw_mad2_plan_at(daa).unwrap();
    let (marker, policy, version) = auth::assigned_enrollment(&txs, plan, network).unwrap();
    assert_eq!(json!(policy), reply["policy"]);
    assert_eq!(reply["rosterMarker"], faster_hex::hex_string(&marker));
    assert_eq!(reply["version"], version);
    // Synthetic state-point label only. Do not attribute this update to the actual child.
    let offline = Hash64::from_bytes(sha2::Sha512::digest(b"MISAKA/offline/first-pair/32121").into());
    assert!(!headers.iter().any(|h| h.hash == offline));
    let trial = PalwBlockContextV2 { block: offline, ..point };
    let receipt = auth::AdmissionAuthorityReceipt { block: offline, marker, policy, version };
    let profile = mad2_first::enrollment_profile(&params, &state, daa).unwrap().unwrap();
    let bonds = auth::consent_outpoints(&txs[1].payload).unwrap();
    assert_eq!(bonds.len(), 4);
    let balances: Vec<_> = bonds.iter().enumerate().map(|(i, key)| amount(&coins[i], *key)).collect();
    let funded = |list: &[Transaction], at, missing: Option<usize>| {
        auth::funded_roster(list, profile, network, receipt, &state, at, |key| {
            bonds.iter().position(|x| x == key).filter(|i| Some(*i) != missing).map(|i| balances[i])
        })
    };
    assert!(funded(&txs[..1], daa, None).is_none());
    assert!(funded(&txs, 36197, None).is_none());
    for i in 0..4 {
        assert!(funded(&txs, daa, Some(i)).is_none());
    }
    let mut bad = txs.clone();
    *bad[1].payload.last_mut().unwrap() ^= 1;
    assert!(funded(&bad, daa, None).is_none());
    let models: Vec<_> = bundle
        .genesis_objects
        .iter()
        .filter_map(|o| match o {
            Obj::ClassRegistered { class_id, artifact_root, .. }
            | Obj::ClassRegisteredGenV1 { class_id, artifact_root, .. }
            | Obj::ClassRegisteredTirV1 { class_id, artifact_root, .. } => Some((*class_id, *artifact_root)),
            _ => None,
        })
        .collect();
    assert_eq!(models.len(), 3);
    let update = |funded| Some(Qf1TerminalUpdate::CommonAuthority { receipt, funded, genesis_models: models.clone() });
    assert!(fold(&trial, update(None)).is_err());
    let roster = funded(&txs, daa, None).unwrap();
    let (post, delta) = fold(&trial, update(Some(roster))).unwrap();
    let restored = cold(&params, &encode(&post), post.state_root());
    restored.check_mad2_first(Some(stage)).unwrap();
    assert_eq!(restored.mad2_admission_authority(), Some(receipt));
    assert_eq!(restored.mad2_generation(offline).unwrap().3, 36197);
    assert!(mad2_first::enrollment_profile(&params, &restored, daa).is_err());
    for (i, point) in bonds.iter().enumerate() {
        let (operator, bond, exposure, release) = restored.mad2_service_seat(offline, i as u32).unwrap();
        assert_eq!(bond.0, *point);
        assert_eq!(state.bond(&bond).unwrap().operator_id, operator);
        assert_eq!(exposure, profile.service_bond_sompi);
        assert_eq!(release, 36197 + profile.evidence_window_daa);
        let reserved = |s: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| s.bmr1_source(bond).map_or(0, |b| b.reserved);
        assert_eq!(reserved(&restored), reserved(&state) + exposure);
    }
    if terms {
        let report = testnet12_mad2_later_terms::review(&params, &data, &later, &txs, &models, receipt);
        println!("{report}");
        return;
    }
    let opening = testnet12_mad2_opening::probe(&params, &state, &restored, &data["headers"][1], isolated);
    if decisions {
        let result = testnet12_mad2_decision_replay::run(&params, &data["headers"][1], &state, &opening, &models, capital, two_models);
        println!("{result}");
        return;
    }
    let reference: Value = serde_json::from_str(include_str!("../../docs/evidence/palw/devnet-seven-1216/registry.json")).unwrap();
    let mut seen = BTreeSet::new();
    let mut classes = vec![];
    let cut = params.palw_current_protocol_cut();
    for row in reference["classes"].as_array().unwrap() {
        let id: Hash64 = serde_json::from_value(row["classId"].clone()).unwrap();
        assert!(seen.insert(id));
        assert_eq!(row["artifactRoot"], json!(state.class(&id).unwrap().artifact_root));
        assert!(!state.model_mining_authorized_at_cut(id, daa, cut));
        classes.push((id, row["label"].as_str().unwrap(), models.iter().any(|m| m.0 == id)));
    }
    assert_eq!((seen.len(), classes.iter().filter(|m| m.2).count()), (7, 3));
    // A historical market needs holder and claim pages before genesis authorization.
    // Exercise the real scheduler on synthetic empty successors. Hold the observed
    // timestamp, bits and subsidy fixed. No chain timing or block validity is inferred.
    let mut current = restored.clone();
    let mut steps = vec![];
    let mut authorized = vec![];
    for step in 0..=64u64 {
        let at = daa + step;
        let mut pending = vec![];
        let mut active = vec![];
        for &(id, label, genesis) in &classes {
            let waiting = current.moe3_legacy_market_pending(id);
            let ready = current.moe3_legacy_market_migrated(id);
            assert_eq!((waiting as u8) + (ready as u8), genesis as u8);
            assert_eq!(current.moe3_market(id).is_some(), ready);
            assert_eq!(current.model_mining_authorized_at_cut(id, at, cut), ready);
            if waiting {
                pending.push(label);
            }
            if ready {
                active.push(label);
            }
        }
        assert!(authorized.iter().all(|m| active.contains(m)));
        authorized = active;
        if step == 0 || step == 64 || steps.last().is_none_or(|v: &Value| v["authorized"] != authorized.len()) {
            steps.push(json!({"step":step,"pending":pending.len(),"authorized":authorized.len()}));
        }
        if pending.is_empty() || step == 64 {
            break;
        }
        let block = Hash64::from_bytes(sha2::Sha512::digest(format!("MISAKA/offline/market/{step}")).into());
        let next = PalwBlockContextV2 { block, daa_score: at + 1, blue_score: point.blue_score + step + 1, ..point };
        let (after, diff) = testnet12_mad2_fold::fold(&params, &current, &next, &data["headers"][1], &[], None).unwrap();
        let reloaded = cold(&params, &encode(&after), after.state_root());
        assert_eq!(reloaded.mad2_admission_authority(), Some(receipt));
        let undo = revert_delta_v2(&reloaded, &diff, &bundle.state).unwrap();
        assert!(encode(&undo) == encode(&current));
        assert!(encode(&apply_delta_v2(&undo, &diff, &bundle.state).unwrap()) == encode(&reloaded));
        current = reloaded;
    }
    // Compare obligations with a second, later, real parent. It is never an input
    // to the enrollment trial and cannot be used to change the origin of the pair.
    let meta = read(later.join("data.json")).unwrap();
    check(&meta, "6b7f952ea100c93d0efc519bee8223b4e692834b3a9146526c1590f16acb99e1");
    let meta: Value = serde_json::from_slice(&meta).unwrap();
    let tip = native_header(&meta["headers"][1]);
    let parent = native_header(&meta["headers"][0]);
    assert!(tip.direct_parents().contains(&parent.hash));
    assert_eq!((parent.daa_score, tip.daa_score), (32165, 32166));
    assert_eq!(meta["carriage"]["parent"], json!(parent.hash));
    let snapshot = read(later.join("car-0.bin")).unwrap();
    check(&snapshot, meta["carriage"]["sha256"].as_str().unwrap());
    for i in 1..4 {
        assert!(read(later.join(format!("car-{i}.bin"))).unwrap() == snapshot);
    }
    let live = cold(&params, &snapshot, tip.palw_state_root);
    assert_eq!(live.last_point().unwrap().block, parent.hash);
    assert!(live.mad2_admission_authority().is_none());
    assert!(classes.iter().all(|(id, _, _)| !live.model_mining_authorized_at_cut(*id, parent.daa_score, cut)));
    use kaspa_consensus_core::palw_audit_door_v1::{palw_audit_on_turn_v1, palw_capacity_audit_candidates_v1};
    let mut eligible = std::collections::BTreeMap::new();
    for operator in bundle.state.capacity_audit_operators() {
        for candidate in palw_capacity_audit_candidates_v1(&live, &bundle.state, operator) {
            assert!(!candidate.receipted.contains(operator));
            if palw_audit_on_turn_v1(&candidate, operator, parent.daa_score) {
                eligible.entry(candidate.claim_id).or_insert_with(Vec::new).push(operator.0);
            }
        }
    }
    let mut blocked = vec![];
    for &(id, label, genesis) in &classes {
        if !genesis || authorized.contains(&label) {
            continue;
        }
        assert!(current.moe3_legacy_market_pending(id));
        let keys = |s: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| {
            s.claims_iter().filter(|(_, c)| c.can_change_legacy_reserve(id)).map(|(k, _)| *k).collect::<BTreeSet<_>>()
        };
        assert_eq!(keys(&state), keys(&current));
        assert_eq!(keys(&state), keys(&live));
        let mut claims = vec![];
        for (key, c) in current.claims_iter().filter(|(_, c)| c.can_change_legacy_reserve(id)) {
            let original = state.claim(key).unwrap();
            assert!(original.can_change_legacy_reserve(id));
            assert_eq!(original.escrowed_reward, c.escrowed_reward);
            let actual = live.claim(key).unwrap();
            assert_eq!(actual.phase, original.phase);
            assert_eq!(actual.phase, c.phase);
            assert_eq!(actual.escrowed_reward, c.escrowed_reward);
            let on_turn = eligible.get(key).map_or(&[][..], Vec::as_slice);
            let overlap = on_turn.iter().filter(|out| bonds.contains(out)).count();
            assert_eq!(on_turn.iter().map(|o| (o.transaction_id, o.index)).collect::<BTreeSet<_>>().len(), on_turn.len());
            let phase = format!("{:?}", actual.phase);
            use kaspa_consensus_core::palw_audit_door_v1::{palw_capacity_awaits_audit_v1, palw_capacity_claim_k_aud_v1};
            let audit = live.audit_status_of_v1(key);
            let waits = palw_capacity_awaits_audit_v1(&bundle.state, actual, audit);
            let required = waits.then(|| palw_capacity_claim_k_aud_v1(&bundle.state, actual));
            let deadline = live.deadline_of(key);
            claims.push(json!({"claim":key,"acceptedDaa":c.accepted_daa,"escrowSompi":c.escrowed_reward,
                "onTurn":on_turn.len(),"overlapWithFourServiceBonds":overlap,"deadline":deadline,"openCourts":live.open_courts_of(key),"awaitsAudit":waits,
                "auditThresholdIfWaiting":required,"auditReceipts":audit.map_or(0,|a|a.receipts.len()),
                "legacyDispute":live.palw_legacy_dispute_holds_v1(key),"execHold":live.exec_v2_holds_final_v1(key),
                "phase":phase.split_whitespace().next().unwrap()}));
        }
        assert!(!claims.is_empty(), "pending without legacy liability on {label}");
        blocked.push(json!({"label":label,"claims":claims}));
    }
    assert_eq!(authorized.len() + blocked.len(), 3);
    let bytes = borsh::to_vec(&delta).unwrap();
    let delta: PalwStateDeltaV2 = borsh::from_slice(&bytes).unwrap();
    let back = revert_delta_v2(&restored, &delta, &bundle.state).unwrap();
    assert!(encode(&back) == encode(&state));
    let replay = apply_delta_v2(&back, &delta, &bundle.state).unwrap();
    assert!(encode(&replay) == encode(&restored));
    assert!(apply_delta_v2(&restored, &delta, &bundle.state).is_err());
    assert!(revert_delta_v2(&observed, &delta, &bundle.state).is_err());
    println!(
        "{}",
        json!({"offlineOnly":true,"unsignedOpening":opening,"fullBlockValidation":false,"broadcast":false,
        "parentDaa":state.last_point().unwrap().daa_score,"fundingReadDaa":data["coins"]["virtualDaa"],
        "peers":4,"baselineExact":true,"feeSignatures":2,"feesSompi":[489762,721562],
        "owners":4,"exposureEach":profile.service_bond_sompi,"releaseDaa":36197+profile.evidence_window_daa,
        "deadlineExclusive":36197,"before":0,"laterParentDaa":parent.daa_score,"laterChild":tip.hash,"laterAuthorized":0,"blocked":blocked,"migrationSteps":steps,"trialAuthorizedAfterMigration":authorized,"models":7,
        "trialRoot":restored.state_root(),"deltaEntries":delta.entries.len(),"deltaSha256":format!("{:x}",Sha256::digest(&bytes)),
        "coldUndoRedo":true,"resendAuthorized":false})
    );
}
