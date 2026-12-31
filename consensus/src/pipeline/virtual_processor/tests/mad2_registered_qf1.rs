use super::*;
use crate::model::stores::virtual_state::VirtualStateStoreReader;
use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{
    AdmissionEnrollment, AdmissionRoster, AdmissionSignature, ModelClass, OpenProposal, Proposal, Vote, read_exec_registration_vote,
    read_latest_qf1_work_vote, read_native_qf1_work_vote, read_published_qf1_work_vote,
};

pub(super) fn enrollment() -> (kaspa_consensus_core::palw_tb1::bootstrap::Tb1BootstrapPlan, Vec<u8>) {
    enrollment_after_prefix(0)
}

pub(super) fn enrollment_after_prefix(offset: u64) -> (kaspa_consensus_core::palw_tb1::bootstrap::Tb1BootstrapPlan, Vec<u8>) {
    enrollment_for_policy(offset, Hash64::from_u64_word(2))
}

pub(super) fn enrollment_for_policy(
    offset: u64,
    policy: Hash64,
) -> (kaspa_consensus_core::palw_tb1::bootstrap::Tb1BootstrapPlan, Vec<u8>) {
    use kaspa_consensus_core::palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        mad2_authority::{assignment_digest, assignment_terms, enrollment_payload},
    };
    let public = (0..4).map(|i| ml_dsa_87::generate_key_pair([170 + i; 32]).verification_key).collect::<Vec<_>>();
    let terms = assignment_terms(policy, 1, 1, 1, &public).unwrap();
    let plan = Tb1BootstrapPlan {
        isolation: assignment_digest(&terms),
        holder_keys: [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]).verification_key.as_slice().try_into().unwrap()),
        exchange_blue: offset + 1,
        complaint_blue: offset + 3,
        reveal_blue: offset + 4,
        consistent_blue: offset + 6,
        ready_blue: offset + 13,
        rounds: [[17, 25, 48], [64, 78, 120]].map(|round| round.map(|score| score + offset)),
    };
    let payload = enrollment_payload(&plan, &terms).unwrap();
    (plan, payload)
}

async fn include(node: &mut Rig, commitment: [u8; 64], evidence: Option<Vec<u8>>) -> Hash64 {
    let mut miner = new_miner_data();
    miner.extra_data = commitment.to_vec();
    let txs = stable_panel::evidence_transactions(node, evidence);
    let candidate = stable_panel::heartbeat_with_transactions(node, miner, txs);
    let block = node.take(candidate, "MAD2 registered QF1").await;
    await_certificate_fixture_checkpoint(node, &block.header).await;
    block.hash()
}

use kaspa_consensus_core::{acceptance_data::AcceptedTxEntry, palw_model_pause_v1::carrier::CarrierPosition};

async fn include_control(
    node: &mut Rig,
    tx: kaspa_consensus_core::tx::Transaction,
    expected_charge: u64,
) -> (Vec<kaspa_consensus_core::tx::UtxoEntry>, u64, Hash64, AcceptedTxEntry) {
    let id = tx.id();
    let mut checked = kaspa_consensus_core::tx::MutableTransaction::from_tx(tx.clone());
    node.api().validate_mempool_transaction(&mut checked, &Default::default()).unwrap();
    let fee = checked.calculated_fee.unwrap();
    let entries = checked.entries.into_iter().collect::<Option<Vec<_>>>().unwrap();
    let candidate = stable_panel::heartbeat_with_transactions(node, new_miner_data(), vec![tx]);
    let carrier = node.take(candidate, "funded control carrier").await;
    await_certificate_fixture_checkpoint(node, &carrier.header).await;
    let vp = node.vp();
    let reward = vp.virtual_stores.read().state.get().unwrap().mergeset_rewards[&carrier.hash()].total_fees;
    assert_eq!(reward, fee - expected_charge);
    let next = stable_panel::heartbeat(node, new_miner_data());
    let accepting = node.take(next, "funded control acceptance").await;
    await_certificate_fixture_checkpoint(node, &accepting.header).await;
    let data = node.api().get_block_acceptance_data(accepting.hash()).unwrap();
    let accepted = data.iter().find(|row| row.block_hash == carrier.hash()).unwrap();
    let entry = accepted.accepted_transactions.iter().find(|entry| entry.transaction_id == id).unwrap();
    (entries, fee, accepted.block_hash, entry.clone())
}

pub(super) fn resume_burn_peer(node: &Rig, db: TestConsensus) -> Rig {
    let parts = (node.config.clone(), node.bundle.clone(), vec![], vec![]);
    let chain = super::super::super::t12_round_lane_e2e::t12_reopened_chain(
        db,
        &node.config,
        &node.bundle,
        node.chain.ctx.simulated_time,
        node.chain.nonce_for_reopen(),
    );
    let mut peer = Rig::resumed(chain, &parts, node.wallets.clone(), node.nonce + 100);
    if node.api().has_validation_time_for_test() {
        stable_panel::arm(&mut peer);
    }
    peer
}

async fn burn_preflight(
    node: &mut Rig,
    model: &ReadoutRegistration,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    vote_block: Hash64,
    source_ref: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource<'_>,
    work_wire: &[u8],
) {
    use kaspa_consensus_core::{
        palw_model_pause_v1::{
            ModelPauseActionV1, ModelPauseBurnPolicyV1, ModelPauseIntentV1,
            carrier::{self, Control, Receipt},
        },
        tx::ValidatedTransaction,
    };
    use std::num::NonZeroU64;
    let chain = node.config.params.net.to_string();
    let network = Hash64::from_bytes(
        kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(chain.as_bytes(), Some(node.config.params.genesis.hash))
            .as_bytes(),
    );
    let policy_id = state.mad2_admission_authority().unwrap().policy;
    let policy = ModelPauseBurnPolicyV1::new(NonZeroU64::new(10).unwrap(), NonZeroU64::new(20).unwrap()).unwrap();
    let daa = state.last_point().unwrap().daa_score;
    let pause = Control {
        network,
        policy: policy_id,
        intent: ModelPauseIntentV1 {
            class: model.class,
            artifact_root: model.artifact,
            expected_generation: 0,
            action: ModelPauseActionV1::Pause,
        },
        predecessor: carrier::initial_predecessor(network, model.class),
        burn: 10,
        maximum_burn: 20,
        deadline_exclusive: daa + 10,
    };
    let check = |body: Control, signature: &[u8], previous: Option<&Receipt>, ordinal, remaining, corrupt| {
        let mut tx = stable_panel::evidence_transactions(node, [body.payload(signature)]).pop().unwrap();
        let mut checked = kaspa_consensus_core::tx::MutableTransaction::from_tx(tx.clone());
        node.api().validate_mempool_transaction(&mut checked, &Default::default()).unwrap();
        let fee = checked.calculated_fee.unwrap();
        let entries = checked.entries.into_iter().collect::<Option<Vec<_>>>().unwrap();
        if corrupt {
            tx.inputs[0].signature_script[7] ^= 1;
        }
        let populated = ValidatedTransaction { tx: &tx, entries, calculated_fee: fee };
        let position =
            CarrierPosition::from_entry(vote_block, &AcceptedTxEntry { transaction_id: tx.id(), index_within_block: ordinal });
        carrier::preflight(state, &node.bundle, network, policy_id, policy, previous, daa, position, &populated, remaining)
    };
    let before = state.state_root();
    let first = check(pause, &[], None, 1, 100, false).unwrap();
    assert_eq!((first.receipt.paused(), first.receipt.generation(), first.charge, first.collectible), (true, 1, 10, 90));
    assert!(check(pause, &[], None, 1, 9, false).is_err());
    assert!(check(pause, &[], None, 1, 100, true).is_err());
    assert!(check(Control { burn: 9, ..pause }, &[], None, 1, 100, false).is_err());
    assert!(check(Control { maximum_burn: 9, ..pause }, &[], None, 1, 100, false).is_err());
    assert!(check(Control { network: Hash64::default(), ..pause }, &[], None, 1, 100, false).is_err());
    assert!(check(Control { deadline_exclusive: daa, ..pause }, &[], None, 1, 100, false).is_err());
    assert!(check(pause, &[], Some(&first.receipt), 2, 100, false).is_err());
    let resume = Control {
        predecessor: first.receipt.operation,
        burn: 20,
        intent: ModelPauseIntentV1 { expected_generation: 1, action: ModelPauseActionV1::Resume, ..pause.intent },
        ..pause
    };
    let owner = state.class(&model.class).unwrap().registrant_bond.unwrap();
    let owner_key = &state.bond(&owner).unwrap().pubkey;
    let card = (0..8).find(|i| TestConsensus::palw_v2_registry_keypair(*i).verification_key.as_ref() == owner_key.as_slice()).unwrap();
    let sign = |card| {
        libcrux_ml_dsa::ml_dsa_87::sign(
            &TestConsensus::palw_v2_registry_keypair(card).signing_key,
            &resume.resume_message(),
            carrier::RESUME_DOMAIN,
            [99; 32],
        )
        .unwrap()
    };
    let owner_sig = sign(card);
    let foreign_sig = sign((card + 1) % 8);
    assert!(check(resume, foreign_sig.as_ref(), Some(&first.receipt), 2, 100, false).is_err());
    let other_branch = check(pause, &[], None, 5, 100, false).unwrap();
    assert!(check(resume, owner_sig.as_ref(), Some(&other_branch.receipt), 2, 100, false).is_err());
    let resumed = check(resume, owner_sig.as_ref(), Some(&first.receipt), 2, 100, false).unwrap();
    assert_eq!((resumed.receipt.paused(), resumed.receipt.generation(), resumed.charge, resumed.collectible), (false, 2, 20, 80));
    assert_eq!(state.state_root(), before);
    assert!(state.model_market(&model.class).is_some() && state.mad2_verified_ballot(vote_block).is_some());
    // Follow the same change across two accepted spends. Compare the funded
    // profile with the legacy network where the full fee is collectible.
    use kaspa_consensus_core::tx::{Transaction, TransactionInput, TransactionOutpoint, TransactionOutput};
    let pause_tx = stable_panel::evidence_transactions(node, [pause.payload(&[])]).pop().unwrap();
    let funding = pause_tx.inputs[0].previous_outpoint;
    let funded = node.config.params.private_mad2_burn_policy().is_some();
    let (inputs, fee, source, entry) = include_control(node, pause_tx.clone(), if funded { 10 } else { 0 }).await;
    let position = CarrierPosition::from_entry(source, &entry);
    let start_amount = inputs[0].amount;
    let paid = ValidatedTransaction { tx: &pause_tx, entries: inputs, calculated_fee: fee };
    let first = carrier::preflight(state, &node.bundle, network, policy_id, policy, None, daa, position, &paid, fee).unwrap();
    let same_entry = carrier::preflight(state, &node.bundle, network, policy_id, policy, None, daa, position, &paid, fee).unwrap();
    assert_eq!(first.receipt, same_entry.receipt);
    assert_ne!(source, vote_block);
    let moved = CarrierPosition::from_entry(vote_block, &entry);
    let moved = carrier::preflight(state, &node.bundle, network, policy_id, policy, None, daa, moved, &paid, fee).unwrap();
    assert_ne!(first.receipt.operation, moved.receipt.operation);
    assert!(node.api().get_virtual_utxo_entry(funding).is_none());
    let change_out = TransactionOutpoint::new(pause_tx.id(), 0);
    let change = node.api().get_virtual_utxo_entry(change_out).unwrap();
    let payer = (0..4).find(|card| card_payout_spk(*card) == change.script_public_key).unwrap();
    let resume = Control { predecessor: first.receipt.operation, ..resume };
    let sig = libcrux_ml_dsa::ml_dsa_87::sign(
        &TestConsensus::palw_v2_registry_keypair(card).signing_key,
        &resume.resume_message(),
        carrier::RESUME_DOMAIN,
        [100; 32],
    )
    .unwrap();
    let mut resume_tx = Transaction::new(
        crate::constants::TX_VERSION,
        vec![TransactionInput::new(change_out, vec![], 0, 1)],
        vec![TransactionOutput::new(change.amount.checked_sub(2_000_000).unwrap(), change.script_public_key.clone())],
        0,
        pause_tx.subnetwork_id.clone(),
        0,
        resume.payload(sig.as_ref()),
    );
    super::super::super::t12_round_lane_e2e::sign_spend(
        &mut resume_tx,
        change.clone(),
        payer,
        node.config.params.storage_mass_parameter,
    );
    // Reuse the quote from before the paid control on both selected branches.
    let config = node.config.params.clone();
    let mut quote = super::super::super::g14_registration_e2e::private_moe2::moe2_reservation::registration_quote(
        state,
        model.class,
        node.chain.bonds[1],
        node.bundle.state.bond_budget().unwrap().policy.digest(),
    );
    quote.deadline = daa + 100;
    let ask =
        |s: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| quote.budget_ask_at(&config, s, s.last_point().unwrap().daa_score);
    let preview = |s: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| {
        quote.preview_at_position(&config, state, s, s.last_point().unwrap().daa_score, quote.limits.max_reward)
    };
    use kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2SettlementError::ModelBurnPaused;
    let (_, after_pause) = node.chain.tip_state();
    if funded {
        assert!(ask(state).is_ok());
        assert!(preview(state).is_ok());
        assert_eq!(preview(&after_pause).unwrap_err(), ModelBurnPaused);
        let pre_work = node.vp().resolve_private_moe2_award_work(state, source_ref, work_wire).unwrap();
        let paused_work = node.vp().resolve_private_moe2_award_work(&after_pause, source_ref, work_wire).unwrap();
        assert_eq!(pre_work.key(), paused_work.key());
        assert_eq!(
            state.qf1_original_receipt(source_ref.reference.claim),
            after_pause.qf1_original_receipt(source_ref.reference.claim)
        );
        assert_eq!(ask(&after_pause).unwrap_err(), ModelBurnPaused);
        assert_eq!(after_pause.model_burn_receipt(model.class), Some(first.receipt));
    }
    let fork_dir = kaspa_database::utils::get_kaspa_tempdir();
    let mut fork = funded.then(|| {
        let path = fork_dir.path().join("before-resume");
        node.api().checkpoint_database(&path);
        let cold = stable_panel::reopen_checkpoint(&node.config, &path);
        resume_burn_peer(node, cold)
    });
    let before_resume = node.chain.sink();
    let (inputs, resume_fee, resume_source, resume_entry) =
        include_control(node, resume_tx.clone(), if funded { 20 } else { 0 }).await;
    assert_eq!(inputs, vec![change]);
    let paid = ValidatedTransaction { tx: &resume_tx, entries: inputs, calculated_fee: resume_fee };
    let position = CarrierPosition::from_entry(resume_source, &resume_entry);
    let resume_daa = after_pause.last_point().unwrap().daa_score;
    for (previous, at) in [(&moved.receipt, position), (&first.receipt, CarrierPosition::from_entry(source, &entry))] {
        assert!(
            carrier::preflight(
                &after_pause,
                &node.bundle,
                network,
                policy_id,
                policy,
                Some(previous),
                resume_daa,
                at,
                &paid,
                resume_fee
            )
            .is_err()
        );
    }
    let second = carrier::preflight(
        &after_pause,
        &node.bundle,
        network,
        policy_id,
        policy,
        Some(&first.receipt),
        resume_daa,
        position,
        &paid,
        resume_fee,
    )
    .unwrap();
    assert_eq!((first.charge, second.charge, second.receipt.generation(), second.receipt.paused()), (10, 20, 2, false));
    assert!(node.api().get_virtual_utxo_entry(change_out).is_none());
    let final_change = node.api().get_virtual_utxo_entry(TransactionOutpoint::new(resume_tx.id(), 0)).unwrap();
    assert_eq!(start_amount - final_change.amount, fee + resume_fee);
    assert_eq!(first.collectible + second.collectible + 30, fee + resume_fee);
    if funded {
        let (tip, final_state) = node.chain.tip_state();
        assert_eq!(final_state.model_burn_receipt(model.class), Some(second.receipt));
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let path = dir.path().join("mad2-resumed");
        node.api().checkpoint_database(&path);
        let cold = stable_panel::reopen_checkpoint(&node.config, &path);
        let vp = cold.virtual_processor();
        let (cold_tip, restored) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
        assert_eq!((cold_tip, restored.state_root()), (tip, final_state.state_root()));
        assert!(ask(&restored).is_ok());
        assert_eq!(preview(&restored).unwrap(), preview(state).unwrap());
        assert_eq!(restored.model_burn_receipt(model.class), Some(second.receipt));
        let (_, delta) = vp.palw_state_v2_store.read().delta_of(tip).unwrap();
        let prior = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&restored, &delta, &node.bundle.state).unwrap();
        assert_eq!(prior.model_burn_receipt(model.class), Some(first.receipt));
        assert_eq!(prior.last_point().unwrap().block, resume_source);
        assert_ne!(before_resume, resume_source);
        // Spend the same change on the competing branch with a stale predecessor.
        // Its ordinary fee is collectible, while its governance operation is refused.
        let mut resumed_branch = resume_burn_peer(node, cold);
        let peer = fork.as_mut().unwrap();
        let stale = Control { predecessor: carrier::initial_predecessor(network, model.class), ..resume };
        let stale_sig = libcrux_ml_dsa::ml_dsa_87::sign(
            &TestConsensus::palw_v2_registry_keypair(card).signing_key,
            &stale.resume_message(),
            carrier::RESUME_DOMAIN,
            [101; 32],
        )
        .unwrap();
        let mut conflict = Transaction::new(
            crate::constants::TX_VERSION,
            vec![TransactionInput::new(change_out, vec![], 0, 1)],
            resume_tx.outputs.clone(),
            0,
            resume_tx.subnetwork_id.clone(),
            0,
            stale.payload(stale_sig.as_ref()),
        );
        let change = peer.api().get_virtual_utxo_entry(change_out).unwrap();
        super::super::super::t12_round_lane_e2e::sign_spend(&mut conflict, change, payer, node.config.params.storage_mass_parameter);
        let conflict_out = TransactionOutpoint::new(conflict.id(), 0);
        let (_, _, competitor, _) = include_control(peer, conflict, 0).await;
        let mut branch = vec![peer.api().get_block(competitor).unwrap(), peer.api().get_block(peer.chain.sink()).unwrap()];
        {
            let next = stable_panel::heartbeat(peer, new_miner_data());
            let block = peer.take(next, "extend MAD2 branch without valid resume").await;
            await_certificate_fixture_checkpoint(peer, &block.header).await;
            branch.push(block);
        }
        for block in branch {
            stable_panel::arrive(node, block, "competing MAD2 spend").await;
        }
        let (selected, current) = node.chain.tip_state();
        assert_eq!(
            selected,
            peer.chain.sink(),
            "common={} resume_tip={} competing_status={:?} selected_daa={} common_daa={}",
            before_resume,
            tip,
            node.api().block_status(peer.chain.sink()),
            node.chain.daa_of(selected),
            node.chain.daa_of(before_resume)
        );
        assert_eq!(current.state_root(), peer.chain.tip_state().1.state_root());
        assert_eq!(ask(&current).unwrap_err(), ModelBurnPaused);
        assert_eq!(preview(&current).unwrap_err(), ModelBurnPaused);
        assert_eq!(current.model_burn_receipt(model.class), Some(first.receipt));
        assert!(node.api().get_virtual_utxo_entry(TransactionOutpoint::new(resume_tx.id(), 0)).is_none());
        let replaced = node.api().get_virtual_utxo_entry(conflict_out).unwrap();
        assert_eq!(Some(replaced.clone()), peer.api().get_virtual_utxo_entry(conflict_out));
        assert_eq!((replaced.amount, &replaced.script_public_key), (final_change.amount, &final_change.script_public_key));
        for _ in 0..3 {
            let next = stable_panel::heartbeat(&mut resumed_branch, new_miner_data());
            let block = resumed_branch.take(next, "extend original MAD2 resume branch").await;
            await_certificate_fixture_checkpoint(&resumed_branch, &block.header).await;
            stable_panel::arrive(node, block, "return to the valid resume").await;
        }
        let (selected, reapplied) = node.chain.tip_state();
        assert_eq!(selected, resumed_branch.chain.sink());
        assert_eq!(reapplied.state_root(), resumed_branch.chain.tip_state().1.state_root());
        assert!(ask(&reapplied).is_ok());
        assert_eq!(preview(&reapplied).unwrap(), preview(state).unwrap());
        assert_eq!(reapplied.model_burn_receipt(model.class), Some(second.receipt));
        assert_eq!(node.api().get_virtual_utxo_entry(TransactionOutpoint::new(resume_tx.id(), 0)), Some(final_change));
        assert!(node.api().get_virtual_utxo_entry(conflict_out).is_none());
        peer_log!("MAD2 selected receipt, collectible fees and change UTXO verified across A-B-A");
    }
    peer_log!("MAD2 native-funded burn preflight pause=10 resume=20 owner and predecessor checked");
}

/// Enroll and decide through accepted blocks before the holder fixture fixes its EXEC schedule.
pub(super) async fn vote_before_preparation(
    node: &mut Rig,
    dir: &Path,
    enrollment_payload: Vec<u8>,
    model: &ReadoutRegistration,
    program: &[u8],
) -> Hash64 {
    let keys = (0..4).map(|i| ml_dsa_87::generate_key_pair([170 + i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|key| key.verification_key.clone()).collect::<Vec<_>>();
    let chain = node.config.params.net.to_string();
    let roster =
        AdmissionRoster { chain_id: &chain, genesis: node.config.params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    let include_payload = |node: &mut Rig, payload| stable_panel::evidence_template(node, miner.clone(), payload);
    let candidate = include_payload(node, enrollment_payload);
    let enrolled = node.take(candidate, "MAD2 enrollment before EXEC preparation").await;
    await_certificate_fixture_checkpoint(node, &enrolled.header).await;
    let authority = node.api().palw_mad2_admission_authority(enrolled.hash()).unwrap().unwrap();
    let assigned =
        AdmissionEnrollment { accepting_block: authority.block, authorized_marker: authority.marker, max_roster: keys.len() };
    let proposal = Proposal {
        id: enrolled.hash(),
        descriptor: model.descriptor,
        kernel_contract: node.api().palw_additional_qf1_kernel_contract(enrolled.hash(), model, program).unwrap(),
        origin: ModelClass::Additional,
        requested: ModelClass::Additional,
        policy: authority.policy,
        policy_version: authority.version,
        generation: 1,
        deadline_exclusive: enrolled.header.daa_score + 20,
    };
    let candidate = include_payload(node, proposal.evidence_payload().unwrap());
    let opening = node.take(candidate, "MAD2 proposal before EXEC preparation").await;
    await_certificate_fixture_checkpoint(node, &opening.header).await;
    let opened =
        OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &assigned, &proposal, opening.hash(), model, program).unwrap();
    let signatures = keys[..3]
        .iter()
        .enumerate()
        .map(|(i, key)| opened.sign_vote(node.api().as_ref(), dir, i as u32, key, Vote::Yes, [87; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows =
        signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let candidate = include_payload(node, opened.assigned_quorum_payload(Vote::Yes, &rows).unwrap());
    let accepted = node.take(candidate, "MAD2 quorum before EXEC preparation").await;
    await_certificate_fixture_checkpoint(node, &accepted.header).await;
    accepted.hash()
}

pub(super) fn check_mining_intent(
    node: &mut Rig,
    rounds: &QualifiedExecPanel,
    owner: &ml_dsa_87::MLDSA87KeyPair,
    local: &SignedExecInput<'_>,
    accepted: Hash64,
    evidence: Vec<u8>,
    quote_state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
) {
    use kaspa_consensus_core::{
        coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
        palw_state_v2::PalwBlockContextV2,
        palw_tb1::moe2_exec_close::verify_moe2_exec_close_candidate,
    };
    use misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms;
    let (parent, state) = node.chain.tip_state();
    let Some(Qf1Use::LocalInference(prompt)) = local.terms.qf1 else { panic!("expected evaluation input") };
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    for (ballot, mutate, expected_error) in [
        (parent, false, Some("EXEC mining intent requires the signed current YES at preparation and close")),
        (accepted, true, Some("QF1 Readout metadata differs from the signed descriptor")),
        (accepted, false, None),
    ] {
        let terms = ExecInputTerms { qf1: Some(Qf1Use::PrivateBallotIntent { prompt, accepted: ballot }), ..*local.terms };
        let key = terms.registration_key(parent, rounds, &owner.verification_key, 16).unwrap();
        assert_ne!(key, local.terms.registration_key(parent, rounds, &owner.verification_key, 16).unwrap());
        let signed = offers::Signatures::read_or_sign(None, dir.path(), owner, key, local.slot, true);
        let entry = signed.entry(&terms, &owner.verification_key, local.slot);
        let batch = |row| ExecInputBatch::from_signed(node.api().as_ref(), parent, rounds, &[row], 1, 16);
        assert!(batch(SignedExecInput { signature: local.signature, ..entry }).is_err());
        assert!(batch(SignedExecInput { quote_consent: local.quote_consent, ..entry }).is_err());
        let (close, carrier) = batch(entry).unwrap().close_carrier(terms.policy, node.config.params.max_block_mass as usize).unwrap();
        let mut program = evidence.clone();
        if mutate {
            *program.last_mut().unwrap() ^= 1;
        }
        let txs = stable_panel::evidence_transactions(node, [carrier, program]);
        let mut miner = new_miner_data();
        miner.extra_data = close.commitment(parent).to_vec();
        let candidate = stable_panel::heartbeat_with_transactions(node, miner, txs).to_immutable();
        let marker = coinbase_payload_extra_data(&candidate.transactions[0].payload).and_then(palw_coinbase_marker);
        let point = PalwBlockContextV2 {
            block: candidate.hash(),
            daa_score: candidate.header.daa_score,
            blue_score: candidate.header.blue_score,
            subsidy: node.vp().coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
        };
        let checked = verify_moe2_exec_close_candidate(
            node.api().as_ref(),
            &node.config.params,
            &point,
            &candidate,
            parent,
            |_, expected| Ok(marker.as_ref() == Some(expected)),
            rounds,
            &state,
            quote_state,
            1,
            16,
        );
        if let Some(expected) = expected_error {
            assert_eq!(checked.err().unwrap().to_string(), expected);
        } else {
            let close = checked.unwrap();
            assert_eq!(close.quoted_slots()[0].registration, key);
            assert_eq!(close.into_mining_reservation().err().unwrap().to_string(), "QF1 mining intent remains on REVIEW_HOLD");
            // The same signed close crosses the scheduled designation only in the second configuration.
            assert_eq!(state.last_point().unwrap().daa_score + 1, point.daa_score);
            for activation in [point.daa_score + 1, point.daa_score] {
                let mut config = node.config.params.clone();
                let fence = config.palw_model_tier_v1.as_mut().unwrap();
                let designation = kaspa_consensus_core::palw_annual_catalog_v1::ApprovedModelV1::of(terms.class_id, terms.model_root);
                fence.catalogs = fence.catalogs.clone().with_edition(activation, vec![designation]);
                config.sync_palw_model_tier_v1();
                let result = verify_moe2_exec_close_candidate(
                    node.api().as_ref(),
                    &config,
                    &point,
                    &candidate,
                    parent,
                    |_, expected| Ok(marker.as_ref() == Some(expected)),
                    rounds,
                    &state,
                    quote_state,
                    1,
                    16,
                );
                if activation == point.daa_score {
                    assert_eq!(result.err().unwrap().to_string(), "MAD2 additional proposal requires a registered additional model");
                } else {
                    assert_eq!(result.unwrap().quoted_slots()[0].registration, key);
                }
            }
        }
    }
    peer_log!("MAD2 dual-signed mining intent checked at EXEC close; local signatures, wrong vote and altered disclosure refused");
}

pub(super) async fn exercise(
    node: &mut Rig,
    source: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource<'_>,
    work_wire: &[u8],
    context: &[u8],
    signature: &ml_dsa_87::MLDSA87Signature,
    inputs: &misaka_palw_remote::tb1_exposure::exec_input::ExecInputBatch<'_>,
    slot: u64,
) {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (tip, state) = node.chain.tip_state();
    let work = node.vp().resolve_private_moe2_award_work(&state, source, work_wire).unwrap();
    let (parent, model, wire) = work.registered_readout();
    assert_eq!(parent, tip);
    let wire_copy = wire.to_vec();
    let wire = wire_copy.as_slice();
    let kernel = node.api().palw_additional_qf1_kernel_contract(tip, model, wire).unwrap();
    assert!(node.api().palw_additional_qf1_kernel_contract(node.config.params.genesis.hash, model, wire).is_err());
    assert!(
        node.api()
            .palw_additional_qf1_kernel_contract(tip, &ReadoutRegistration { artifact: Hash64::default(), ..*model }, wire)
            .is_err()
    );
    let mut changed_wire = wire.to_vec();
    *changed_wire.last_mut().unwrap() ^= 1;
    assert!(node.api().palw_additional_qf1_kernel_contract(tip, model, &changed_wire).is_err());
    let keys = (0..4).map(|i| ml_dsa_87::generate_key_pair([170 + i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|k| k.verification_key.clone()).collect::<Vec<_>>();
    let chain_id = node.config.params.net.to_string();
    let roster =
        AdmissionRoster { chain_id: &chain_id, genesis: node.config.params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
    let digest = roster.commitment(4).unwrap();
    let mut altered = enrollment().1;
    *altered.last_mut().unwrap() ^= 1;
    let mismatch = include(node, digest, Some(altered)).await;
    assert!(node.api().palw_mad2_admission_authority(mismatch).is_err());
    let (bootstrap, payload) = enrollment();
    assert_eq!(node.config.params.private_mad2_plan(), Some(bootstrap.id()));
    assert_eq!(node.config.params.private_tb1_bootstrap_plan(), Some(bootstrap.id()));
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(chain_id.as_bytes(), Some(roster.genesis));
    bootstrap.rounds(chain.as_bytes()).unwrap();
    let payload_bytes = payload.len();
    let (_, before) = node.chain.tip_state();
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    let txs = stable_panel::evidence_transactions(node, [payload]);
    let candidate = stable_panel::heartbeat_with_transactions(node, miner, txs);
    let enrolled_block = node.take(candidate, "genesis-assigned MAD2 enrollment").await;
    await_certificate_fixture_checkpoint(node, &enrolled_block.header).await;
    let authority = enrolled_block.hash();
    let receipt = node.api().palw_mad2_admission_authority(authority).unwrap().unwrap();
    assert_eq!((receipt.block, receipt.marker, receipt.policy, receipt.version), (authority, digest, Hash64::from_u64_word(2), 1));
    let lookup = |parent, sig| read_exec_registration_vote(node.api().as_ref(), parent, context, sig, wire);
    assert!(lookup(authority, signature).unwrap().is_none());
    assert_eq!(
        inputs.pre_draw_registration_vote(node.api().as_ref(), authority, slot, wire).unwrap_err().to_string(),
        "EXEC registration window closed"
    );
    assert!(inputs.pre_draw_registration_vote(node.api().as_ref(), authority, u64::MAX, wire).is_err());
    assert_eq!(
        inputs.pre_draw_registration_vote(node.api().as_ref(), tip, slot, wire).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(lookup(tip, signature).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    let wrong_signature = ml_dsa_87::MLDSA87Signature::new([0; _]);
    assert!(lookup(authority, &wrong_signature).is_err());
    let (_, enrolled) = node.chain.tip_state();
    let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(authority).unwrap();
    let restored = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&enrolled, &journal, &node.bundle.state).unwrap();
    assert_eq!(restored.state_root(), before.state_root());
    assert!(restored.mad2_admission_authority().is_none());
    let enrollment = AdmissionEnrollment { accepting_block: authority, authorized_marker: digest, max_roster: 4 };
    let proposal = Proposal {
        id: tip,
        descriptor: model.descriptor,
        kernel_contract: kernel,
        requested: ModelClass::Additional,
        origin: ModelClass::Additional,
        policy: Hash64::from_u64_word(2),
        policy_version: 1,
        generation: 1,
        deadline_exclusive: node.chain.daa_of(authority) + 100,
    };
    let wrong_policy = Proposal { policy_version: 2, ..proposal };
    let alternate = include(node, wrong_policy.commitment(authority, digest), Some(wrong_policy.evidence_payload().unwrap())).await;
    assert!(OpenProposal::read(node.api().as_ref(), &roster, &enrollment, &wrong_policy, alternate).is_err());
    let wrong = Proposal { kernel_contract: Hash64::default(), ..proposal };
    let wrong_anchor = include(node, wrong.commitment(authority, digest), Some(wrong.evidence_payload().unwrap())).await;
    assert!(OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &enrollment, &wrong, wrong_anchor, model, wire).is_err());
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    for payload in
        [wrong_policy.evidence_payload().unwrap(), Proposal { deadline_exclusive: 0, ..proposal }.evidence_payload().unwrap()]
    {
        let block = stable_panel::evidence_template(node, miner.clone(), payload);
        let marker = kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&block.transactions[0].payload)
            .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker);
        assert!(marker.is_none());
    }
    let txs = stable_panel::evidence_transactions(node, [proposal.evidence_payload().unwrap()]);
    let opening = stable_panel::heartbeat_with_transactions(node, miner, txs);
    let opening = node.take(opening, "assigned MAD2 proposal template").await;
    await_certificate_fixture_checkpoint(node, &opening.header).await;
    let anchor = opening.hash();
    let evidence_only = OpenProposal::read(node.api().as_ref(), &roster, &enrollment, &proposal, anchor).unwrap();
    let opened = OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &enrollment, &proposal, anchor, model, wire).unwrap();
    {
        let path = dir.path().join("mad2-pending-checkpoint");
        node.api().checkpoint_database(&path);
        let cold = stable_panel::reopen_checkpoint(&node.config, &path);
        let vp = cold.virtual_processor();
        let mut prune = rocksdb::WriteBatch::default();
        for hash in [authority, anchor] {
            vp.block_transactions_store.delete_batch(&mut prune, hash).unwrap();
        }
        vp.db.write(prune).unwrap();
        assert!(cold.get_block(anchor).is_err() && cold.get_block(authority).is_err());
        let pending = OpenProposal::read_registered_qf1(cold.as_ref(), &roster, &enrollment, &proposal, anchor, model, wire).unwrap();
        assert!(OpenProposal::read_registered_qf1(cold.as_ref(), &roster, &enrollment, &wrong, anchor, model, wire).is_err());
        let sig = pending.sign_vote(cold.as_ref(), dir.path(), 0, &keys[0], Vote::Yes, [67; 32]).unwrap();
        ml_dsa_87::verify(
            &keys[0].verification_key,
            &opened.ballot(Vote::Yes),
            kaspa_consensus_core::palw_tb1::mad2_quorum::SIGN_DOMAIN,
            &sig,
        )
        .unwrap();
        assert!(pending.sign_vote(cold.as_ref(), dir.path(), 0, &keys[0], Vote::No, [67; 32]).is_err());
    }
    let sigs = keys[..3]
        .iter()
        .enumerate()
        .map(|(i, key)| opened.sign_vote(node.api().as_ref(), dir.path(), i as u32, key, Vote::Yes, [66; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows = sigs.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let (marker, payload) = opened.quorum_publication(Vote::Yes, &rows).unwrap();
    let legacy_bytes = payload.len();
    let mut incomplete = payload.clone();
    incomplete.pop();
    let incomplete_block = include(node, marker, Some(incomplete)).await;
    let payload = opened.assigned_quorum_payload(Vote::Yes, &rows).unwrap();
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    let decision_offset = payload.len() - legacy_bytes + 8 + 64;
    let corruptions = [20, decision_offset, payload.len() - 1].map(|offset| {
        let mut corrupt = payload.clone();
        corrupt[offset] ^= 1;
        corrupt
    });
    let mut minority = payload.clone();
    minority.truncate(minority.len() - 4 - sigs[0].as_slice().len());
    for corrupt in corruptions.into_iter().chain([minority]) {
        let block = stable_panel::evidence_template(node, miner.clone(), corrupt);
        assert!(
            kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&block.transactions[0].payload)
                .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
                .is_none()
        );
    }
    // A miner can supply its own commitment without using the template builder.
    let mut forged = payload.clone();
    *forged.last_mut().unwrap() ^= 1;
    let forged_block = include(node, marker, Some(forged)).await;
    let (_, after_forgery) = node.chain.tip_state();
    assert_eq!(after_forgery.mad2_open_proposal(anchor), Some(proposal));
    assert!(after_forgery.mad2_verified_ballot(forged_block).is_none());
    let bytes = payload.len();
    assert!(bytes > legacy_bytes);
    let block = stable_panel::evidence_template(node, miner.clone(), payload.clone());
    let (_, pre_vote) = node.chain.tip_state();
    let block = node.take(block, "MAD2 native quorum template").await;
    await_certificate_fixture_checkpoint(node, &block.header).await;
    let accepted = block.hash();
    // Slot 3 has never signed. A closed ballot must not consume its signing reservation.
    assert!(opened.sign_vote(node.api().as_ref(), dir.path(), 3, &keys[3], Vote::Yes, [67; 32]).is_err());
    assert!(opened.read_qf1_work_quorum(node.api().as_ref(), &work, accepted, Vote::Yes, &rows).is_err());
    let replay = stable_panel::evidence_template(node, miner, payload);
    assert!(
        kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&replay.transactions[0].payload)
            .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
            .is_none()
    );
    let (_, at_quorum) = node.chain.tip_state();
    assert!(at_quorum.mad2_open_proposal(anchor).is_none());
    let vote_row = at_quorum.mad2_verified_ballot(accepted).unwrap();
    assert_eq!(at_quorum.mad2_latest_quorum(proposal.generation_scope()), Some((accepted, vote_row)));
    for other in [wrong_policy, wrong, Proposal { requested: ModelClass::ForkDesignated, ..proposal }] {
        assert!(at_quorum.mad2_latest_quorum(other.generation_scope()).is_none());
    }
    assert_eq!((vote_row.anchor, vote_row.proposal, vote_row.yes, vote_row.marker), (anchor, proposal, true, marker));
    assert!(at_quorum.mad2_verified_ballot(incomplete_block).is_none());
    let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(accepted).unwrap();
    let previous = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&at_quorum, &journal, &node.bundle.state).unwrap();
    assert_eq!(previous.state_root(), pre_vote.state_root());
    assert_eq!(previous.mad2_open_proposal(anchor), Some(proposal));
    assert!(previous.mad2_verified_ballot(accepted).is_none());
    use kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2;
    for snapshot in [&previous, &at_quorum] {
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(snapshot)).unwrap();
        let restored = borsh::from_slice::<PalwStateCarriageV2>(&bytes)
            .unwrap()
            .into_state(&node.bundle.state, Some(snapshot.state_root()))
            .unwrap();
        assert_eq!(restored.state_root(), snapshot.state_root());
        assert_eq!(restored.mad2_open_proposal(anchor), snapshot.mad2_open_proposal(anchor));
        assert_eq!(restored.mad2_verified_ballot(accepted), snapshot.mad2_verified_ballot(accepted));
    }
    let current = node.vp().resolve_private_moe2_award_work(&at_quorum, source, work_wire).unwrap();
    assert_eq!(current.key(), work.key());
    assert!(evidence_only.read_qf1_work_quorum(node.api().as_ref(), &current, accepted, Vote::Yes, &rows).is_err());
    assert_eq!(opened.read_qf1_work_quorum(node.api().as_ref(), &current, accepted, Vote::Yes, &rows).unwrap(), Vote::Yes);
    assert!(read_published_qf1_work_vote(node.api().as_ref(), &roster, &enrollment, &current, anchor).is_err());
    let incomplete = read_published_qf1_work_vote(node.api().as_ref(), &roster, &enrollment, &current, incomplete_block).unwrap_err();
    assert_eq!(incomplete.to_string(), "invalid MAD2 signature payload length");
    let verified = read_published_qf1_work_vote(node.api().as_ref(), &roster, &enrollment, &current, accepted).unwrap();
    assert_eq!(
        (verified.parent(), verified.anchor(), verified.accepted(), *verified.proposal(), verified.decision()),
        (accepted, anchor, accepted, proposal, Vote::Yes)
    );
    // Reopen a separate checkpoint and reconstruct the work from its native rows.
    // The native readback uses the selected-parent ballot and registered work.
    let checkpoint = dir.path().join("mad2-vote-checkpoint");
    node.api().checkpoint_database(&checkpoint);
    let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
    let vp = cold.virtual_processor();
    let (cold_tip, cold_state) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
    assert_eq!(cold_tip, accepted);
    assert_eq!(cold_state.state_root(), at_quorum.state_root());
    let cold_work = vp.resolve_private_moe2_award_work(&cold_state, source, work_wire).unwrap();
    let read_cold = || read_native_qf1_work_vote(cold.as_ref(), &chain_id, roster.genesis, &cold_work, accepted);
    let vote = read_cold().unwrap();
    assert_eq!(read_latest_qf1_work_vote(cold.as_ref(), &cold_work).unwrap(), Some(read_cold().unwrap()));
    assert_eq!(
        inputs.pre_draw_registration_vote(cold.as_ref(), accepted, slot, wire).unwrap_err().to_string(),
        "EXEC registration window closed"
    );
    assert_eq!(vote, verified);
    assert_eq!(read_exec_registration_vote(cold.as_ref(), accepted, context, signature, wire).unwrap(), Some(verified));
    assert!(read_exec_registration_vote(cold.as_ref(), accepted, &context[1..], signature, wire).is_err());
    assert!(read_exec_registration_vote(cold.as_ref(), accepted, context, signature, &changed_wire).is_err());

    let mut batch = rocksdb::WriteBatch::default();
    vp.block_transactions_store.delete_batch(&mut batch, authority).unwrap();
    vp.db.write(batch).unwrap();
    assert_eq!(read_cold().unwrap(), vote);
    peer_log!(
        "MAD2 cold authority receipt={} enrollment_payload={payload_bytes} genesis_payload={} missing_authority_body_verified=true",
        borsh::object_length(&receipt).unwrap(),
        node.config.params.genesis.coinbase_payload.len()
    );
    let mut batch = rocksdb::WriteBatch::default();
    vp.block_transactions_store.delete_batch(&mut batch, anchor).unwrap();
    vp.db.write(batch).unwrap();
    assert_eq!(read_cold().unwrap(), vote);
    assert!(read_published_qf1_work_vote(cold.as_ref(), &roster, &enrollment, &cold_work, accepted).is_err());
    let mut batch = rocksdb::WriteBatch::default();
    vp.block_transactions_store.delete_batch(&mut batch, accepted).unwrap();
    vp.db.write(batch).unwrap();
    assert_eq!(read_native_qf1_work_vote(cold.as_ref(), &chain_id, roster.genesis, &cold_work, accepted).unwrap(), vote);
    assert_eq!(opened.read_qf1_work_quorum(cold.as_ref(), &cold_work, accepted, Vote::Yes, &rows).unwrap(), Vote::Yes);
    assert!(opened.read_qf1_work_quorum(cold.as_ref(), &cold_work, accepted, Vote::No, &rows).is_err());
    assert!(read_native_qf1_work_vote(cold.as_ref(), &chain_id, Hash64::default(), &cold_work, accepted).is_err());
    assert!(read_native_qf1_work_vote(cold.as_ref(), &chain_id, roster.genesis, &cold_work, incomplete_block).is_err());
    peer_log!(
        "MAD2 retained vote row={} opening_row={} restored_without_three_bodies=true",
        borsh::object_length(&vote_row).unwrap(),
        borsh::object_length(&proposal).unwrap()
    );
    if std::env::var_os("MISAKA_PRIVATE_FOW1_PRODUCER_CONSENT").is_some() {
        let claim = source.reference.claim;
        let original = cold_state.qf1_original_receipt(claim).unwrap().0;
        let mut batch = rocksdb::WriteBatch::default();
        vp.block_transactions_store.delete_batch(&mut batch, original).unwrap();
        vp.db.write(batch).unwrap();
        assert!(cold.get_block(original).is_err());
        let (_, retained) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
        assert_eq!(retained.qf1_original_producer(claim, original), Some(node.chain.bonds[0]));
        assert_eq!(retained.state_root(), at_quorum.state_root());
    }
    use kaspa_consensus_core::palw_state_v2::Mad2Undecided;
    let mut miner = new_miner_data();
    miner.extra_data.clear();
    let preview = stable_panel::heartbeat(node, miner.clone());
    let expiring = Proposal { id: accepted, deadline_exclusive: preview.header.daa_score + 1, ..proposal };
    let block = stable_panel::evidence_template(node, miner.clone(), expiring.evidence_payload().unwrap());
    let block = node.take(block, "MAD2 last open DAA").await;
    await_certificate_fixture_checkpoint(node, &block.header).await;
    let expiring_anchor = block.hash();
    let (_, live) = node.chain.tip_state();
    assert_eq!(live.mad2_undecided(expiring_anchor), Some(Mad2Undecided::Pending(expiring)));
    let open = OpenProposal::read(node.api().as_ref(), &roster, &enrollment, &expiring, expiring_anchor).unwrap();
    let sigs = keys[..3]
        .iter()
        .enumerate()
        .map(|(slot, key)| open.sign_vote(node.api().as_ref(), dir.path(), slot as u32, key, Vote::Yes, [77; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows =
        sigs.iter().enumerate().map(|(slot, signature)| AdmissionSignature { slot: slot as u32, signature }).collect::<Vec<_>>();
    let payload = open.assigned_quorum_payload(Vote::Yes, &rows).unwrap();
    let marker = open.quorum_marker(Vote::Yes, &rows).unwrap();
    // Multiple consecutive heartbeat blocks can share one DAA score.
    for _ in 0..16 {
        let next = stable_panel::heartbeat(node, miner.clone());
        if next.header.daa_score >= expiring.deadline_exclusive {
            break;
        }
        let next = node.take(next, "MAD2 before exclusive deadline").await;
        await_certificate_fixture_checkpoint(node, &next.header).await;
    }
    let (_, before_expiry) = node.chain.tip_state();
    assert_eq!(before_expiry.mad2_undecided(expiring_anchor), Some(Mad2Undecided::Pending(expiring)));
    let late = stable_panel::evidence_template(node, miner, payload.clone());
    assert_eq!(late.header.daa_score, expiring.deadline_exclusive);
    assert!(
        kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&late.transactions[0].payload)
            .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
            .is_none()
    );
    let late_block = include(node, marker, Some(payload)).await;
    let (_, expired) = node.chain.tip_state();
    assert_eq!(expired.last_point().unwrap().daa_score, expiring.deadline_exclusive);
    assert_eq!(expired.mad2_undecided(expiring_anchor), Some(Mad2Undecided::Expired(expiring)));
    assert!(expired.mad2_open_proposal(expiring_anchor).is_none());
    assert!(expired.mad2_verified_ballot(late_block).is_none());
    assert!(open.sign_vote(node.api().as_ref(), dir.path(), 3, &keys[3], Vote::No, [78; 32]).is_err());
    assert_eq!(expired.mad2_verified_ballot(accepted), Some(vote_row));
    let snapshot_bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&expired)).unwrap();
    let snapshot = borsh::from_slice::<PalwStateCarriageV2>(&snapshot_bytes)
        .unwrap()
        .into_state(&node.bundle.state, Some(expired.state_root()))
        .unwrap();
    assert_eq!(snapshot.mad2_undecided(expiring_anchor), Some(Mad2Undecided::Expired(expiring)));
    let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(late_block).unwrap();
    let restored = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&expired, &delta, &node.bundle.state).unwrap();
    assert_eq!(restored.state_root(), before_expiry.state_root());
    assert_eq!(restored.mad2_undecided(expiring_anchor), Some(Mad2Undecided::Pending(expiring)));
    peer_log!("MAD2 undecided expiry at DAA {} restored from snapshot and reversed", expiring.deadline_exclusive);
    // A later decided generation supersedes the historical YES. Replaying
    // an independently opened older case must not move the generation back.
    let mut latest_block = accepted;
    for (generation, decision) in [(2, Vote::No), (1, Vote::Yes), (2, Vote::Yes)] {
        let next = Proposal { generation, id: node.chain.tip_state().0, ..proposal };
        let mut miner = new_miner_data();
        miner.extra_data.clear();
        let opening = stable_panel::evidence_template(node, miner.clone(), next.evidence_payload().unwrap());
        let opening = node.take(opening, "MAD2 review opening").await;
        await_certificate_fixture_checkpoint(node, &opening.header).await;
        let open =
            OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &enrollment, &next, opening.hash(), model, wire).unwrap();
        let signatures = keys[..3]
            .iter()
            .enumerate()
            .map(|(slot, key)| open.sign_vote(node.api().as_ref(), dir.path(), slot as u32, key, decision, [82; 32]).unwrap())
            .collect::<Vec<_>>();
        let rows = signatures
            .iter()
            .enumerate()
            .map(|(slot, signature)| AdmissionSignature { slot: slot as u32, signature })
            .collect::<Vec<_>>();
        let block = stable_panel::evidence_template(node, miner, open.assigned_quorum_payload(decision, &rows).unwrap());
        let (_, before) = node.chain.tip_state();
        let block = node.take(block, "MAD2 review quorum").await;
        await_certificate_fixture_checkpoint(node, &block.header).await;
        let (_, after) = node.chain.tip_state();
        if latest_block == accepted {
            latest_block = block.hash();
        }
        let work = node.vp().resolve_private_moe2_award_work(&after, source, work_wire).unwrap();
        let latest = read_latest_qf1_work_vote(node.api().as_ref(), &work).unwrap().unwrap();
        assert_eq!((latest.accepted(), latest.proposal().generation, latest.decision()), (latest_block, 2, Vote::No));
        assert_eq!(read_exec_registration_vote(node.api().as_ref(), block.hash(), context, signature, wire).unwrap(), Some(latest));
        let historical = read_native_qf1_work_vote(node.api().as_ref(), &chain_id, roster.genesis, &work, block.hash()).unwrap();
        assert_eq!((historical.proposal().generation, historical.decision()), (generation, decision));
        assert_eq!(after.mad2_verified_ballot(accepted), Some(vote_row));
        let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(block.hash()).unwrap();
        let rollback = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&after, &delta, &node.bundle.state).unwrap();
        assert_eq!(rollback.state_root(), before.state_root());
        assert_eq!(rollback.mad2_latest_quorum(next.generation_scope()), before.mad2_latest_quorum(next.generation_scope()));
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&after)).unwrap();
        let restored = borsh::from_slice::<PalwStateCarriageV2>(&bytes)
            .unwrap()
            .into_state(&node.bundle.state, Some(after.state_root()))
            .unwrap();
        assert_eq!(restored.mad2_latest_quorum(next.generation_scope()), after.mad2_latest_quorum(next.generation_scope()));
    }
    peer_log!("MAD2 generation 2 NO retained after later generations 1 and 2 YES; snapshot and rollback verified");
    peer_log!("MAD2 public vote bytes={bytes} proposal_bytes={}", proposal.evidence_payload().unwrap().len());
    peer_log!("MAD2 registered QF1 quorum block={accepted} descriptor={} kernel={kernel} work={}", model.descriptor, current.key());
    let (_, tip) = node.chain.tip_state();
    burn_preflight(node, model, &tip, accepted, source, work_wire).await;
}
