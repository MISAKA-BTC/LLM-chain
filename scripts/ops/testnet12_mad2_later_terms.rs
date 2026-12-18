//! Compare owner and payment terms on later selected state. This module
//! cannot issue a packet. It never constructs a new transaction or envelope.
use super::*;
use kaspa_consensus_core::{config::params::Params, palw_tb1::mad2_profile::ModelGovernanceProfile};
use std::path::Path;

pub(super) fn review(
    params: &Params,
    initial: &Value,
    directory: &Path,
    txs: &[Transaction],
    models: &[(Hash64, Hash64)],
    original: auth::AdmissionAuthorityReceipt,
) -> Value {
    let bytes = read(directory.join("data.json")).unwrap();
    check(&bytes, "6364a302a958f3dd1bdf11f1a70cdc34ac5c8c0e4aff706474f18484503b540b");
    let capture: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(initial["peers"], capture["peers"]);
    assert_eq!(initial["coins"]["outpoints"], capture["coins"]["outpoints"]);
    let h: Vec<_> = capture["headers"].as_array().unwrap().iter().map(native_header).collect();
    assert_eq!(h.len(), 4);
    let current = &capture["selectedNow"];
    let coins = &capture["coins"];
    assert_eq!(coins["available"], true);
    assert_eq!(coins["sink"], json!(h[3].hash));
    assert_eq!(current["block"], coins["sink"]);
    assert_eq!(current["virtualDaa"], coins["virtualDaa"]);
    assert_eq!(capture["parents"], json!([h[3].hash]));
    assert_eq!(capture["transactionCounts"][1], 1);
    let audit: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-542.json")).unwrap();
    assert_eq!(audit["result"]["tip"], json!(h[1].hash));
    assert_eq!(audit["result"]["trail"]["matchedTransactions"], 0);
    assert_eq!(audit["resendAuthorized"], false);
    let stage = params.palw_mad2_first.unwrap();
    let end = stage.end().unwrap();
    assert_eq!(audit["deadlineExclusive"], end);
    assert_eq!(audit["originalDaa"], initial["point"]["daa"]);
    assert_eq!(audit["services"], 4);
    for (i, header) in h.iter().enumerate() {
        let branch = &capture["branch"][i];
        assert_eq!(branch["block"], json!(header.hash));
        assert_eq!(branch["daa"], header.daa_score);
        assert_eq!(branch["blue"], header.blue_score);
        assert_ne!(branch["block"], initial["point"]["block"]);
        if i > 0 {
            assert_eq!(branch["parent"], json!(h[i - 1].hash));
            assert!(header.direct_parents().contains(&h[i - 1].hash));
        }
    }
    let states: [_; 3] = std::array::from_fn(|i| {
        let car = &capture["carriages"][i];
        assert_eq!(car["parent"], json!(h[i].hash));
        assert_eq!(car["root"], json!(h[i + 1].palw_state_root));
        let bytes = read(directory.join(format!("car{i}-0.bin"))).unwrap();
        check(&bytes, car["sha256"].as_str().unwrap());
        assert_eq!(car["bytes"], bytes.len());
        for peer in 1..4 {
            assert!(read(directory.join(format!("car{i}-{peer}.bin"))).unwrap() == bytes);
        }
        let state = cold(params, &bytes, h[i + 1].palw_state_root);
        let pt = state.last_point().unwrap();
        assert_eq!((pt.block, pt.daa_score, pt.blue_score), (h[i].hash, h[i].daa_score, h[i].blue_score));
        state.check_mad2_first(Some(stage)).unwrap();
        assert!(state.mad2_admission_authority().is_none());
        state
    });
    assert_eq!(h[1].daa_score, h[2].daa_score);
    assert_ne!(h[1].hash, h[2].hash);
    // A child accepts transactions from the previous body. Counting the
    // child's own transactions misses the parent's readiness disclosure.
    use kaspa_consensus_core::{
        merkle::{calc_hash_merkle_root, chained_accepted_id_root},
        palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1,
        palw_lifecycle_objects_v2::palw_lifecycle_objects_from_accepted_txs_in_context_v2 as extract,
        palw_model_registry_v1::{PALW_SEAT_READINESS_V2_MLDSA87_CONTEXT, palw_seat_readiness_message_v2},
    };
    let network = palw_network_domain_v2_for(b"testnet-12", Some(params.genesis.hash));
    let bytes = read(directory.join("accepted.json")).unwrap();
    check(&bytes, "c463d0d4670235da08f7361126919eb0b53fc18abf67859d0fdda9cffd030898");
    let groups: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(groups.len(), 3);
    let accepted: Vec<Vec<Obj>> = groups
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let txs: Vec<Transaction> = row["txs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let rpc: kaspa_rpc_core::RpcTransaction = serde_json::from_value(v.clone()).unwrap();
                    let tx: Transaction = rpc.try_into().unwrap();
                    assert_eq!(json!(tx.id()), v["verboseData"]["transactionId"]);
                    assert_eq!(json!(hash(&tx)), v["verboseData"]["hash"]);
                    tx
                })
                .collect();
            assert_eq!(capture["transactionCounts"][i], txs.len());
            assert!(txs[0].is_coinbase());
            assert_eq!(calc_hash_merkle_root(txs.iter()), h[i].hash_merkle_root);
            let ids = txs.iter().map(Transaction::id).collect::<Vec<_>>();
            assert_eq!(row["accepted"]["acceptingBlockHash"], json!(h[i + 1].hash));
            assert_eq!(row["accepted"]["acceptedTransactionIds"], json!(ids));
            assert_eq!(chained_accepted_id_root(h[i].accepted_id_merkle_root, ids), h[i + 1].accepted_id_merkle_root);
            let parsed = extract(&txs, &params.palw_lifecycle_kind_fences_v1(), h[i + 1].daa_score);
            assert!(parsed.skipped.is_empty());
            assert_eq!(parsed.objects.len() + 1, txs.len());
            parsed
                .objects
                .into_iter()
                .zip(&txs[1..])
                .map(|(entry, tx)| {
                    assert_eq!(entry.carrier, tx.id());
                    let Obj::SeatReadinessProvedV2 { bond, class_id, span, proof, signature } = &entry.object else { panic!() };
                    let message = palw_seat_readiness_message_v2(network, &borsh::to_vec(bond).unwrap(), class_id, *span, proof);
                    let owner = &states[i].bond(bond).unwrap().pubkey;
                    assert!(palw_staged_verify_mldsa87_v1(
                        owner,
                        message.as_byte_slice(),
                        signature,
                        PALW_SEAT_READINESS_V2_MLDSA87_CONTEXT
                    ));
                    entry.object
                })
                .collect()
        })
        .collect();
    for i in 0..2 {
        let next = states[i + 1].last_point().unwrap();
        let (observed, _) =
            testnet12_mad2_fold::fold(params, &states[i], next, &capture["headers"][i + 1], &accepted[i], None).unwrap();
        assert!(encode(&observed) == encode(&states[i + 1]));
    }
    let parent = &states[0];
    let point = *states[1].last_point().unwrap();
    let fold = |ctx, update| testnet12_mad2_fold::fold(params, parent, ctx, &capture["headers"][1], &accepted[0], update);
    let (missing, _) = testnet12_mad2_fold::fold(params, parent, &point, &capture["headers"][1], &[], None).unwrap();
    assert_ne!(missing.state_root(), states[1].state_root());
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let network = network.as_bytes();
    let bonds = auth::consent_outpoints(&txs[1].payload).unwrap();
    let rows = coins["outpoints"].as_array().unwrap();
    let balance = |key: &TransactionOutpoint| bonds.iter().position(|b| b == key).map(|i| amount(&rows[i], *key));
    for (i, tx) in txs.iter().enumerate() {
        assert_eq!(audit["feesSompi"][i], fee(tx, &rows[i + 4]).unwrap());
    }
    let block = Hash64::from_bytes(sha2::Sha512::digest(b"MISAKA/offline/terms/32209").into());
    assert!(h.iter().all(|header| header.hash != block));
    let trial = PalwBlockContextV2 { block, ..point };
    let receipt = auth::AdmissionAuthorityReceipt { block, ..original };
    let profile = mad2_first::enrollment_profile(params, parent, point.daa_score).unwrap().unwrap();
    let at = point.daa_score;
    let valid = |p| auth::funded_roster(txs, p, network, receipt, parent, at, balance);
    for changed in [
        ModelGovernanceProfile { service_until_exclusive: end + 1, ..profile },
        ModelGovernanceProfile { evidence_window_daa: profile.evidence_window_daa + 1, ..profile },
        ModelGovernanceProfile { service_bond_sompi: profile.service_bond_sompi - 1, ..profile },
    ] {
        assert!(valid(changed).is_none());
    }
    for s in &states {
        let d = s.last_point().unwrap().daa_score.max(at);
        let p = mad2_first::enrollment_profile(params, s, d).unwrap().unwrap();
        assert!(auth::funded_roster(txs, p, network, receipt, s, d, balance).is_some());
        assert!(mad2_first::enrollment_profile(params, s, end).is_err());
    }
    let update = || {
        Some(Qf1TerminalUpdate::CommonAuthority { receipt, funded: Some(valid(profile).unwrap()), genesis_models: models.to_vec() })
    };
    let (post, delta) = fold(&trial, update()).unwrap();
    let stored = cold(params, &encode(&post), post.state_root());
    assert_eq!(stored.mad2_admission_authority(), Some(receipt));
    assert!(mad2_first::enrollment_profile(params, &stored, at).is_err());
    let duplicate = PalwBlockContextV2 {
        block: Hash64::from_bytes(sha2::Sha512::digest(b"MISAKA/offline/duplicate/32209").into()),
        ..*states[2].last_point().unwrap()
    };
    assert!(testnet12_mad2_fold::fold(params, &stored, &duplicate, &capture["headers"][2], &[], update()).is_err());
    for (i, key) in bonds.iter().enumerate() {
        let (_, bond, exposure, release) = stored.mad2_service_seat(block, i as u32).unwrap();
        assert_eq!(bond.0, *key);
        assert_eq!((exposure, release), (mad2_first::BOND, end + mad2_first::EVIDENCE));
        let before = parent.bmr1_source(bond).map_or(0, |b| b.reserved);
        assert_eq!(stored.bmr1_source(bond).unwrap().reserved, before + exposure);
    }
    let delta: PalwStateDeltaV2 = borsh::from_slice(&borsh::to_vec(&delta).unwrap()).unwrap();
    let undo = revert_delta_v2(&stored, &delta, &bundle.state).unwrap();
    assert!(encode(&undo) == encode(parent));
    assert!(encode(&apply_delta_v2(&undo, &delta, &bundle.state).unwrap()) == encode(&stored));
    assert!(encode(&fold(&point, None).unwrap().0) == encode(&states[1]));
    json!({"scope":"Offline PALW transition, unchanged transaction bytes. Later UTXO sample, no block validation, handoff, signature or broadcast.",
        "peers":4, "selectedDaa":current["daa"], "virtualDaa":current["virtualDaa"], "time":capture["timestamp"],
        "observedStates":h[..3].iter().map(|r| [r.daa_score, r.blue_score]).collect::<Vec<_>>(),
        "originalDaa":audit["originalDaa"],"pinnedParentMatches":false,"resendAuthorized":false,
        "ledgerTrialDaa":at,"owners":bonds.len(),"feesSompi":audit["feesSompi"],"exposureEach":profile.service_bond_sompi,
        "endExclusive":end,"releaseDaa":end+profile.evidence_window_daa,"changedTermsRejected":3,
        "duplicateRejected":true,"coldUndoRedo":true,"observedTransitionsMatched":2,"acceptedTransactions":6,"readinessSignatures":3,"missingReadinessChangesRoot":true})
}
