//! Offline decision-to-market exercise. The four new fixture bonds are
//! transition inputs, not accepted UTXOs. Test roles and signatures never
//! leave the process. This does not modify a public handoff or sign for it.
#[path = "testnet12_mad2_capital_replay.rs"]
mod allocation;
#[path = "testnet12_mad2_second_model.rs"]
mod second;
use super::{
    testnet12_mad2_fold::fold,
    testnet12_mad2_native::{cold, encode},
};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBlockContextV2 as Point, PalwBondKeyV2, PalwChainStateV2 as State, PalwConsensusObjectV2 as Obj,
        Qf1TerminalUpdate as Update, apply_delta_v2, revert_delta_v2,
    },
    palw_tb1::{bootstrap::Tb1BootstrapPlan, mad2_admission as admission, mad2_authority as auth, mad2_first},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use libcrux_ml_dsa::ml_dsa_87 as dsa;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};

fn label(role: &str, id: u8) -> Hash64 {
    Hash64::from_bytes(Sha512::digest(format!("MISAKA/offline/MAD2/decision-trial/v1/{role}/{id}")).into())
}

fn carrier(payload: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

fn next(s: &State, block: Hash64) -> Point {
    let p = *s.last_point().unwrap();
    Point { block, daa_score: p.daa_score + 1, blue_score: p.blue_score + 1, ..p }
}

fn step(params: &Params, header: &Value, state: &State, point: &Point, objects: &[Obj], update: Option<Update>) -> State {
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let (after, delta) = fold(params, state, point, header, objects, update).unwrap();
    let restored = cold(params, &encode(&after), after.state_root());
    let parent = revert_delta_v2(&restored, &delta, &bundle.state).unwrap();
    assert!(encode(state) == encode(&parent));
    let redo = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
    assert!(encode(&redo) == encode(&restored));
    assert!(apply_delta_v2(&restored, &delta, &bundle.state).is_err());
    restored
}

pub(super) fn run(
    params: &Params,
    header: &Value,
    state: &State,
    opening: &Value,
    genesis: &[(Hash64, Hash64)],
    capital: bool,
    two_models: bool,
) -> Value {
    let public = palw_network_domain_v2_for(b"testnet-12", Some(params.genesis.hash)).as_bytes();
    assert!(state.mad2_admission_authority().is_none());
    let root = state.state_root();
    let cut = params.palw_current_protocol_cut();
    let mut cases = Vec::new();
    let branches = if two_models { 2u8..6 } else { 0u8..2 };
    for branch in branches {
        let network = label("network", branch).as_bytes();
        assert_ne!(network, public);
        let seed = |id: u8| -> [u8; 32] { label("test-key", id + 32 * branch).as_byte_slice()[..32].try_into().unwrap() };
        let keys = (0..24).map(|i| dsa::generate_key_pair(seed(i))).collect::<Vec<_>>();
        let key = |i: usize| keys[i].verification_key.as_slice();
        let bonds: Vec<_> = (0..4).map(|i| PalwBondKeyV2(TransactionOutpoint::new(label("bond", branch), i))).collect();
        let collateral = 100 * mad2_first::BOND;
        let objects = bonds
            .iter()
            .enumerate()
            .map(|(i, &bond)| Obj::BondRegistered {
                bond,
                pubkey: key(i).to_vec(),
                operator_pubkey: key(4 + i).to_vec(),
                collateral,
                payout_payload: label("payout", i as u8 + branch * 4),
                capable_classes: Default::default(),
                signature: vec![],
            })
            .collect::<Vec<_>>();
        let bonded = step(params, header, state, &next(state, label("registered", branch)), &objects, None);
        for bond in &bonds {
            assert_eq!(bonded.bond(bond).unwrap().collateral, collateral);
        }
        let registration = next(&bonded, label("authority", branch));
        let at = registration.daa_score;
        let actual = mad2_first::enrollment_profile(params, &bonded, at).unwrap().unwrap();
        let mut profile = actual;
        let epoch = 7;
        let ballot_keys = (8..12).map(|i| dsa::MLDSA87VerificationKey::new(key(i).try_into().unwrap())).collect::<Vec<_>>();
        let terms = auth::assignment_terms(profile.policy_id, 1, epoch, 1, &ballot_keys).unwrap();
        let plan = Tb1BootstrapPlan {
            isolation: auth::assignment_digest(&terms),
            holder_keys: std::array::from_fn(|i| key(20 + i).try_into().unwrap()),
            exchange_blue: 2,
            complaint_blue: 4,
            reveal_blue: 6,
            consistent_blue: 8,
            ready_blue: 10,
            rounds: [[16, 20, 25], [32, 36, 41]],
        };
        plan.rounds(network).unwrap();
        profile.admission_plan = plan.id();
        profile.safety_assignment = admission::control::assignment(epoch, 1, (12..16).map(key)).unwrap();
        profile.resume_assignment = admission::control::assignment(epoch, 1, (16..20).map(key)).unwrap();
        assert_ne!(actual.admission_plan, profile.admission_plan);
        let enrollment = carrier(auth::enrollment_payload(&plan, &terms).unwrap());
        let (marker, policy, version) = auth::assigned_enrollment(std::slice::from_ref(&enrollment), plan.id(), network).unwrap();
        let authority = auth::AdmissionAuthorityReceipt { block: registration.block, marker, policy, version };
        let mut consent = auth::BOND_CONSENT_TAG.to_vec();
        for (i, bond) in bonds.iter().enumerate() {
            let msg =
                auth::bond_consent_message(profile, network, marker, i as u64, bond, key(8 + i), key(12 + i), key(16 + i)).unwrap();
            let sig = dsa::sign(&keys[i].signing_key, &msg, auth::BOND_CONSENT_DOMAIN, seed(24 + i as u8)).unwrap();
            consent.extend(borsh::to_vec(bond).unwrap());
            consent.extend_from_slice(key(12 + i));
            consent.extend_from_slice(key(16 + i));
            consent.extend_from_slice(sig.as_slice());
        }
        let pair = [enrollment, carrier(consent)];
        let available = |out: &TransactionOutpoint| bonds.contains(&PalwBondKeyV2(*out)).then_some(collateral);
        assert!(auth::funded_roster(&pair, actual, public, authority, &bonded, at, available).is_none());
        assert!(auth::funded_roster(&pair, profile, public, authority, &bonded, at, available).is_none());
        let funded = auth::funded_roster(&pair, profile, network, authority, &bonded, at, available).unwrap();
        let update = Update::CommonAuthority { receipt: authority, funded: Some(funded), genesis_models: genesis.to_vec() };
        let enrolled = step(params, header, &bonded, &registration, &[], Some(update));
        assert_eq!(enrolled.mad2_admission_authority(), Some(authority));
        let mut enrolled = enrolled;
        let mut decisions = Vec::new();
        let mut disclosures = Vec::new();
        let mut previous: Option<Vec<u8>> = None;
        for index in 0..=u8::from(two_models) {
            let yes = if index == 0 { branch % 2 == 1 } else { branch >= 4 };
            let identity = branch + index * 8;
            let start = next(&enrolled, label("opening", identity));
            let mut proposal = if index == 1 {
                second::packets(params, &enrolled, branch)
            } else {
                opening["payloads"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| {
                        let s = v.as_str().unwrap();
                        let mut bytes = vec![0; s.len() / 2];
                        faster_hex::hex_decode(s.as_bytes(), &mut bytes).unwrap();
                        carrier(bytes)
                    })
                    .collect::<Vec<_>>()
            };
            let mut offer = admission::opening(&proposal, authority, start.daa_score).unwrap();
            if index == 0 {
                offer.proposal_id = label("offer", branch);
            }
            proposal[0] = carrier(offer.evidence_payload().unwrap());
            let model = offer.model;
            assert_eq!(offer.deadline_exclusive, 36197);
            assert_eq!(offer.generation, 1);
            let apply =
                |s: &State, txs: &[Transaction], domain, daa| s.common_admission_update(txs, domain, daa, params, |_, _| false);
            let (commitment, update) = apply(&enrolled, &proposal, network, start.daa_score).unwrap();
            assert_eq!(commitment, offer.commitment(authority));
            if index == 1 {
                let mut other = proposal.clone();
                let first = opening["payloads"][1].as_str().unwrap();
                let mut wire = vec![0; first.len() / 2];
                faster_hex::hex_decode(first.as_bytes(), &mut wire).unwrap();
                other[1] = carrier(wire);
                assert!(apply(&enrolled, &other, network, start.daa_score).is_none());
            }
            let pending = step(params, header, &enrolled, &start, &[], Some(update));
            let anchor = start.block;
            assert_eq!(pending.common_admission_pending(anchor, start.daa_score), Some(offer));
            assert!(pending.moe3_market(model).is_none());
            assert!(!pending.model_mining_authorized_at_cut(model, start.daa_score, cut));
            let point = next(&pending, label("decision", identity));
            let daa = point.daa_score;
            let mut ballot = admission::QUORUM_TAG.to_vec();
            ballot.extend(epoch.to_be_bytes());
            ballot.extend(1u32.to_be_bytes());
            for i in 8..12 {
                ballot.extend_from_slice(key(i));
            }
            let offset = ballot.len();
            ballot.extend_from_slice(anchor.as_byte_slice());
            ballot.push(yes.into());
            let message = admission::ballot(commitment, anchor, yes);
            for i in 0..3u32 {
                let sig = dsa::sign(
                    &keys[8 + i as usize].signing_key,
                    &message,
                    admission::SIGN_DOMAIN,
                    if index == 0 {
                        seed(28 + i as u8)
                    } else {
                        label("135M-randomness", branch * 4 + i as u8).as_byte_slice()[..32].try_into().unwrap()
                    },
                )
                .unwrap();
                ballot.extend(i.to_be_bytes());
                ballot.extend_from_slice(sig.as_slice());
                if i < 2 {
                    assert!(apply(&pending, &[carrier(ballot.clone())], network, daa).is_none());
                }
            }
            if let Some(mut old) = previous.take() {
                assert!(apply(&pending, &[carrier(old.clone())], network, daa).is_none());
                old[offset..offset + 65].copy_from_slice(&ballot[offset..offset + 65]);
                assert!(apply(&pending, &[carrier(old)], network, daa).is_none());
            }
            if two_models && index == 0 {
                previous = Some(ballot.clone());
            }
            let votes = [carrier(ballot)];
            assert!(apply(&pending, &votes, public, daa).is_none());
            assert!(apply(&pending, &votes, network, offer.deadline_exclusive).is_none());
            let (marker, decision) = apply(&pending, &votes, network, daa).unwrap();
            assert!(matches!(&decision,Update::CommonDecision(d) if d.yes==yes && d.proposal==offer && d.marker==marker));
            let resolved = step(params, header, &pending, &point, &[], Some(decision));
            assert!(resolved.common_admission_pending(anchor, daa).is_none());
            assert!(apply(&resolved, &votes, network, daa + 1).is_none());
            let receipt = resolved.common_admission_decision(point.block).unwrap();
            assert_eq!((receipt.anchor, receipt.yes, receipt.proposal), (anchor, yes, offer));
            for slot in 0..4 {
                let duty = resolved.mad2_ballot_duty(anchor, slot).unwrap();
                assert_eq!(duty.yes_signature.is_some(), slot < 3 && yes);
                assert_eq!(duty.no_signature.is_some(), slot < 3 && !yes);
                let signed = resolved.mad2_signed_admission_vote(point.block, slot);
                assert_eq!(signed.is_some(), slot < 3);
                if let Some(signed) = signed {
                    assert_eq!(signed.authority(), authority);
                    assert_eq!(signed.decision(), &receipt);
                    assert_eq!(signed.signature(), duty.yes_signature.or(duty.no_signature).unwrap().as_slice());
                }
                assert_eq!(resolved.mad2_service_seat(registration.block, slot), enrolled.mad2_service_seat(registration.block, slot));
            }
            assert_eq!(resolved.model_evidence_deadline(anchor), Some(offer.deadline_exclusive + 64));
            assert!(!resolved.moe3_legacy_market_pending(model));
            assert_eq!(resolved.moe3_market(model).is_some(), yes);
            assert_eq!(resolved.model_mining_authorized_at_cut(model, daa + 1, cut), yes);
            assert_eq!(resolved.effective_admission_receipt_at_cut(model, daa + 1, cut), yes.then_some((point.block, receipt)));
            let follow = next(&resolved, label("child", identity));
            let tip = step(params, header, &resolved, &follow, &[], None);
            assert_eq!(tip.moe3_market(model), resolved.moe3_market(model));
            assert_eq!(tip.model_mining_authorized_at_cut(model, follow.daa_score, cut), yes);
            let view = allocation::status(params, &tip, model);
            assert_eq!(view["model"]["miningAuthorized"], yes);
            assert_eq!(view["model"]["marketExists"], yes);
            assert_eq!(view["model"]["latestDecision"]["yes"], yes);
            assert_eq!(view["model"]["latestDecision"]["block"], json!(point.block));
            assert_eq!(view["model"]["effectiveAdmissionYes"], if yes { json!(true) } else { Value::Null });
            decisions.push((model, point.block, yes));
            disclosures.push(proposal[1].payload.strip_prefix(admission::registration::HEX64_TAG.as_slice()).unwrap().to_vec());
            if two_models {
                enrolled = tip;
                continue;
            }
            let projection = if yes && capital {
                allocation::exercise(params, header, &tip, model, Hash64::from_bytes(network))
            } else {
                Value::Null
            };
            cases.push(json!({"yes":yes,"ballots":3,"seats":4,"decisionDaa":daa,"firstChildDaa":follow.daa_score,
            "authorized":tip.model_mining_authorized_at_cut(model,follow.daa_score,cut),
            "status":view,"capital":projection,"market":tip.moe3_market(model).is_some(),"stateRoot":tip.state_root(),
            "retainedSignatures":3,"deadlineExclusive":offer.deadline_exclusive,"evidenceUntil":tip.model_evidence_deadline(anchor)}));
        }
        if two_models {
            cases.push(second::review(params, state, &enrolled, &decisions, &disclosures));
        }
    }
    assert_eq!(state.state_root(), root);
    if two_models {
        return json!({"cases":cases,"sourceRootUnchanged":true,"publicRosterUsedForSigning":false,"coldUndoRedoPerBranch":8,
            "misboundDisclosureRejected":true,"replayedFirstBallotRejected":true,"retargetedFirstBallotRejected":true,
            "scope":"Isolated 1.7B then 135M. Independent test roster per scenario. Existing bond checks only, no UTXO, Job, public authorization or dispatch."});
    }
    assert!(state.mad2_admission_authority().is_none());
    json!({"cases":cases,"scope":"Isolated model governance ledger transitions on an in-memory fork. Synthetic bonds and committee assignments, no funded block, public votes or dispatch.",
          "sourceRootUnchanged":true,"coldUndoRedoPerBranch":5,"publicRosterUsedForSigning":false})
}
