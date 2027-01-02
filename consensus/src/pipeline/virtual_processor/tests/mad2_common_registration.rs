use super::*;
use kaspa_consensus_core::{
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_model_market_v1::moe3::MarketAmounts,
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
    tx::Transaction,
};
use misaka_palw_remote::tb1_exposure::mad2_ballot::{AdmissionEnrollment, AdmissionRoster, AdmissionSignature, OpenProposal, Vote};

async fn publish(rig: &mut Rig, payloads: Vec<Vec<u8>>) -> Hash64 {
    let txs = stable_panel::evidence_transactions(rig, payloads);
    publish_transactions(rig, txs).await
}

async fn publish_transactions(rig: &mut Rig, txs: Vec<Transaction>) -> Hash64 {
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    let block = stable_panel::heartbeat_with_transactions(rig, miner, txs);
    let block = rig.take(block, "common model registration").await;
    if std::env::var_os("MISAKA_PRIVATE_LAUNCH_RETIREMENT_IBD").is_some() {
        tokio::time::timeout(Duration::from_secs(5), model_audit::await_pruning_capture(rig, block.header.pruning_point))
            .await
            .expect("the archival fixture captured the advertised pruning point");
    } else {
        await_certificate_fixture_checkpoint(rig, &block.header).await;
    }
    block.hash()
}

fn launch_float(rig: &Rig, card: usize, minimum: u64) -> (TransactionOutpoint, UtxoEntry) {
    use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;
    let state = rig.chain.tip_state().1;
    rig.api()
        .get_virtual_utxos(None, 1_000_000, false)
        .into_iter()
        .filter(|(point, entry)| {
            !entry.is_coinbase
                && entry.script_public_key == card_payout_spk(card)
                && entry.amount > minimum
                && state.bond(&PalwBondKeyV2(*point)).is_none()
        })
        .max_by_key(|(_, entry)| entry.amount)
        .expect("available unbonded carrier float")
}

async fn buy_launch_position(
    rig: &mut Rig,
    model: Hash64,
    creator: kaspa_consensus_core::palw_model_market_v1::moe3::trade::Creator,
) -> u128 {
    use kaspa_consensus_core::{
        palw_state_v2::moe3_order::{Order, Side},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutput},
    };
    let card = 6;
    let gross = 10_000_000;
    let fee = 2_000_000;
    let (_, state) = rig.chain.tip_state();
    let bond = rig.chain.bonds[card];
    let payer = state.bond(&bond).unwrap().payout_payload;
    let expected = state.moe3_market(model).unwrap().buy_atoms(gross, creator).unwrap();
    assert!(rig.config.params.moe3_burn_only_at(state.last_point().unwrap().daa_score));
    assert_eq!((expected.cash.burn, expected.cash.registrant, expected.cash.net), (gross / 20, 0, gross - gross / 20));
    let old = state.moe3_position_atoms(model, bond);
    let order = Order {
        genesis: rig.config.params.genesis.hash,
        model,
        bond: Some(bond),
        deadline: state.last_point().unwrap().daa_score + 8,
        side: Side::Buy { gross, min_atoms: expected.atoms, sink_index: 1 },
    };
    let (point, entry) = launch_float(rig, card, gross + fee);
    let mut tx = Transaction::new(
        crate::constants::TX_VERSION,
        vec![TransactionInput::new(point, vec![], 0, 1)],
        vec![
            TransactionOutput::new(entry.amount - gross - fee, card_payout_spk(card)),
            TransactionOutput::new(gross, order.sink(payer)),
        ],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        order.payload(),
    );
    sign_spend(&mut tx, entry, card, rig.config.params.storage_mass_parameter);
    publish_transactions(rig, vec![tx]).await;
    publish(rig, vec![]).await;
    let (_, state) = rig.chain.tip_state();
    assert_eq!(state.moe3_market(model), Some(expected.after));
    assert_eq!(state.moe3_position_atoms(model, bond), old + expected.atoms);
    old + expected.atoms
}

/// Fund the same signed BASE0 carrier as the RFC-0009 redemption fixture from
/// the selected ledger. Use this rig's native template clock, including its EVM head.
async fn open_launch_receipt(rig: &mut Rig, directory: &std::path::Path) -> Hash64 {
    use crate::pipeline::virtual_processor::tests::rfc9_v4_chain_e2e::{
        floor_backend, floor_lane_objects, signed_carrier, signed_floor_capture,
    };
    use kaspa_consensus_core::palw_state_v2::PalwClaimSourceV2;
    use kaspa_consensus_core::subnets::{SUBNETWORK_ID_PALW_FP_COMMITMENT, SUBNETWORK_ID_PALW_LIFECYCLE};
    let floor = rig.bundle.base_class_id;
    let backend = floor_backend(&rig.chain);
    let fund = |rig: &Rig, card: usize, subnet, bytes, fee| {
        signed_carrier(card, launch_float(rig, card, fee), subnet, bytes, fee, &rig.config)
    };
    let (tip, state) = rig.chain.tip_state();
    let derived = rig.config.params.palw_fp_derived_work_active_at(rig.chain.daa_of(tip));
    let frozen = rig.bundle.state.fp_certified_classes().is_some_and(|classes| classes.contains(&floor));
    let certified = state.fp_lane_certification(&floor).is_some();
    if (!frozen && !certified) || (derived && state.fp_work_profile_of(&floor).is_none()) {
        for (card, object, fee) in floor_lane_objects(&backend, floor, &[1, 0, 2, 4, 6, 7]) {
            if certified && !matches!(&object, kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2::ClassLaneCertified { .. }) {
                continue;
            }
            let bytes = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
            let carrier = fund(rig, card, SUBNETWORK_ID_PALW_LIFECYCLE, bytes, fee);
            let id = carrier.id();
            let block = publish_transactions(rig, vec![carrier]).await;
            assert!(rig.api().get_block(block).unwrap().transactions.iter().any(|tx| tx.id() == id));
            publish(rig, vec![]).await;
        }
    }
    let state = rig.chain.tip_state().1;
    assert!(frozen || state.fp_lane_certification(&floor).is_some());
    assert!(!derived || state.fp_work_profile_of(&floor).is_some());
    let (payload, material) = signed_floor_capture(&rig.chain, &backend);
    let id = kaspa_consensus_core::palw_freeprompt_v3::fp_claim_id_v3(&payload.commitment);
    std::fs::write(directory.join(format!("{id}.material")), material).unwrap();
    let carrier = fund(rig, 3, SUBNETWORK_ID_PALW_FP_COMMITMENT, borsh::to_vec(&payload).unwrap(), 50_000_000);
    let block = publish_transactions(rig, vec![carrier]).await;
    publish(rig, vec![]).await;
    let state = rig.chain.tip_state().1;
    let claim = state.claim(&id).unwrap_or_else(|| panic!("FP carrier in {block} did not open claim {id}"));
    assert!(matches!(&claim.source, PalwClaimSourceV2::FreePrompt { quanta, spent } if *quanta > 0 && spent.is_empty()));
    let delay = rig.bundle.panel.anchor_delay();
    let slot = claim.bind_base_daa() + delay;
    for _ in 0..4 * delay + 400 {
        let (tip, state) = rig.chain.tip_state();
        if state.panel(&id).is_some() || rig.chain.daa_of(tip) >= slot {
            break;
        }
        publish(rig, vec![]).await;
    }
    if rig.chain.tip_state().1.panel(&id).is_none() {
        assert!(rig.chain.daa_of(rig.chain.sink()) >= slot);
        let step = rig.config.params.target_time_per_block();
        let anchor = rig.chain.real_attempt(7, step).await;
        assert!(rig.chain.tip_state().1.claim(&anchor.claim).is_some());
    }
    assert!(rig.chain.tip_state().1.panel(&id).is_some(), "FP claim requires actual Panel duties");
    id
}

#[tokio::test]
async fn common_model_registration_creates_one_market_without_measurement() {
    check_common_model_registration(None).await;
}

#[tokio::test]
async fn common_model_registration_creates_one_market_with_measurement() {
    check_common_model_registration(Some(Hash64::from_u64_word(810))).await;
}

async fn check_common_model_registration(measurement_ref: Option<Hash64>) {
    use crate::pipeline::virtual_processor::tests::g14_registration_e2e::{
        common_registration_candidate, private_moe2::arm_private_registration,
    };
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let panel = native_fixture_panel_policy().0;
    let safety_keys = (0..4).map(|i| ml_dsa_87::generate_key_pair([191 + i; 32])).collect::<Vec<_>>();
    let safety = kaspa_consensus_core::palw_tb1::mad2_admission::control::assignment(
        1,
        1,
        safety_keys.iter().map(|k| k.verification_key.as_slice()),
    )
    .unwrap();
    let (plan, terms) = mad2_registered_qf1::enrollment_for_policy(0, safety);
    let wire = std::env::var_os("MISAKA_PRIVATE_LAUNCH_RETIREMENT_IBD").is_some();
    let mut parts = parts_custom(Some(FENCE), false, |params| {
        let base = params.genesis.clone();
        arm_private_registration(params, true);
        if wire {
            use kaspa_consensus_core::config::params::{ForkActivation, PALW_T12_G14_GATE_C_ATTESTOR_LIABILITY_ENTRY};
            (PALW_T12_G14_GATE_C_ATTESTOR_LIABILITY_ENTRY.set)(params, Some(ForkActivation::new(1)));
            params.palw_moe3_burn_only = Some(ForkActivation::new(1));
        }
        params.genesis =
            kaspa_consensus_core::palw_g14_gates_v1::palw_private_common_admission_genesis(&base, &plan, panel.id()).unwrap();
    });
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &parts.0.params.palw_consensus_mode else {
        unreachable!()
    };
    parts.1 = bundle.clone();
    if wire {
        assert!(std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").is_some(), "use the scratch volume sampler");
        parts.0.is_archival = true;
        parts.0.params.blockrate.finality_depth = 8;
        parts.0.params.blockrate.pruning_depth = 16;
    }
    let mut rig = Rig::new(&parts, 0x12_c522_0000);
    stable_panel::arm(&mut rig);
    while rig.chain.tip_state().1.last_point().unwrap().daa_score < 1 {
        publish(&mut rig, vec![]).await;
    }
    let enrolled = publish(&mut rig, vec![terms]).await;
    let (tip, state) = rig.chain.tip_state();
    let authority = state.mad2_admission_authority().unwrap();
    assert_eq!((tip, authority.block), (enrolled, enrolled));
    use kaspa_consensus_core::palw_tb1::mad2_admission::control::{self, Action, Control};
    let genesis_model = rig.bundle.base_class_id;
    let root = state.class(&genesis_model).unwrap().artifact_root;
    assert!(state.common_model_authorized(genesis_model));
    let mut stop = None;
    for sequence in 1..=2 {
        let (parent, before) = rig.chain.tip_state();
        let action =
            if sequence == 1 { Action::Stop { cause: Hash64::from_u64_word(911) } } else { Action::Release { stop: stop.unwrap() } };
        let control = Control {
            model: genesis_model,
            artifact: root,
            policy: authority.policy,
            version: authority.version,
            parent,
            predecessor: stop,
            sequence,
            deadline: before.last_point().unwrap().daa_score + 50,
            action,
        };
        let mut payload = control::TAG.to_vec();
        borsh::to_writer(&mut payload, &control).unwrap();
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&1u32.to_be_bytes());
        for key in &safety_keys {
            payload.extend_from_slice(key.verification_key.as_slice());
        }
        payload.extend_from_slice(parent.as_byte_slice());
        payload.push(1);
        let message = control.message(rig.domain.as_bytes(), safety);
        for (slot, key) in safety_keys[..3].iter().enumerate() {
            payload.extend_from_slice(&(slot as u32).to_be_bytes());
            payload.extend_from_slice(ml_dsa_87::sign(&key.signing_key, &message, control::SIGN_DOMAIN, [23; 32]).unwrap().as_slice());
        }
        stop = Some(publish(&mut rig, vec![payload]).await);
        assert_eq!(rig.chain.tip_state().1.common_model_authorized(genesis_model), sequence == 2);
    }
    let (artifact, norm) = prediction::artifact(&dir.path().join("candidate.palwtir"));
    let bound = prediction::bind(&artifact, norm);
    let identity = bound.identity();
    let daa = state.last_point().unwrap().daa_score;
    let object = common_registration_candidate(&parts, &state, artifact.class().unwrap(), identity.inventory, daa + 200);
    let request = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object: object.clone() }).unwrap();
    let proposal = AdmissionProposal {
        proposal_id: Hash64::from_u64_word(22),
        model: identity.class,
        artifact_root: identity.inventory,
        descriptor: identity.descriptor,
        registration_ref: registration::registration_ref(&object).unwrap(),
        readout: prediction::readout_metadata(norm, b"unit scale"),
        kernel_contract: registration::active_kernel(&rig.config.params, daa).unwrap(),
        measurement_ref,
        policy: authority.policy,
        policy_version: authority.version,
        generation: 1,
        deadline_exclusive: daa + 100,
    };
    let candidate = registration::candidate_payload(&object).unwrap();
    let keys = (0..4).map(|i| ml_dsa_87::generate_key_pair([170 + i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|p| p.verification_key.clone()).collect::<Vec<_>>();
    let chain = rig.config.params.net.to_string();
    let roster =
        AdmissionRoster { chain_id: &chain, genesis: rig.config.params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
    let enrollment = AdmissionEnrollment { accepting_block: enrolled, authorized_marker: authority.marker, max_roster: 4 };
    for wrong in [
        AdmissionProposal { kernel_contract: Hash64::default(), ..proposal },
        AdmissionProposal { deadline_exclusive: daa, ..proposal },
    ] {
        let attempted = publish(&mut rig, vec![wrong.evidence_payload().unwrap(), candidate.clone()]).await;
        assert!(OpenProposal::read_common(rig.api().as_ref(), &roster, &enrollment, &wrong, attempted).is_err());
        let (_, state) = rig.chain.tip_state();
        let accepted_daa = state.last_point().unwrap().daa_score;
        assert!(state.common_admission_pending(attempted, accepted_daa).is_none());
        assert!(state.common_admission_decision(attempted).is_none());
        assert!(state.class(&identity.class).is_none());
        assert!(state.moe3_market(identity.class).is_none());
        assert!(state.bmr1_registrant_lot(identity.class).is_none());
    }
    for (generation, decision) in [(1, Vote::No), (2, Vote::Yes), (3, Vote::Yes)] {
        let proposal = AdmissionProposal { generation, proposal_id: Hash64::from_u64_word(22 + generation), ..proposal };
        let anchor = publish(&mut rig, vec![proposal.evidence_payload().unwrap(), candidate.clone()]).await;
        let ballot = OpenProposal::read_common(rig.api().as_ref(), &roster, &enrollment, &proposal, anchor).unwrap();
        let signatures = keys[..3]
            .iter()
            .enumerate()
            .map(|(slot, key)| ballot.sign_vote(rig.api().as_ref(), dir.path(), slot as u32, key, decision, [64; 32]).unwrap())
            .collect::<Vec<_>>();
        let rows =
            signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
        assert!(ballot.assigned_quorum_payload(decision, &rows[..2]).is_err());
        let quorum = ballot.assigned_quorum_payload(decision, &rows).unwrap();
        if generation == 2 {
            let mut below_quorum = quorum.clone();
            below_quorum.truncate(below_quorum.len() - size_of::<u32>() - rows[2].signature.as_slice().len());
            let attempted = publish(&mut rig, vec![below_quorum]).await;
            let (_, state) = rig.chain.tip_state();
            assert!(state.common_admission_decision(attempted).is_none());
            assert!(state.moe3_market(identity.class).is_none());
            assert!(state.class(&identity.class).is_none());
        }
        let block = publish(&mut rig, vec![quorum]).await;
        assert_eq!(ballot.read_quorum(rig.api().as_ref(), block, block, decision, &rows).unwrap(), decision);
        if generation == 3 {
            let (_, state) = rig.chain.tip_state();
            assert_eq!(state.effective_common_admission(identity.class).unwrap().proposal, proposal);
            assert_eq!(state.moe3_market(identity.class), Some(MarketAmounts::at_registration()));
            let lot = state.bmr1_registrant_lot(identity.class).unwrap();
            assert_eq!(state.bmr1_source(lot.funding).unwrap().sequence, lot.index);
            assert_eq!(state.bmr1_retirement_lot_scope(identity.class, 1).unwrap().count, 1);
            continue;
        }
        let txs = stable_panel::evidence_transactions(&rig, [request.clone()]);
        let competitor = (generation == 2 && measurement_ref.is_some()).then(|| {
            let path = dir.path().join("before-registration");
            rig.api().checkpoint_database(&path);
            let branch = stable_panel::reopen_checkpoint(&rig.config, &path);
            let peer = mad2_registered_qf1::resume_burn_peer(&rig, branch);
            let outpoint = txs[0].inputs[0].previous_outpoint;
            let entry = peer.api().get_virtual_utxo_entry(outpoint).unwrap();
            let spend = stable_panel::evidence_change_spend(&peer, (outpoint, entry), b"competing fixture spend".to_vec());
            (peer, spend)
        });
        publish_transactions(&mut rig, txs).await;
        let (_, prior) = rig.chain.tip_state();
        let effect = publish(&mut rig, vec![]).await;
        let (_, after) = rig.chain.tip_state();
        let approved = decision == Vote::Yes;
        assert_eq!(after.class(&identity.class).is_some(), approved);
        assert_eq!(after.moe3_market(identity.class), approved.then(MarketAmounts::at_registration));
        let lot = after.bmr1_registrant_lot(identity.class);
        assert_eq!(lot.is_some(), approved);
        if approved {
            let lot = lot.unwrap();
            let bond = after.class(&identity.class).unwrap().registrant_bond.unwrap();
            assert_eq!(lot.funding, bond);
            assert_eq!(lot.owner, after.bond(&bond).unwrap().operator_id);
            assert_eq!(lot.purpose, kaspa_consensus_core::palw_bmr1::Purpose::Registrant);
            assert_eq!(lot.remaining, rig.bundle.state.registration_exposure_sompi());
            assert!(lot.held);
            assert_eq!(after.bmr1_source(bond).unwrap().reserved, lot.remaining);
            assert_eq!(after.effective_common_admission(identity.class).unwrap().proposal, proposal);
            let (_, delta) = rig.vp().palw_state_v2_store.read().delta_of(effect).unwrap();
            let restored = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&after, &delta, &rig.bundle.state).unwrap();
            assert_eq!(restored.state_root(), prior.state_root());
            assert!(restored.moe3_market(identity.class).is_none());
            assert!(restored.bmr1_registrant_lot(identity.class).is_none());
            let path = dir.path().join("accepted");
            rig.api().checkpoint_database(&path);
            let cold = stable_panel::reopen_checkpoint(&rig.config, &path);
            let (_, reopened) = cold.virtual_processor().palw_v2_reader_state(&rig.bundle.state).unwrap().unwrap();
            assert_eq!(reopened.state_root(), after.state_root());
            assert_eq!(reopened.bmr1_registrant_lot(identity.class), Some(lot));
            if let Some((mut fork, spend)) = competitor {
                let mut receiver = mad2_registered_qf1::resume_burn_peer(&rig, cold);
                let competing = [
                    publish_transactions(&mut fork, vec![spend]).await,
                    publish(&mut fork, vec![]).await,
                    publish(&mut fork, vec![]).await,
                ];
                for hash in competing {
                    stable_panel::arrive(&mut receiver, fork.api().get_block(hash).unwrap(), "switch off the registration branch")
                        .await;
                }
                let (head, reverted) = receiver.chain.tip_state();
                assert_eq!(head, fork.chain.sink());
                assert_eq!(reverted.state_root(), fork.chain.tip_state().1.state_root());
                assert!(reverted.class(&identity.class).is_none());
                assert!(reverted.moe3_market(identity.class).is_none());
                assert!(reverted.bmr1_registrant_lot(identity.class).is_none());
                for _ in 0..2 {
                    let hash = publish(&mut rig, vec![]).await;
                    stable_panel::arrive(&mut receiver, rig.api().get_block(hash).unwrap(), "restore the registration branch").await;
                }
                let (head, reapplied) = receiver.chain.tip_state();
                assert_eq!(head, rig.chain.sink());
                assert_eq!(reapplied.state_root(), rig.chain.tip_state().1.state_root());
                assert_eq!(reapplied.moe3_market(identity.class), after.moe3_market(identity.class));
                assert_eq!(reapplied.bmr1_registrant_lot(identity.class), Some(lot));
                assert_eq!(reapplied.effective_common_admission(identity.class).unwrap().proposal, proposal);
                eprintln!("MAD2 selected branch restored at {head}, state root {}", reapplied.state_root());
            }
        }
    }

    use kaspa_consensus_core::palw_tb1::mad2_admission::review;
    let mut predecessor = None;
    let mut deadline = 0;
    for (step, model, artifact, sequence) in
        [(1, identity.class, identity.inventory, 1), (2, identity.class, identity.inventory, 2), (3, genesis_model, root, 1)]
    {
        let (parent, before) = rig.chain.tip_state();
        let now = before.last_point().unwrap().daa_score;
        let action = if sequence == 2 {
            review::Action::Reject { opening: predecessor.unwrap() }
        } else {
            deadline = now + if step == 3 { 4 } else { 40 };
            review::Action::Open
        };
        let terms = review::Terms {
            action,
            model,
            artifact,
            case_id: Hash64::from_u64_word(if step == 3 { 802 } else { 801 }),
            parent,
            predecessor: if sequence == 1 { None } else { predecessor },
            sequence,
            deadline,
        };
        let signatures = keys[..3]
            .iter()
            .map(|key| {
                ml_dsa_87::sign(&key.signing_key, &terms.message(rig.domain.as_bytes(), authority), action.domain(), [24; 32]).unwrap()
            })
            .collect::<Vec<_>>();
        let rows = signatures
            .iter()
            .enumerate()
            .map(|(slot, signature)| AdmissionSignature { slot: slot as u32, signature })
            .collect::<Vec<_>>();
        assert!(roster.retirement_review_payload(rig.api().as_ref(), &enrollment, &terms, &rows[..2]).is_err());
        let payload = roster.retirement_review_payload(rig.api().as_ref(), &enrollment, &terms, &rows).unwrap();
        let block = publish(&mut rig, vec![payload]).await;
        let (_, after) = rig.chain.tip_state();
        assert_eq!(after.retirement_review(model), Some(review::Record { terms, block }));
        let assets = after.bmr1_opening_assets(terms.case_id).unwrap();
        let current = rig.api().palw_bmr1_review_collateral(block, terms.case_id).unwrap();
        assert!(rig.api().palw_bmr1_review_collateral(parent, terms.case_id).is_err());
        if terms.action == review::Action::Open {
            assert_eq!(assets.review, review::Record { terms, block });
            let scope = current.as_ref().unwrap();
            use kaspa_consensus_core::palw_tb1::mad2_admission::retirement::{Ballot, SIGN_DOMAIN};
            let ballot = Ballot::from_review(roster.genesis, scope).unwrap();
            assert_eq!((ballot.parent, ballot.state_root, ballot.opening), (block, after.state_root(), block));
            assert!(roster.model_retirement_payload(rig.api().as_ref(), &enrollment, terms.case_id, &rows).is_err());
            let signed: Vec<_> = keys[..3]
                .iter()
                .map(|k| {
                    ml_dsa_87::sign(&k.signing_key, &ballot.message(rig.domain.as_bytes(), authority), SIGN_DOMAIN, [42; 32]).unwrap()
                })
                .collect();
            let retire_rows: Vec<_> =
                signed.iter().enumerate().map(|(slot, signature)| AdmissionSignature { slot: slot as u32, signature }).collect();
            let assemble = |rows: &[AdmissionSignature<'_>]| {
                roster.model_retirement_payload(rig.api().as_ref(), &enrollment, terms.case_id, rows)
            };
            assert!(assemble(&retire_rows[..2]).is_err());
            let txs = [Transaction::new(
                0,
                vec![],
                vec![],
                0,
                kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                assemble(&retire_rows).unwrap(),
            )];
            let verify = |ballot: Ballot, daa| ballot.verify(&txs, rig.domain.as_bytes(), authority, daa);
            let marker = verify(ballot, scope.parent_daa).unwrap();
            let unspent = |point: &kaspa_consensus_core::tx::TransactionOutpoint| {
                rig.api().get_virtual_utxo_entry(*point).map(|entry| entry.amount)
            };
            let selected = |state, daa| {
                kaspa_consensus_core::palw_tb1::mad2_admission::retirement::verify_selected(
                    state,
                    &rig.config.params,
                    rig.domain.as_bytes(),
                    daa,
                    &txs,
                    unspent,
                )
            };
            assert_eq!(selected(&after, scope.parent_daa), Some((ballot, marker)));
            assert!(selected(&before, scope.parent_daa).is_none());
            assert!(selected(&after, deadline).is_none());
            assert!(verify(ballot, deadline).is_none());
            let mut mixed = txs.to_vec();
            mixed.push(Transaction::new(
                0,
                vec![],
                vec![],
                0,
                kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                review::TAG.to_vec(),
            ));
            assert!(ballot.verify(&mixed, rig.domain.as_bytes(), authority, scope.parent_daa).is_none());
            assert!(verify(Ballot { state_root: before.state_root(), ..ballot }, scope.parent_daa).is_none());
            let mut changed = ballot;
            changed.lots.mining_sompi += 1;
            assert!(verify(changed, scope.parent_daa).is_none());

            if model == identity.class {
                let lot = before.bmr1_registrant_lot(model).unwrap();
                assert_eq!(scope.lot_debits.len(), 1);
                assert_eq!(scope.lot_debits[0].lot, lot);
                let backing = before.bond(&lot.funding).unwrap().collateral;
                assert!(before.bmr1_review_funding_available(model, |point| (*point == lot.funding.0).then_some(backing)));
                assert!(!before.bmr1_review_funding_available(model, |_| None));
                assert!(!before.bmr1_review_funding_available(model, |_| backing.checked_sub(1)));
                for balance in [None, backing.checked_sub(1)] {
                    assert!(
                        kaspa_consensus_core::palw_tb1::mad2_admission::retirement::verify_selected(
                            &after,
                            &rig.config.params,
                            rig.domain.as_bytes(),
                            scope.parent_daa,
                            &txs,
                            |_| balance,
                        )
                        .is_none()
                    );
                }
                // An unrelated fee input leaves the same signed cut valid;
                // spending its bond in either transaction position does not.
                let spend = |outpoint| {
                    Transaction::new(
                        0,
                        vec![kaspa_consensus_core::tx::TransactionInput::new(outpoint, vec![], 0, 1)],
                        vec![],
                        0,
                        kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
                        0,
                        vec![],
                    )
                };
                let selected_with = |candidate: &[Transaction]| {
                    kaspa_consensus_core::palw_tb1::mad2_admission::retirement::verify_selected(
                        &after,
                        &rig.config.params,
                        rig.domain.as_bytes(),
                        scope.parent_daa,
                        candidate,
                        unspent,
                    )
                };
                let other = kaspa_consensus_core::tx::TransactionOutpoint::new(Hash64::from_u64_word(903), 0);
                assert_eq!(selected_with(&[txs[0].clone(), spend(other)]), Some((ballot, marker)));
                assert!(selected_with(&[txs[0].clone(), spend(lot.funding.0)]).is_none());
                assert!(selected_with(&[spend(lot.funding.0), txs[0].clone()]).is_none());
                let mut funded_carrier = txs[0].clone();
                funded_carrier.inputs = spend(lot.funding.0).inputs;
                funded_carrier.finalize();
                assert!(selected_with(&[funded_carrier]).is_none());
                assert_eq!(
                    scope.lot_debits[0].remaining_source_reservation,
                    before.bmr1_source(lot.funding).unwrap().reserved - lot.remaining
                );
            } else {
                assert!(scope.lot_debits.is_empty());
            }
            assert_eq!(scope.current_lots, assets.lots);
            assert_eq!((scope.receipts.claims, scope.receipts.remaining_quanta, scope.receipts.unissued_budget_sompi), (0, 0, 0));
            assert_eq!(assets.authority, authority);
            let live = before.moe3_market(model).unwrap();
            assert_eq!(assets.market, live);
            assert_eq!(
                scope.pool,
                kaspa_consensus_core::palw_bmr1::PoolRetirement {
                    burn_sompi: live.real_cash,
                    frozen_inventory_atoms: live.inventory,
                    holder_atoms: live.holders,
                }
            );
            assert_eq!(assets.lots, before.bmr1_retirement_lot_scope(model, 512).unwrap());
        } else {
            assert!(current.is_none());
            assert_eq!(before.bmr1_opening_assets(terms.case_id), Some(assets));
        }
        assert!(after.common_model_authorized(model));
        assert_eq!(after.common_model_mining_authorized(model, after.last_point().unwrap().daa_score), sequence == 2);
        if step == 1 {
            let path = dir.path().join("open-funded-review");
            rig.api().checkpoint_database(&path);
            let cold = stable_panel::reopen_checkpoint(&rig.config, &path);
            let (_, reopened) = cold.virtual_processor().palw_v2_reader_state(&rig.bundle.state).unwrap().unwrap();
            assert_eq!(reopened.bmr1_opening_assets(terms.case_id), Some(assets));
            assert_eq!(reopened.bmr1_review_collateral(terms.case_id, reopened.last_point().unwrap().daa_score).unwrap(), current);
            assert_eq!(reopened.retirement_review(model), after.retirement_review(model));
            assert_eq!(reopened.bmr1_registrant_lot(model), after.bmr1_registrant_lot(model));
            assert_eq!(reopened.state_root(), after.state_root());
        }
        let (_, delta) = rig.vp().palw_state_v2_store.read().delta_of(block).unwrap();
        let restored = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&after, &delta, &rig.bundle.state).unwrap();
        assert_eq!(restored.state_root(), before.state_root());
        predecessor = Some(block);
    }
    for _ in 0..16 {
        if rig.chain.tip_state().1.last_point().unwrap().daa_score >= deadline {
            break;
        }
        publish(&mut rig, vec![]).await;
    }
    let (_, expired) = rig.chain.tip_state();
    let now = expired.last_point().unwrap().daa_score;
    assert!(now >= deadline && expired.common_model_mining_authorized(genesis_model, now));
    assert!(expired.bmr1_review_collateral(Hash64::from_u64_word(802), now).unwrap().is_none());
    let checkpoint = dir.path().join("expired-review");
    rig.api().checkpoint_database(&checkpoint);
    let cold = stable_panel::reopen_checkpoint(&rig.config, &checkpoint);
    let (_, reopened) = cold.virtual_processor().palw_v2_reader_state(&rig.bundle.state).unwrap().unwrap();
    assert_eq!(reopened.retirement_review(genesis_model), expired.retirement_review(genesis_model));
    assert_eq!(reopened.state_root(), expired.state_root());

    let approved = expired.effective_common_admission(identity.class).unwrap();
    let late = AdmissionProposal { proposal_id: Hash64::from_u64_word(26), generation: 4, deadline_exclusive: now + 4, ..proposal };
    let anchor = publish(&mut rig, vec![late.evidence_payload().unwrap(), candidate]).await;
    let ballot = OpenProposal::read_common(rig.api().as_ref(), &roster, &enrollment, &late, anchor).unwrap();
    let signatures = keys[..3]
        .iter()
        .enumerate()
        .map(|(slot, key)| ballot.sign_vote(rig.api().as_ref(), dir.path(), slot as u32, key, Vote::Yes, [64; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows =
        signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let quorum = ballot.assigned_quorum_payload(Vote::Yes, &rows).unwrap();
    for _ in 0..16 {
        if rig.chain.tip_state().1.last_point().unwrap().daa_score >= late.deadline_exclusive {
            break;
        }
        publish(&mut rig, vec![]).await;
    }
    assert!(rig.chain.tip_state().1.last_point().unwrap().daa_score >= late.deadline_exclusive);
    let attempted = publish(&mut rig, vec![quorum]).await;
    let (_, after) = rig.chain.tip_state();
    assert!(after.common_admission_decision(attempted).is_none());
    assert_eq!(after.effective_common_admission(identity.class), Some(approved));
    assert_eq!(after.moe3_market(identity.class), expired.moe3_market(identity.class));

    // Keep the retired model's historical record and a distinct model's active
    // registrant collateral on the same ledger. Its sampled weights, class,
    // proposal and funding bond are independent.
    let launch_assets = if wire {
        let (artifact, norm) = prediction::artifact_with_token(&dir.path().join("surviving.palwtir"), 12);
        let id = prediction::bind(&artifact, norm).identity();
        assert_ne!(id.class, identity.class);
        let (_, current) = rig.chain.tip_state();
        let now = current.last_point().unwrap().daa_score;
        let object = crate::pipeline::virtual_processor::tests::g14_registration_e2e::common_registration_candidate_for_card(
            &parts,
            &current,
            artifact.class().unwrap(),
            id.inventory,
            now + 200,
            3,
        );
        let other = AdmissionProposal {
            proposal_id: Hash64::from_u64_word(827),
            generation: 1,
            model: id.class,
            artifact_root: id.inventory,
            descriptor: id.descriptor,
            registration_ref: registration::registration_ref(&object).unwrap(),
            readout: prediction::readout_metadata(norm, b"unit scale"),
            deadline_exclusive: now + 100,
            ..proposal
        };
        let anchor =
            publish(&mut rig, vec![other.evidence_payload().unwrap(), registration::candidate_payload(&object).unwrap()]).await;
        let ballot = OpenProposal::read_common(rig.api().as_ref(), &roster, &enrollment, &other, anchor).unwrap();
        let signatures = keys[..3]
            .iter()
            .enumerate()
            .map(|(i, key)| ballot.sign_vote(rig.api().as_ref(), dir.path(), i as u32, key, Vote::Yes, [69; 32]).unwrap())
            .collect::<Vec<_>>();
        let rows =
            signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
        let block = publish(&mut rig, vec![ballot.assigned_quorum_payload(Vote::Yes, &rows).unwrap()]).await;
        assert_eq!(ballot.read_quorum(rig.api().as_ref(), block, block, Vote::Yes, &rows).unwrap(), Vote::Yes);
        let request = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
        publish(&mut rig, vec![request]).await;
        publish(&mut rig, vec![]).await;
        let (_, current) = rig.chain.tip_state();
        assert!(current.bmr1_registrant_lot(id.class).unwrap().remaining > 0);
        use kaspa_consensus_core::palw_model_market_v1::moe3::trade::Creator;
        assert!(buy_launch_position(&mut rig, id.class, Creator::Registered).await > 0);
        let position = buy_launch_position(&mut rig, genesis_model, Creator::Genesis).await;
        let receipt = open_launch_receipt(&mut rig, dir.path()).await;
        Some((id.class, receipt, position))
    } else {
        None
    };
    let (review_parent, after) = rig.chain.tip_state();
    // Execute a fresh terminal vote through a real template and native acceptance.
    let terms = review::Terms {
        action: review::Action::Open,
        case_id: Hash64::from_u64_word(804),
        model: identity.class,
        artifact: identity.inventory,
        parent: review_parent,
        predecessor: Some(after.retirement_review(identity.class).unwrap().block),
        sequence: 3,
        deadline: after.last_point().unwrap().daa_score + 40,
    };
    let sign = |message: [u8; 64], domain: &[u8]| {
        keys[..3].iter().map(|k| ml_dsa_87::sign(&k.signing_key, &message, domain, [68; 32]).unwrap()).collect::<Vec<_>>()
    };
    let approvals = sign(terms.message(rig.domain.as_bytes(), authority), terms.action.domain());
    let rows = approvals.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let payload = roster.retirement_review_payload(rig.api().as_ref(), &enrollment, &terms, &rows).unwrap();
    let open = publish(&mut rig, vec![payload]).await;
    let (_, before) = rig.chain.tip_state();
    let review = rig.api().palw_bmr1_review_collateral(open, terms.case_id).unwrap().unwrap();
    use kaspa_consensus_core::palw_tb1::mad2_admission::retirement;
    let ballot = retirement::Ballot::from_review(roster.genesis, &review).unwrap();
    let sign_retirement =
        |slot, key, cut| roster.sign_model_retirement(rig.api().as_ref(), &enrollment, cut, dir.path(), slot, key, [68; 32]);
    assert!(sign_retirement(1, &keys[0], &ballot).is_err());
    let wrong_sequence = retirement::Ballot { sequence: 99, ..ballot };
    assert!(sign_retirement(0, &keys[0], &wrong_sequence).is_err());
    let approvals = keys[..3].iter().enumerate().map(|(i, k)| sign_retirement(i as u32, k, &ballot).unwrap()).collect::<Vec<_>>();
    let rows = approvals.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let payload = roster.model_retirement_payload(rig.api().as_ref(), &enrollment, terms.case_id, &rows).unwrap();
    let fork_prefix = wire.then(|| {
        let path = dir.path().join("before-retirement");
        rig.api().checkpoint_database(&path);
        stable_panel::reopen_checkpoint(&rig.config, &path)
    });
    let terminal = publish(&mut rig, vec![payload.clone()]).await;
    let (_, retired) = rig.chain.tip_state();
    let record = retired.bmr1_retirement(identity.class).unwrap();
    assert_eq!((record.ballot, record.block), (ballot, terminal));
    assert!(retired.moe3_market(identity.class).is_none());
    assert_eq!(retired.moe3_market(genesis_model), before.moe3_market(genesis_model));
    assert!(!retired.common_model_mining_authorized(identity.class, terms.deadline));
    assert!(retired.bmr1_retirement_lot_scope(identity.class, 0).unwrap().count == 0);
    let lot = before.bmr1_registrant_lot(identity.class).unwrap();
    assert!(lot.remaining > 0);
    let old = before.bond(&lot.funding).unwrap();
    let new = retired.bond(&lot.funding).unwrap();
    assert_eq!((old.collateral - new.collateral, new.slashed - old.slashed), (lot.remaining, lot.remaining));
    let (_, delta) = rig.vp().palw_state_v2_store.read().delta_of(terminal).unwrap();
    let restored = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&retired, &delta, &rig.bundle.state).unwrap();
    assert_eq!(restored.state_root(), before.state_root());
    publish(&mut rig, vec![payload]).await;
    let (_, replay) = rig.chain.tip_state();
    assert_eq!(replay.bmr1_retirement(identity.class), Some(record));
    assert_eq!(replay.bond(&lot.funding), Some(new));
    let path = dir.path().join("retired-model");
    rig.api().checkpoint_database(&path);
    let cold = stable_panel::reopen_checkpoint(&rig.config, &path);
    let (_, reopened) = cold.virtual_processor().palw_v2_reader_state(&rig.bundle.state).unwrap().unwrap();
    assert_eq!(reopened.bmr1_retirement(identity.class), Some(record));
    assert_eq!(reopened.state_root(), replay.state_root());
    if let Some(prefix) = fork_prefix {
        let block = rig.api().get_block(terminal).unwrap();
        crate::pipeline::virtual_processor::tests::g14_kernel_route_e2e::compare_launch_transition(
            &prefix, &rig.config, block, |state, terminal_selected| {
                assert_eq!(state.bmr1_retirement(identity.class), terminal_selected.then_some(record));
                assert_eq!(state.bond(&lot.funding), Some(if terminal_selected { new } else { old }));
                assert_eq!(state.moe3_market(genesis_model), before.moe3_market(genesis_model));
                assert_eq!(state.moe3_market(identity.class),
                    if terminal_selected { None } else { before.moe3_market(identity.class) });
                let (survivor, receipt, position) = launch_assets.unwrap();
                assert_eq!(state.moe3_position_atoms(genesis_model, rig.chain.bonds[6]), position);
                assert!(state.moe3_market(survivor).is_some() && state.bmr1_registrant_lot(survivor).unwrap().remaining > 0);
                assert!(state.panel(&receipt).is_some());
                let pending = state.claim(&receipt).unwrap();
                assert!(matches!(&pending.source, kaspa_consensus_core::palw_state_v2::PalwClaimSourceV2::FreePrompt { quanta, spent } if spent.len() < *quanta as usize));
                let opening = state.bmr1_opening_assets(terms.case_id).unwrap();
                assert_eq!(before.bmr1_opening_assets(terms.case_id), Some(opening));
                let backing = state.bond(&lot.funding).unwrap();
                serde_json::json!({
                    "positionAtoms": position.to_string(), "liveRegisteredModel": survivor, "outstandingReceipt": receipt,
                    "retirementSelected": terminal_selected, "caseId": terms.case_id, "model": identity.class,
                    "openingBlock": opening.review.block, "deadline": terms.deadline, "retirementBlock": terminal,
                    "registrantLotIndex": lot.index, "funding": lot.funding.0, "collateral": backing.collateral,
                    "slashed": backing.slashed, "genesisMarketUnchanged": true,
                })
            },
        ).await;
    }
}
