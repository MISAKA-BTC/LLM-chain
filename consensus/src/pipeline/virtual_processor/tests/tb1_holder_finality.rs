//! The RFC-0012 rig supplies its test-only mature work fact. Fork choice,
//! executed headers, settlement generations and withdrawal readback are native.
//! VSS outcomes, allocated resources and the schedule are fixture inputs.
//! Each native database resolves the closure from the same accepted close block.
use super::*;
#[path = "tb1_qf1_decision_court.rs"]
mod decision_court;
#[path = "tb1_qf1_embedding_fixture.rs"]
mod embedding;
#[path = "tb1_exec_input.rs"]
mod exec_input;
#[path = "tb1_qf1_input_court.rs"]
mod input_court;
#[path = "tb1_qf1_prediction_fixture.rs"]
mod prediction;
#[path = "tb1_qf1_readout_court.rs"]
mod readout_court;
use kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome;
use kaspa_rpc_core::RpcRawBlock;
use misaka_palw_remote::tb1_exposure::exec_input::{ExecInputBatch, QualifiedExecPanel, REGISTRATION_DOMAIN, SignedExecInput};
use misaka_palw_remote::tb1_exposure::publication::{PublicationLimits, PublishedRelease, batch_commitment, release_batch_payload};
use misaka_palw_remote::tb1_exposure::qf1::Qf1Use;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

// Format each record before writing it. Several processes share stderr.
macro_rules! peer_log {
    ($($arg:tt)*) => {{
        let mut line = format!($($arg)*);
        line.push('\n');
        std::io::stderr().lock().write_all(line.as_bytes()).unwrap();
    }};
}

#[path = "mad2_common_registration.rs"]
mod common_registration;

#[path = "mad2_registered_qf1.rs"]
mod mad2_registered_qf1;

#[path = "qf1_material_process.rs"]
mod material_process;

#[path = "tb1_model_audit.rs"]
mod model_audit;

#[path = "tb1_moe2_offers.rs"]
mod offers;

#[path = "tb1_stable_panel.rs"]
mod stable_panel;

#[tokio::test]
async fn private_moe2_marked_coinbase_requires_a_winning_right_on_normal_acceptance() {
    use crate::pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration;
    use kaspa_consensus_core::coinbase::{MOE2_EXEC_AWARD_MARKER_TAG, private_moe2_award_marker};

    let mut named = MOE2_EXEC_AWARD_MARKER_TAG.to_vec();
    named.extend_from_slice(&[7; 64]);
    assert_eq!(private_moe2_award_marker(&named), Ok(Some([7; 64])));

    let mut legacy = named.clone();
    legacy.truncate(64);
    assert_eq!(private_moe2_award_marker(&legacy), Ok(None));
    let anchor = kaspa_consensus_core::palw_exec_v2_anchor::PalwExecV2AnchorV1 {
        heads: vec![Hash64::from_u64_word(1)],
        count: 1,
        root: Hash64::from_u64_word(2),
    };
    let trailer = anchor.trailer();
    assert_eq!(private_moe2_award_marker(&[named.as_slice(), &trailer].concat()), Ok(Some([7; 64])));
    assert_eq!(private_moe2_award_marker(&[legacy.as_slice(), &trailer].concat()), Ok(None));
    let malformed = named[..named.len() - 1].to_vec();
    assert!(private_moe2_award_marker(&malformed).is_err());

    let isolated = parts_custom(Some(FENCE), false, |p| arm_private_registration(p, false));
    let mut node = Rig::new(&isolated, 0x12_c500_1000);
    stable_panel::arm(&mut node);
    for _ in 0..6 {
        if node.chain.daa_of(node.chain.sink()) >= 1 {
            break;
        }
        stable_panel::next(&mut node, 0).await;
    }
    let parent = node.chain.sink();
    let root = node.chain.tip_state().1.state_root();
    assert!(node.chain.daa_of(parent) >= 1);
    for extra in [named.clone(), malformed] {
        let mut miner = new_miner_data();
        miner.extra_data = extra;
        let block = stable_panel::heartbeat(&mut node, miner).to_immutable();
        let hash = block.hash();
        assert_ne!(hash, parent);
        assert!(block.header.daa_score >= 1);
        node.api().validate_and_insert_block(block).virtual_state_task.await.unwrap();
        assert_eq!(node.api().block_status(hash), BlockStatus::StatusDisqualifiedFromChain);
        assert_eq!(node.chain.sink(), parent);
        assert_eq!(node.chain.tip_state().1.state_root(), root);
    }
    let mut miner = new_miner_data();
    miner.extra_data = legacy;
    let block = stable_panel::heartbeat(&mut node, miner);
    node.take(block, "bare TB1 marker with the MOE2 prefix").await;

    use kaspa_consensus_core::{
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{Transaction, TransactionInput, TransactionOutput},
    };
    let parent = node.chain.sink();
    let root = node.chain.tip_state().1.state_root();
    let reference = Moe2AwardReference {
        claim: Hash64::from_u64_word(51),
        attempt: [3; 32],
        close: parent,
        slot: 2,
        reservation: Hash64::from_u64_word(52),
    };
    let funding = &isolated.3[3];
    for payload in [reference.encode().to_vec(), reference.encode_with_registration(&[1]).unwrap()] {
        let mut tx = Transaction::new(
            crate::constants::TX_VERSION,
            vec![TransactionInput::new(funding.0, vec![], 0, 1)],
            vec![TransactionOutput::new(funding.1.amount - 2_000_000, super::super::t12_round_lane_e2e::card_payout_spk(3))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        super::super::t12_round_lane_e2e::sign_spend(&mut tx, funding.1.clone(), 3, node.config.params.storage_mass_parameter);
        let id = tx.id();
        let mut miner = new_miner_data();
        miner.extra_data = named.clone();
        let block = stable_panel::heartbeat_with_transactions(&mut node, miner, vec![tx]).to_immutable();
        assert!(block.transactions.iter().any(|tx| tx.id() == id));
        let hash = block.hash();
        node.api().validate_and_insert_block(block).virtual_state_task.await.unwrap();
        assert_eq!(node.api().block_status(hash), BlockStatus::StatusDisqualifiedFromChain);
        assert_eq!(node.chain.sink(), parent);
        assert_eq!(node.chain.tip_state().1.state_root(), root);
    }

    let original_profile = parts(Some(FENCE));
    let mut original = Rig::new(&original_profile, 0x12_c500_2000);
    assert_eq!(original.config.params.private_moe2_registration_from(), None);
    stable_panel::arm(&mut original);
    let mut miner = new_miner_data();
    miner.extra_data = named;
    let block = stable_panel::heartbeat(&mut original, miner);
    original.take(block, "ordinary miner data on the original profile").await;
}

#[tokio::test]
async fn private_tb1_preparation_reads_ready_from_accepted_blocks() {
    native_preparation(PreparationFixture::Legacy).await;
}

#[tokio::test]
async fn private_tb1_certifies_pruned_panel_from_native_ready() {
    native_preparation(PreparationFixture::RetainedPanel).await;
}

#[tokio::test]
async fn private_tb1_panel_close_after_exec_body_pruning() {
    native_preparation(PreparationFixture::RetainedExecRoots).await;
}

#[tokio::test]
#[ignore = "requires the registered tokenizer named by MISAKA_PRIVATE_QF1_TOKENIZER"]
async fn private_mad2_intent_from_native_ready() {
    native_preparation(PreparationFixture::Intent).await;
}

enum PreparationFixture {
    Legacy,
    Intent,
    RetainedPanel,
    RetainedExecRoots,
}

async fn native_preparation(profile: PreparationFixture) {
    let with_intent = matches!(profile, PreparationFixture::Intent);
    use crate::pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration;
    use kaspa_consensus_core::palw_tb1::{
        bootstrap::{Tb1BootstrapPlan, verify_bootstrap_preparation},
        panel_close::PanelConsumerCommitment,
        panel_reply_carrier::replay_policy_id,
        publication::{BranchPublicationGate, ExecCertificateReference, PanelCertificateReference, with_published_batch},
        qualification::Tb1PublishedReadyWindow,
        ready_carrier::encode_ready,
        vss_holder::VssHolder,
        vss_public::{VSS_PUBLIC_CONTEXT, VssBroadcast, VssPublicWindow, resolve_vss_end, vss_broadcast_message},
    };
    use kaspa_consensus_core::{palw_g14_gates_v1::palw_private_moe2_tb1_panel_genesis, palw_state_v2::revert_delta_v2};
    use misaka_palw_remote::tb1_exposure::delivery::HolderBatch;

    let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
    let public = keys.each_ref().map(|key| key.verification_key.clone());
    let plan = Tb1BootstrapPlan {
        isolation: Hash64::from_u64_word(64),
        holder_keys: public.each_ref().map(|key| key.as_slice().try_into().unwrap()),
        exchange_blue: 1,
        complaint_blue: 3,
        reveal_blue: 4,
        consistent_blue: 6,
        ready_blue: 13,
        // Leave room for the EXEC close to reach the pruning boundary and
        // for its two publication blocks before the PANEL close score.
        // In the retained PANEL case, release starts more than one 64-header
        // worker scan after close. A restarted exposed holder must deliver on its first poll.
        rounds: [[17, 25, 48], if matches!(profile, PreparationFixture::RetainedPanel) { [64, 144, 200] } else { [64, 78, 120] }],
    };
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (plan, enrollment_payload) = if with_intent { mad2_registered_qf1::enrollment_after_prefix(10) } else { (plan, Vec::new()) };
    let policy = native_fixture_panel_policy().0;
    let mut parts = parts_custom(Some(FENCE), false, |p| {
        let base = p.genesis.clone();
        arm_private_registration(p, with_intent);
        p.genesis = if with_intent {
            kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_exec_intent_genesis(&base, &plan, policy.id())
        } else if matches!(profile, PreparationFixture::RetainedExecRoots) {
            kaspa_consensus_core::palw_g14_gates_v1::palw_private_retained_exec_roots_genesis(&base, &plan, policy.id())
        } else if matches!(profile, PreparationFixture::RetainedPanel) {
            kaspa_consensus_core::palw_g14_gates_v1::palw_private_retained_panel_genesis(&base, &plan, policy.id())
        } else {
            palw_private_moe2_tb1_panel_genesis(&base, plan.id(), policy.id())
        }
        .unwrap();
    });
    assert_eq!(
        parts.0.params.private_retained_panel_draw(),
        matches!(profile, PreparationFixture::RetainedPanel | PreparationFixture::RetainedExecRoots)
    );
    assert_eq!(parts.0.params.private_retained_exec_roots(), matches!(profile, PreparationFixture::RetainedExecRoots));
    parts.0.params.blockrate.finality_depth = 1;
    parts.0.params.blockrate.pruning_depth = 12;
    parts.0.is_archival = true;
    if with_intent {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &parts.0.params.palw_consensus_mode else {
            unreachable!()
        };
        parts.1 = bundle.clone();
    }
    let mut node = Rig::new(&parts, 0x12_c501_0000);
    assert_eq!(node.config.params.private_tb1_bootstrap_plan(), Some(plan.id()));
    stable_panel::arm(&mut node);
    async fn capture(node: &Rig, point: Hash64) {
        tokio::time::timeout(Duration::from_secs(5), model_audit::await_pruning_capture(node, point))
            .await
            .expect("archival bootstrap fixture captured the advertised pruning point");
    }
    let intent = if with_intent {
        use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::write_program_disclosure;
        let (artifact, norm) = prediction::artifact(&dir.path().join("vote.palwtir"));
        let bound = prediction::bind(&artifact, norm);
        let id = bound.identity();
        let class = artifact.class().unwrap();
        let meta = prediction::readout_metadata(norm, b"unit scale");
        let model = ReadoutRegistration {
            class: id.class,
            artifact: id.inventory,
            tokenizer: class.tokenizer_id,
            descriptor: id.descriptor,
            max_leaves: 400_000,
        };
        let mut program = Vec::new();
        write_program_disclosure(&mut program, &class.layout, &meta).unwrap();
        let prefix = super::super::g14_registration_e2e::tb1_registration_prefix(&parts, class.clone(), id.inventory).await;
        for block in prefix {
            stable_panel::arrive(&mut node, block, "model registered before VSS").await;
        }
        let voted = mad2_registered_qf1::vote_before_preparation(&mut node, dir.path(), enrollment_payload, &model, &program).await;
        while node.api().get_header(node.chain.sink()).unwrap().blue_score + 1 < plan.exchange_blue {
            stable_panel::next(&mut node, 0).await;
        }
        let payload =
            kaspa_consensus_core::palw_tb1::moe2_exec_close::ballot_program_payload(model.descriptor, &class.layout, &meta).unwrap();
        Some((model, voted, payload))
    } else {
        None
    };
    let exchange_end = stable_panel::next(&mut node, 0).await;
    capture(&node, exchange_end.header.pruning_point).await;
    let phase_start = exchange_end.header.blue_score;
    assert_eq!(phase_start, plan.exchange_blue);
    let after = plan.consistent_blue;
    let deadline = plan.ready_blue;
    let coordinates = Tb1BootstrapPlan::coordinates();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
    let [exec, panel] = plan.rounds(node.domain.as_bytes()).unwrap();
    let dealers = [0, 1, 2];
    let exec_ref = exec.id();
    let panel_ref = panel.id();
    let window = VssPublicWindow {
        exchange_end: exchange_end.hash(),
        complaints_end: phase_start + 2,
        reveals_end: phase_start + 3,
        consistent_end: after,
    };
    let publish = |node: &mut Rig, payloads| {
        let txs = stable_panel::evidence_transactions(node, payloads);
        stable_panel::heartbeat_with_transactions(node, new_miner_data(), txs)
    };
    let signed = |dealer, sender, cut, broadcast| {
        let mut message = vss_broadcast_message(&panel_ref, dealer, sender, cut, broadcast);
        let signature = ml_dsa_87::sign(&keys[sender as usize].signing_key, &message, VSS_PUBLIC_CONTEXT, [17; 32]).unwrap();
        message.extend_from_slice(signature.as_slice());
        message
    };
    let custody = kaspa_database::utils::get_kaspa_tempdir();
    let storage_keys = [[51; 32], [52; 32], [53; 32], [54; 32]];
    for (slot, key) in keys.iter().enumerate() {
        for id in [&exec_ref, &panel_ref] {
            Tb1ExposureJournal::provision(custody.path(), id, &key.verification_key, slot as u32).unwrap();
        }
    }
    use misaka_palw_remote::tb1_exposure::vss_link::{BootstrapVssLink, Phase};
    fn exchange<T>(
        send: impl FnOnce(&mut std::net::TcpStream) -> std::io::Result<()> + Send,
        receive: impl FnOnce(&mut std::net::TcpStream) -> std::io::Result<T>,
    ) -> T {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut writer = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut reader, _) = listener.accept().unwrap();
        for stream in [&writer, &reader] {
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        std::thread::scope(|scope| {
            let sent = scope.spawn(move || send(&mut writer));
            let received = receive(&mut reader);
            sent.join().unwrap().unwrap();
            received.unwrap()
        })
    }
    let open = |slot: usize| Tb1ExposureJournal::resume(custody.path(), &panel_ref, &public[slot], slot as u32).unwrap();
    let link = |sender, recipient, phase| {
        BootstrapVssLink::new(&node.config.params, &plan, Tb1MiningPurpose::Panel, 2, sender as u32, recipient as u32, phase).unwrap()
    };
    // Each honest dealer provisions its own independent polynomial once. All
    // remote inputs cross authenticated streams before their actors are reopened.
    let mut honest = std::collections::BTreeMap::new();
    for round in [&exec, &panel] {
        let id = round.id();
        for dealer in dealers {
            if id == panel_ref && dealer == 2 {
                continue;
            }
            let route = |sender: usize, recipient: usize, phase| {
                BootstrapVssLink::new(&node.config.params, &plan, round.purpose, dealer as u32, sender as u32, recipient as u32, phase)
                    .unwrap()
            };
            let open = |slot: usize| Tb1ExposureJournal::resume(custody.path(), &id, &public[slot], slot as u32).unwrap();
            let own = route(dealer, (dealer + 1) % 4, Phase::Dealer);
            assert_eq!(
                own.local_dealer_pair(&open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
            own.provision_dealer(&mut open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap();
            let original = own.local_dealer_pair(&open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap();
            own.provision_dealer(&mut open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap();
            assert_eq!(original, own.local_dealer_pair(&open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap());
            assert!(own.local_dealer_pair(&open(dealer), &keys[dealer], &[0; 32]).is_err());
            let pairs = std::array::from_fn::<_, 4, _>(|slot| {
                if slot == dealer {
                    return own.local_dealer_pair(&open(dealer), &keys[dealer], &storage_keys[dealer]).unwrap();
                }
                let link = route(dealer, slot, Phase::Dealer);
                exchange(
                    |s| link.send_stored_dealer_pair(s, &mut open(dealer), &keys[dealer], &storage_keys[dealer]),
                    |s| link.receive_dealer_pair(s, &mut open(slot), &keys[slot], &storage_keys[slot]),
                );
                link.reopen_dealer_pair(&open(slot), &keys[slot], &storage_keys[slot]).unwrap()
            });
            let mut actors: Vec<_> = pairs
                .iter()
                .enumerate()
                .map(|(i, (r, c))| VssHolder::new(roster, id, dealer as u32, i as u32, r, c).unwrap())
                .collect();
            for recipient in 0..4 {
                for sender in (0..4).filter(|&i| i != recipient) {
                    let (low, high) = actors.split_at_mut(sender.max(recipient));
                    let (from, to) = if sender < recipient { (&low[sender], &mut high[0]) } else { (&high[0], &mut low[recipient]) };
                    let link = route(sender, recipient, Phase::CrossCheck);
                    exchange(
                        |s| link.send_cross_check(s, &mut open(sender), &keys[sender], &storage_keys[sender], from),
                        |s| link.receive_cross_check(s, &mut open(recipient), &keys[recipient], &storage_keys[recipient], to),
                    );
                }
                assert!(actors[recipient].complaint_messages(exchange_end.hash()).unwrap().is_empty());
            }
            honest.insert((id, dealer), pairs);
        }
    }
    // S(x,y) = 7 + x + 2y; the dealer gives holder 0 an inconsistent
    // pair before later revealing the correct pair to resolve its complaints.
    let pairs = std::array::from_fn::<_, 4, _>(|holder| {
        let x = holder + 1;
        let offset = if holder == 0 { 3 } else { 0 };
        let pair = ([field(7 + 2 * x + offset), field(1)], [field(7 + x + offset), field(2)]);
        if holder == 2 {
            return pair;
        }
        let route = link(2, holder, Phase::Dealer);
        let received = exchange(
            |s| route.send_dealer_pair(s, &mut open(2), &keys[2], &storage_keys[2], pair.0, pair.1),
            |s| route.receive_dealer_pair(s, &mut open(holder), &keys[holder], &storage_keys[holder]),
        );
        if holder == 0 {
            // Fresh handles after delivery cannot reserve a changed row on retry.
            assert!(
                route
                    .send_dealer_pair(&mut std::io::Cursor::new(Vec::new()), &mut open(2), &keys[2], &storage_keys[2], pair.1, pair.0)
                    .unwrap_err()
                    .to_string()
                    .contains("conflicting VSS sequence")
            );
        }
        let restored = route.reopen_dealer_pair(&open(holder), &keys[holder], &storage_keys[holder]).unwrap();
        assert_eq!(restored, received);
        restored
    });
    let mut holders = pairs
        .iter()
        .enumerate()
        .map(|(slot, (row, column))| VssHolder::new(roster, panel_ref, 2, slot as u32, row, column).unwrap())
        .collect::<Vec<_>>();
    assert!(holders[0].complaint_messages(exchange_end.hash()).is_err());
    let messages: Vec<_> =
        holders.iter().map(|holder| (0..4).map(|peer| holder.cross_check_to(peer).unwrap()).collect::<Vec<_>>()).collect();
    for recipient in 0..holders.len() {
        for sender in (0..holders.len()).filter(|&i| i != recipient) {
            let (low, high) = holders.split_at_mut(sender.max(recipient));
            let (from, to) = if sender < recipient { (&low[sender], &mut high[0]) } else { (&high[0], &mut low[recipient]) };
            let route = link(sender, recipient, Phase::CrossCheck);
            // Redelivery after reopening both journals also goes through fresh key confirmation.
            for _ in 0..if (sender, recipient) == (1, 0) { 2 } else { 1 } {
                exchange(
                    |s| route.send_cross_check(s, &mut open(sender), &keys[sender], &storage_keys[sender], from),
                    |s| route.receive_cross_check(s, &mut open(recipient), &keys[recipient], &storage_keys[recipient], to),
                );
            }
        }
    }
    // A cold VSS actor starts without in-memory cross-checks. Recover each
    // authenticated input and use only the recovered actors for complaint/Ready.
    drop(holders);
    let mut holders: Vec<_> = pairs
        .iter()
        .enumerate()
        .map(|(slot, (row, col))| VssHolder::new(roster, panel_ref, 2, slot as u32, row, col).unwrap())
        .collect();
    for (slot, h) in holders.iter_mut().enumerate() {
        for peer in (0..4).filter(|&p| p != slot) {
            link(peer, slot, Phase::CrossCheck).reopen_cross_check(&open(slot), &keys[slot], &storage_keys[slot], h).unwrap();
        }
    }
    let sign_message = |slot: usize, mut message: Vec<u8>| {
        let signature = ml_dsa_87::sign(&keys[slot].signing_key, &message, VSS_PUBLIC_CONTEXT, [17; 32]).unwrap();
        message.extend_from_slice(signature.as_slice());
        message
    };
    let mut complaints: Vec<_> = holders
        .iter()
        .enumerate()
        .flat_map(|(slot, holder)| {
            holder.complaint_messages(exchange_end.hash()).unwrap().into_iter().map(move |message| sign_message(slot, message))
        })
        .collect();
    for sender in [0, 1] {
        complaints.push(signed(
            3,
            sender,
            exchange_end.hash(),
            VssBroadcast::Complaint { peer: 1 - sender, row_at_peer: field(6), column_at_peer: field(7) },
        ));
    }
    assert_eq!(complaints.len(), 8);
    for chunk in complaints.chunks(4) {
        let template = publish(&mut node, chunk.to_vec());
        let accepted = node.take(template, "conflicting joint VSS complaints").await;
        capture(&node, accepted.header.pruning_point).await;
    }
    let complaint_cut = node.chain.sink();
    let row = [field(9), field(1)];
    let column = [field(8), field(2)];
    let reveal = signed(2, 2, complaint_cut, VssBroadcast::Reveal { holder: 0, row: &row, column: &column });
    let template = publish(&mut node, vec![reveal]);
    let reveal_cut = node.take(template, "VSS dealer resolves one joint complaint").await;
    capture(&node, reveal_cut.header.pruning_point).await;
    assert!(resolve_vss_end(node.api().as_ref(), reveal_cut.hash(), roster, &panel_ref, 2, window, 16).is_err());
    let declarations = holders
        .iter()
        .enumerate()
        .filter_map(|(slot, holder)| {
            holder
                .consistent_message(node.api().as_ref(), reveal_cut.hash(), window, 16)
                .unwrap()
                .map(|message| sign_message(slot, message))
        })
        .collect::<Vec<_>>();
    assert_eq!(declarations.len(), 3);
    let template = publish(&mut node, declarations);
    let accepted = node.take(template, "holder-verified VSS Consistent quorum").await;
    capture(&node, accepted.header.pruning_point).await;
    let unbacked = [1, 2, 3].map(|sender| signed(3, sender, reveal_cut.hash(), VssBroadcast::Consistent));
    let template = publish(&mut node, unbacked.into());
    let accepted = node.take(template, "VSS votes with an unresolved joint complaint").await;
    capture(&node, accepted.header.pruning_point).await;
    let end_cut = node.chain.sink();
    let replaced_row = [field(30), field(1)];
    let replaced_column = [field(29), field(2)];
    let mut omitted = VssHolder::new(roster, panel_ref, 2, 0, &replaced_row, &replaced_column).unwrap();
    for (peer, outgoing) in messages.iter().enumerate().skip(1) {
        omitted.receive_cross_check(peer as u32, outgoing[0]).unwrap();
    }
    assert!(omitted.ready(node.api().as_ref(), end_cut, window, 16).unwrap().is_none());
    let ends = |round_ref| {
        std::array::from_fn::<_, 4, _>(|dealer| {
            resolve_vss_end(node.api().as_ref(), end_cut, roster, round_ref, dealer, window, 16).unwrap()
        })
    };
    let exec_ends = ends(&exec_ref);
    let panel_ends = ends(&panel_ref);
    assert!(panel_ends[3].is_none());
    assert_eq!(panel_ends[2].unwrap().end.end_anchor, end_cut.as_bytes());
    assert_ne!(panel_ends[2].unwrap().end.transcript_root, exec_ends[2].unwrap().end.transcript_root);
    let payloads = |node: &Rig, round_ref, ends: &[Option<Tb1DealerEnd>], dealer_slot: usize, wrong_key| {
        (0..3)
            .map(|holder_slot| {
                let round = if round_ref == &exec_ref { &exec } else { &panel };
                let corrected = round_ref == &panel_ref && dealer_slot == 2;
                if !corrected {
                    use misaka_palw_remote::tb1_exposure::worker::{BootstrapReleaseDuty, ReleaseOutbox};
                    let outdir = kaspa_database::utils::get_kaspa_tempdir();
                    let outbox = ReleaseOutbox::open(outdir.path()).unwrap();
                    let mut duties =
                        BootstrapReleaseDuty::resume(&node.config.params, &plan, custody.path(), &keys[holder_slot]).unwrap();
                    let duty = &mut duties[usize::from(round_ref == &panel_ref)];
                    if dealer_slot == 0 && holder_slot == 0 {
                        let error = duty
                            .poll_ready(
                                node.api().as_ref(),
                                &plan,
                                &node.config.params,
                                &keys[holder_slot],
                                &storage_keys[holder_slot],
                                |r, s, d, p| {
                                    if d == 0 {
                                        return Err(std::io::Error::new(
                                            std::io::ErrorKind::PermissionDenied,
                                            "fixture write failure",
                                        ));
                                    }
                                    outbox.publish_ready(r, s, d, &public[holder_slot], p)
                                },
                            )
                            .unwrap_err();
                        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
                        assert_eq!(outbox.read_ready(round_ref, 0, 0, 8192).unwrap_err().kind(), std::io::ErrorKind::NotFound);
                        let other = outbox.read_ready(round_ref, 0, 1, 8192).unwrap();
                        assert_eq!(duty.current_ready(node.api().as_ref(), &plan, 1, &storage_keys[0], &outbox).unwrap(), Some(other));
                    }
                    let poll = |duty: &mut BootstrapReleaseDuty| {
                        duty.poll_ready(
                            node.api().as_ref(),
                            &plan,
                            &node.config.params,
                            &keys[holder_slot],
                            &storage_keys[holder_slot],
                            |r, s, d, p| outbox.publish_ready(r, s, d, &public[holder_slot], p),
                        )
                    };
                    // The absent fourth dealer cannot prevent the other dealers' publication.
                    assert_eq!(poll(duty).unwrap_err().kind(), std::io::ErrorKind::NotFound);
                    let packet = outbox.read_ready(round_ref, holder_slot as u32, dealer_slot as u32, 8192).unwrap();
                    assert_eq!(poll(duty).unwrap_err().kind(), std::io::ErrorKind::NotFound);
                    assert_eq!(outbox.read_ready(round_ref, holder_slot as u32, dealer_slot as u32, 8192).unwrap(), packet);
                    assert_eq!(
                        duty.current_ready(node.api().as_ref(), &plan, dealer_slot as u32, &storage_keys[holder_slot], &outbox)
                            .unwrap()
                            .unwrap(),
                        packet
                    );
                    drop(duties);
                    if dealer_slot == 0 && holder_slot == 0 {
                        let mut cold =
                            BootstrapReleaseDuty::resume(&node.config.params, &plan, custody.path(), &keys[holder_slot]).unwrap();
                        let restored = &mut cold[usize::from(round_ref == &panel_ref)];
                        assert_eq!(poll(restored).unwrap_err().kind(), std::io::ErrorKind::NotFound);
                        assert_eq!(outbox.read_ready(round_ref, 0, 0, 8192).unwrap(), packet);
                        let mut corrupt = packet.clone();
                        *corrupt.last_mut().unwrap() ^= 1;
                        assert!(outbox.publish_ready(round_ref, 0, 0, &public[holder_slot], &corrupt).is_err());
                    }

                    let journal =
                        Tb1ExposureJournal::resume(custody.path(), round_ref, &public[holder_slot], holder_slot as u32).unwrap();
                    let row = Tb1Ready {
                        round_ref,
                        dealer_slot,
                        holder_slot,
                        end: ends[dealer_slot].unwrap().end,
                        position: 0,
                        signature: &[],
                    };
                    assert_eq!(
                        journal.recover_ready_share(&row, &storage_keys[holder_slot]).unwrap(),
                        honest[&(round.id(), dealer_slot)][holder_slot].0[0]
                    );
                    return packet;
                }
                let holder = &holders[holder_slot];
                let mut journal =
                    Tb1ExposureJournal::resume(custody.path(), round_ref, &public[holder_slot], holder_slot as u32).unwrap();
                let row = journal
                    .retain_vss_ready(
                        node.api().as_ref(),
                        holder,
                        round,
                        end_cut,
                        &plan,
                        exchange_end.hash(),
                        &storage_keys[holder_slot],
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(row.end, ends[dealer_slot].unwrap().end);
                let expected =
                    if corrected { field(7 + 2 * (holder_slot + 1)) } else { honest[&(round.id(), dealer_slot)][holder_slot].0[0] };
                assert_eq!(journal.recover_ready_share(&row, &storage_keys[holder_slot]).unwrap(), expected);
                let slot = if wrong_key && holder_slot == 2 { 3 } else { holder_slot };
                let message = ready_message(&row, 204).unwrap();
                let signature = ml_dsa_87::sign(&keys[slot].signing_key, &message, READY_CONTEXT, [9; 32]).unwrap();
                encode_ready(&Tb1Ready { signature: signature.as_slice(), ..row }).unwrap()
            })
            .collect::<Vec<_>>()
    };
    for dealer in dealers {
        for (round_ref, ends) in [(&exec_ref, &exec_ends), (&panel_ref, &panel_ends)] {
            let wrong_key = round_ref == &panel_ref && dealer == 2;
            let rows = payloads(&node, round_ref, ends, dealer, wrong_key);
            let template = publish(&mut node, rows);
            let accepted = node.take(template, "signed TB1 Ready rows").await;
            capture(&node, accepted.header.pruning_point).await;
        }
    }
    let before_replacement = node.chain.sink();
    let rows = payloads(&node, &panel_ref, &panel_ends, 2, false);
    let template = publish(&mut node, rows);
    let accepted = node.take(template, "valid PANEL Ready replacement").await;
    capture(&node, accepted.header.pruning_point).await;
    assert_eq!(accepted.header.blue_score, deadline);
    let qualify = |node: &Rig, parent, panel_round: bool, deadline_blue_score| {
        let (round_ref, dealer_ends) = if panel_round { (&panel_ref, &panel_ends) } else { (&exec_ref, &exec_ends) };
        Tb1Qualification::resolve_published(
            node.api().as_ref(),
            parent,
            roster,
            round_ref,
            plan.id().as_bytes(),
            &dealers,
            Tb1PublishedReadyWindow { after_blue_score: after, deadline_blue_score, dealer_ends },
            16,
            12,
        )
    };
    assert!(qualify(&node, before_replacement, true, deadline - 1).is_err());
    assert!(qualify(&node, accepted.hash(), true, deadline - 1).is_err());
    let exec_q = qualify(&node, accepted.hash(), false, deadline).unwrap();
    let panel_q = qualify(&node, accepted.hash(), true, deadline).unwrap();
    let mut miner = new_miner_data();
    miner.extra_data = QualifiedExecPanel::new(exec, &exec_q, panel, &panel_q).unwrap().commitment().to_vec();
    let mismatched = stable_panel::evidence_template(&mut node, miner.clone(), plan.carrier([7, 11])).to_immutable();
    assert!(node.vp().resolve_private_tb1_preparation(&mismatched, accepted.hash()).unwrap().is_none());
    let mut untagged = miner.clone();
    untagged.extra_data.clear();
    let incomplete = stable_panel::evidence_template(&mut node, untagged, plan.carrier([7, 11])).to_immutable();
    let extra = kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&incomplete.transactions[0].payload).unwrap();
    assert!(kaspa_consensus_core::coinbase::palw_coinbase_marker(extra).is_none());
    assert!(node.vp().resolve_private_tb1_preparation(&incomplete, accepted.hash()).unwrap().is_none());
    let expected_marker = miner.extra_data.clone();
    miner.extra_data.clear();
    let template = stable_panel::evidence_template(&mut node, miner, plan.carrier([7, 7]));
    let extra = kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&template.transactions[0].payload).unwrap();
    assert_eq!(kaspa_consensus_core::coinbase::palw_coinbase_marker(extra).unwrap().as_slice(), expected_marker);
    let candidate = template.clone().to_immutable();
    let chain = node.domain.as_bytes();
    assert!(verify_bootstrap_preparation(node.api().as_ref(), Hash64::from_u64_word(41), chain, accepted.hash(), &candidate).is_err());
    let (_, before) = node.chain.tip_state();
    let block = node.take(template, "native preparation from selected VSS and Ready rows").await;
    capture(&node, block.header.pruning_point).await;
    let (_, after) = node.chain.tip_state();
    let (stored_exec, stored_panel) = after.tb1_exec_panel_preparation(block.hash(), block.hash()).unwrap();
    assert_eq!(stored_exec.qualification().root(), exec_q.root());
    assert_eq!(stored_panel.qualification().root(), panel_q.root());
    let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(block.hash()).unwrap();
    assert_eq!(revert_delta_v2(&after, &delta, &node.bundle.state).unwrap().state_root(), before.state_root());
    let preparation = block.hash();
    while node.api().get_header(node.chain.sink()).unwrap().blue_score + 1 < exec.close_blue_score {
        let accepted = stable_panel::next(&mut node, 0).await;
        capture(&node, accepted.header.pruning_point).await;
    }
    let (close_parent, before_close) = node.chain.tip_state();
    let mut terms = exec_input::terms(preparation);
    terms.deadline_exclusive_daa = 145;
    let rounds = QualifiedExecPanel::new(
        stored_exec.round(),
        &stored_exec.qualification(),
        stored_panel.round(),
        &stored_panel.qualification(),
    )
    .unwrap();
    let owner = ml_dsa_87::generate_key_pair([82; 32]);
    if let Some((model, accepted, program)) = intent {
        use misaka_palw_remote::tb1_exposure::{exec_input::ExecInputTerms, qf1::Qf1Prompt};
        let bytes = std::fs::read(std::env::var_os("MISAKA_PRIVATE_QF1_TOKENIZER").unwrap()).unwrap();
        let prompt =
            Qf1Prompt::from_registered_tokenizer(&bytes, model.tokenizer, model.descriptor, "2 + 2?", bytes.len(), 128).unwrap();
        let policy = node.bundle.state.bond_budget().unwrap().policy.digest();
        let mut quote = super::super::g14_registration_e2e::private_moe2::moe2_reservation::registration_quote(
            &before,
            model.class,
            node.chain.bonds[1],
            policy,
        );
        quote.deadline = panel.deadline_exclusive_daa + 1;
        let terms = ExecInputTerms {
            qf1: Some(Qf1Use::PrivateBallotIntent { prompt: &prompt, accepted }),
            moe2_quote: Some(quote),
            model_root: model.artifact,
            class_id: model.class,
            tokenizer: model.tokenizer,
            vocab: kaspa_consensus_core::palw_qf1::VOCAB,
            max_positions: kaspa_consensus_core::palw_qf1::CONTEXT,
            job_tokens: prompt.job_tokens(),
            ..terms
        };
        let key = terms.registration_key(preparation, &rounds, &owner.verification_key, 16).unwrap();
        let sigs = offers::Signatures::read_or_sign(None, dir.path(), &owner, key, 9, true);
        let row = sigs.entry(&terms, &owner.verification_key, 9);
        let inputs = ExecInputBatch::from_signed(node.api().as_ref(), preparation, &rounds, &[row], 1, 16).unwrap();
        let (closure, carrier) = inputs.close_carrier(terms.policy, node.config.params.max_block_mass as usize).unwrap();
        let mut miner = new_miner_data();
        miner.extra_data.clear();
        let txs = stable_panel::evidence_transactions(&node, [carrier, program]);
        let template = stable_panel::heartbeat_with_transactions(&mut node, miner, txs);
        let marker = kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&template.transactions[0].payload)
            .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker);
        assert_eq!(marker, Some(closure.commitment(close_parent)));
        let close = node.take(template, "dual-signed intent after native Ready").await;
        await_certificate_fixture_checkpoint(&node, &close.header).await;
        let (_, closed) = node.chain.tip_state();
        let receipt = closed.tb1_exec_close_receipt(close.hash()).unwrap();
        assert_eq!((receipt.preparation, receipt.freeze_id), (preparation, closure.commitment(close_parent)));
        let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(close.hash()).unwrap();
        assert_eq!(revert_delta_v2(&closed, &delta, &node.bundle.state).unwrap().state_root(), before_close.state_root());
        let checkpoint = dir.path().join("accepted-close");
        node.api().checkpoint_database(&checkpoint);
        let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
        let (tip, restored) = cold.virtual_processor().palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
        assert_eq!((tip, restored.state_root()), (close.hash(), closed.state_root()));
        assert_eq!(restored.tb1_exec_close_receipt(tip).unwrap().freeze_id, receipt.freeze_id);
        let allocation = kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot {
            registration: key,
            slot: 9,
            close: tip,
            close_daa: close.header.daa_score,
            quote,
        };
        assert!(restored.bond_budget().unwrap().claim_row(&allocation.reservation_key()).is_none());
        peer_log!(
            "MAD2 intent accepted from native Ready: preparation={preparation} vote={accepted} close={tip} cold root={} held",
            restored.state_root()
        );
        // Advance the unmodified branch into its original release window.
        while node.api().get_header(node.chain.sink()).unwrap().daa_score < exec.release_from_daa {
            let next = stable_panel::next(&mut node, 0).await;
            capture(&node, next.header.pruning_point).await;
        }
        let tip = node.chain.sink();
        assert!(node.api().get_header(tip).unwrap().daa_score < exec.deadline_exclusive_daa);
        let checkpoint = dir.path().join("release-window");
        node.api().checkpoint_database(&checkpoint);
        let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
        let vp = cold.virtual_processor();
        let mut prune = rocksdb::WriteBatch::default();
        vp.block_transactions_store.delete_batch(&mut prune, close.hash()).unwrap();
        vp.db.write(prune).unwrap();
        assert!(cold.get_block(close.hash()).is_err());
        let stored = cold.palw_tb1_holder_freeze(tip, close.hash(), exec.purpose).unwrap();
        assert_eq!((stored.freeze_id, stored.prepared.root()), (receipt.freeze_id, exec_q.root()));
        assert!(cold.palw_tb1_holder_freeze(tip, close.hash(), panel.purpose).is_err());
        let mut journal = Tb1ExposureJournal::resume(custody.path(), &exec.id(), &keys[0].verification_key, 0).unwrap();
        let mut sign = |native: &dyn kaspa_consensus_core::api::ConsensusApi| {
            journal.sign_stored_bootstrap_release(native, close.hash(), exec.purpose, &plan, &storage_keys[0], &keys[0], [65; 32])
        };
        let hot_error = sign(node.api().as_ref()).unwrap_err();
        let cold_error = sign(cold.as_ref()).unwrap_err();
        assert_eq!((hot_error.kind(), hot_error.to_string()), (cold_error.kind(), cold_error.to_string()));
        let reason = cold_error.get_ref().and_then(|e| e.downcast_ref::<misaka_palw_remote::tb1_exposure::Tb1CustodyError>()).unwrap();
        assert!(matches!(
            reason,
            misaka_palw_remote::tb1_exposure::Tb1CustodyError::NativeUnavailable(_)
                | misaka_palw_remote::tb1_exposure::Tb1CustodyError::NotFinalized
        ));
        peer_log!(
            "MAD2 unmodified release window daa={} settlement={:?} holder={reason:?} missing_close_body=true",
            cold.get_header(tip).unwrap().daa_score,
            cold.get_native_settlement_snapshot().unwrap()
        );
        return;
    }
    let reg_key = terms.registration_key(preparation, &rounds, &owner.verification_key, 16).unwrap();
    let signature = ml_dsa_87::sign(&owner.signing_key, &reg_key, REGISTRATION_DOMAIN, [83; 32]).unwrap();
    let entry = SignedExecInput {
        terms: &terms,
        owner: &owner.verification_key,
        signature: &signature,
        slot: 7,
        funding_ref: [23; 64],
        quote_consent: None,
    };
    let inputs = ExecInputBatch::from_signed(node.api().as_ref(), preparation, &rounds, &[entry], 1, 16).unwrap();
    let cap = node.config.params.max_block_mass as usize;
    let mut other_policy = terms.policy;
    other_policy[0] ^= 1;
    assert!(inputs.close_carrier(other_policy, cap).is_err());
    assert!(inputs.close_carrier(terms.policy, 1).is_err());
    let (closure, payload) = inputs.close_carrier(terms.policy, cap).unwrap();
    let freeze = closure.commitment(close_parent);
    let mut damaged = payload.clone();
    let signature_end = damaged.len() - 2;
    damaged[signature_end] ^= 1;
    let rejected = stable_panel::evidence_template(&mut node, new_miner_data(), damaged);
    let marker = |tx: &kaspa_consensus_core::tx::Transaction| {
        kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&tx.payload)
            .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
    };
    assert!(marker(&rejected.transactions[0]).is_none());
    let template = stable_panel::evidence_template(&mut node, new_miner_data(), payload);
    assert_eq!(marker(&template.transactions[0]), Some(freeze));
    let close = node.take(template, "signed EXEC close from native preparation").await;
    capture(&node, close.header.pruning_point).await;
    let (_, closed) = node.chain.tip_state();
    let receipt = closed.tb1_exec_close_receipt(close.hash()).expect("ordinary acceptance retained the EXEC close");
    assert_eq!((receipt.preparation, receipt.freeze_id), (preparation, freeze));
    let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(close.hash()).unwrap();
    assert_eq!(revert_delta_v2(&closed, &delta, &node.bundle.state).unwrap().state_root(), before_close.state_root());

    async fn certify(
        node: &mut Rig,
        close: &Block,
        closure: &Tb1MiningClosure,
        q: &Tb1Qualification<'_>,
        plan: &Tb1BootstrapPlan,
        custody: &std::path::Path,
        keys: &[ml_dsa_87::MLDSA87KeyPair],
        storage_keys: &[[u8; 32]],
    ) -> (Block, [u8; 32]) {
        let round = closure.round;
        let observation_tip = loop {
            let tip = node.api().get_block(node.chain.sink()).unwrap();
            if tip.header.daa_score >= round.release_from_daa
                && node.api().is_chain_ancestor_of(close.hash(), tip.header.pruning_point).unwrap()
            {
                break tip;
            }
            assert!(tip.header.daa_score + 2 < round.deadline_exclusive_daa);
            let accepted = stable_panel::next(node, 0).await;
            capture(node, accepted.header.pruning_point).await;
        };
        if round.purpose == Tb1MiningPurpose::Panel
            && node.config.params.private_retained_panel_draw()
            && !node.config.params.private_retained_exec_roots()
        {
            let mut cursor = observation_tip.hash();
            for _ in 0..64 {
                assert_ne!(cursor, close.hash(), "the close must be outside a fresh worker's first scan");
                cursor = node.api().get_ghostdag_data(cursor).unwrap().selected_parent;
            }
        }
        publish_holder_fixture_maturity(node, &observation_tip);
        let state = node.vp().palw_candidate_state_v2_checked(observation_tip.hash()).unwrap();
        let observation = node.vp().native_selected_branch_settlement(state).unwrap().unwrap();
        // Exercise the signing path with only the accepted state and headers for the close.
        let checkpoint_dir = kaspa_database::utils::get_kaspa_tempdir();
        let checkpoint = checkpoint_dir.path().join("missing-close-body");
        node.api().checkpoint_database(&checkpoint);
        let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
        let vp = cold.virtual_processor();
        let mut prune = rocksdb::WriteBatch::default();
        vp.block_transactions_store.delete_batch(&mut prune, close.hash()).unwrap();
        vp.db.write(prune).unwrap();
        assert!(cold.get_block(close.hash()).is_err());
        let frozen = cold.palw_tb1_holder_freeze(observation_tip.hash(), close.hash(), round.purpose).unwrap();
        assert_eq!(
            (frozen.prepared.root(), frozen.freeze_id),
            (q.root(), closure.commitment(node.api().get_ghostdag_data(close.hash()).unwrap().selected_parent))
        );
        let mut journal = Tb1ExposureJournal::resume(custody, &round.id(), &keys[0].verification_key, 0).unwrap();
        let packet = journal
            .sign_stored_bootstrap_release(cold.as_ref(), close.hash(), round.purpose, plan, &storage_keys[0], &keys[0], [74; 32])
            .unwrap();
        Tb1HolderFreeze::resolve(node.api().as_ref(), close.hash(), closure, q)
            .unwrap()
            .authenticate_release_packet(&packet, q, frozen.message_limit)
            .unwrap();
        drop(journal);
        drop(cold);
        let dirs = [(); 4].map(|_| kaspa_database::utils::get_kaspa_tempdir());
        let paths = dirs.each_ref().map(|d| d.path().to_path_buf());
        let mut packets = Vec::new();
        for (slot, key) in keys.iter().enumerate().take(3).rev() {
            let outbox = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(&paths[slot]).unwrap();
            let mut journal = Tb1ExposureJournal::resume(custody, &round.id(), &key.verification_key, slot as u32).unwrap();
            assert!(
                journal
                    .sign_stored_bootstrap_release(node.api().as_ref(), close.hash(), round.purpose, plan, &[0; 32], key, [94; 32])
                    .is_err()
            );
            drop(journal);
            let mut duties =
                misaka_palw_remote::tb1_exposure::worker::BootstrapReleaseDuty::resume(&node.config.params, plan, custody, key)
                    .unwrap();
            let i = usize::from(round.purpose == Tb1MiningPurpose::Panel);
            let duty = &mut duties[i];
            let mut delivered = false;
            let mut inject_failure = slot == 0;
            // A tick does bounded work. In particular, starting the service
            // late can require several ticks before the first delivery attempt.
            for _ in 0..8 {
                let result =
                    duty.poll(node.api().as_ref(), plan, key, &storage_keys[slot], |discovered, holder_slot, found, packet| {
                        assert_eq!((discovered.id(), found, holder_slot), (round.id(), close.hash(), slot as u32));
                        if std::mem::take(&mut inject_failure) {
                            return Err(std::io::Error::other("publisher mailbox unavailable"));
                        }
                        outbox.publish_signed_release(&discovered.id(), holder_slot, &key.verification_key, packet)?;
                        delivered = true;
                        Ok(())
                    });
                if let Err(error) = result {
                    assert_eq!(error.to_string(), "publisher mailbox unavailable");
                }
                if delivered {
                    break;
                }
            }
            assert!(delivered);
            duty.poll(node.api().as_ref(), plan, key, &storage_keys[slot], |_, _, _, _| panic!("duplicate acknowledged delivery"))
                .unwrap();
            let stored = outbox.read(&round.id(), slot as u32, node.config.params.max_block_mass as usize).unwrap();
            assert!(outbox.read(&round.id(), slot as u32, stored.len() - 1).is_err());
            drop(duties);
            let mut restarted =
                misaka_palw_remote::tb1_exposure::worker::BootstrapReleaseDuty::resume(&node.config.params, plan, custody, key)
                    .unwrap();
            let reopened = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(&paths[slot]).unwrap();
            let mut redelivered = false;
            restarted[i]
                .poll(node.api().as_ref(), plan, key, &storage_keys[slot], |r, s, found, packet| {
                    assert_eq!(found, close.hash());
                    assert_ne!(packet, stored);
                    reopened.publish_signed_release(&r.id(), s, &key.verification_key, packet)?;
                    redelivered = true;
                    Ok(())
                })
                .unwrap();
            assert!(redelivered);
            assert_eq!(stored, reopened.read(&round.id(), slot as u32, stored.len()).unwrap());
            packets.push(stored);
        }
        let assemble =
            |packets: &[Vec<u8>]| HolderBatch::from_selected_packets(node.api().as_ref(), close.hash(), round.purpose, packets);
        assert!(assemble(&packets[..2]).is_err());
        assert!(assemble(&[packets[0].clone(), packets[0].clone(), packets[2].clone()]).is_err());
        let mut tampered = packets.clone();
        *tampered[1].last_mut().unwrap() ^= 1;
        assert!(assemble(&tampered).is_err());
        let proposal = assemble(&packets).unwrap();
        let collect = || HolderBatch::from_selected_outboxes(node.api().as_ref(), close.hash(), round.purpose, &paths).unwrap();
        assert_eq!(collect().unwrap().payload, proposal.payload);
        let fourth = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(&paths[3]).unwrap();
        fourth.publish(&round.id(), 3, &packets[0]).unwrap();
        assert_eq!(collect().unwrap().payload, proposal.payload);
        let third = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(&paths[2]).unwrap();
        third.publish(&round.id(), 2, b"damaged").unwrap();
        assert!(collect().is_none());
        packets.reverse();
        assert_eq!(assemble(&packets).unwrap().payload, proposal.payload);
        let mut truncated = proposal.payload.clone();
        truncated.pop();
        let malformed = stable_panel::evidence_template(node, new_miner_data(), truncated);
        let coinbase_marker = |block: &kaspa_consensus_core::block::MutableBlock| {
            kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&block.transactions[0].payload)
                .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
        };
        assert!(coinbase_marker(&malformed).is_none());
        let template = stable_panel::evidence_template(node, new_miner_data(), proposal.payload);
        assert_eq!(coinbase_marker(&template), Some(proposal.commitment));
        let batch = node.take(template, "holder quorum on selected close").await;
        capture(node, batch.header.pruning_point).await;
        let gate = BranchPublicationGate::observe(node.api().as_ref(), close.hash(), closure, q, &observation).unwrap();
        let parent = batch.hash();
        let (marker, seed) = with_published_batch(node.api().as_ref(), parent, LIMITS, |rows| {
            gate.assemble_on_branch(node.api().as_ref(), parent, parent, parent, rows, q, LIMITS)
        })
        .unwrap();
        let payload = match round.purpose {
            Tb1MiningPurpose::Exec => ExecCertificateReference { close: close.hash(), batch: parent }.encode(),
            Tb1MiningPurpose::Panel => PanelCertificateReference { close: close.hash(), batch: parent }.encode(),
            Tb1MiningPurpose::ModelAudit => unreachable!("fixture provisions only EXEC and PANEL"),
        };
        let mut duties =
            misaka_palw_remote::tb1_exposure::worker::BootstrapReleaseDuty::resume(&node.config.params, plan, custody, &keys[3])
                .unwrap();
        let duty = &mut duties[usize::from(round.purpose == Tb1MiningPurpose::Panel)];
        let input = batch.transactions[1].inputs[0].previous_outpoint;
        let reference = (0..16).find_map(|_| duty.certificate_reference(node.api().as_ref(), input).unwrap()).unwrap();
        assert_eq!(reference, payload);
        // The accepted funding transaction and coinbase still parse if an unrelated
        // transaction is appended. Recovery must authenticate the entire stored body.
        let remove_batch_body = || {
            let mut update = rocksdb::WriteBatch::default();
            node.vp().block_transactions_store.delete_batch(&mut update, parent).unwrap();
            node.vp().db.write(update).unwrap();
        };
        let put_batch_body = |body| {
            let mut update = rocksdb::WriteBatch::default();
            node.vp().block_transactions_store.insert_batch(&mut update, parent, body).unwrap();
            node.vp().db.write(update).unwrap();
        };
        remove_batch_body();
        assert_eq!(duty.certificate_reference(node.api().as_ref(), input).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let mut damaged = batch.transactions.to_vec();
        damaged.push(batch.transactions[0].clone());
        put_batch_body(damaged.into());
        assert_eq!(duty.certificate_reference(node.api().as_ref(), input).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        remove_batch_body();
        put_batch_body(batch.transactions.clone());
        assert_eq!(duty.certificate_reference(node.api().as_ref(), input).unwrap(), Some(payload.clone()));
        let preflight = |node: &Rig, tx: &kaspa_consensus_core::tx::Transaction| {
            misaka_palw_remote::tb1_exposure::worker::certificate::certificate_ready(node.api().as_ref(), parent, tx).unwrap()
        };
        let mut unknown_batch = payload.clone();
        unknown_batch.truncate(unknown_batch.len() - 64);
        unknown_batch.extend_from_slice(Hash64::from_u64_word(12345).as_byte_slice());
        let bad_tx = stable_panel::evidence_transactions(node, [unknown_batch]);
        assert!(!preflight(node, &bad_tx[0]));
        let rejected = stable_panel::heartbeat_with_transactions(node, new_miner_data(), bad_tx.clone());
        assert!(coinbase_marker(&rejected).is_none());
        let tx = stable_panel::evidence_transactions(node, [reference]);
        assert!(preflight(node, &tx[0]));
        // Keep the same observed maturity for both reads. This fixture supplies its
        // work fact in memory, so reopening a DB would also change the settlement input.
        let mut prune = rocksdb::WriteBatch::default();
        node.vp().block_transactions_store.delete_batch(&mut prune, close.hash()).unwrap();
        node.vp().db.write(prune).unwrap();
        assert!(node.api().get_block(close.hash()).is_err());
        assert!(!preflight(node, &bad_tx[0]));
        assert!(preflight(node, &tx[0]));
        let template = stable_panel::heartbeat_with_transactions(node, new_miner_data(), tx);
        assert_eq!(coinbase_marker(&template), Some(marker));
        let restore_body = |node: &Rig| {
            let mut restore = rocksdb::WriteBatch::default();
            node.vp().block_transactions_store.insert_batch(&mut restore, close.hash(), close.transactions.clone()).unwrap();
            node.vp().db.write(restore).unwrap();
        };
        let retained = node.config.params.private_retained_panel_draw();
        if round.purpose == Tb1MiningPurpose::Panel && !retained {
            // Legacy assignment and population preimages for the subsequent duty draw still live in the PANEL body.
            restore_body(node);
        }
        let certificate = node.take(template, "certificate for stored bootstrap shares").await;
        if round.purpose == Tb1MiningPurpose::Exec {
            assert!(node.api().get_block(close.hash()).is_err());
            let receipt = node.chain.tip_state().1.tb1_exec_certificate(close.hash()).unwrap();
            assert_eq!((receipt.certificate(), receipt.seed), (certificate.hash(), *seed.as_bytes()));
            restore_body(node);
        } else if retained {
            assert!(node.api().get_block(close.hash()).is_err());
            let state = node.chain.tip_state().1;
            assert_eq!(state.tb1_panel_certificate(close.hash()).unwrap().certificate(), certificate.hash());
            assert!(state.tb1_panel_draw_inputs(close.hash()).is_none());
            restore_body(node);
        }
        capture(node, certificate.header.pruning_point).await;
        drop(duties);
        let mut reopened =
            misaka_palw_remote::tb1_exposure::worker::BootstrapReleaseDuty::resume(&node.config.params, plan, custody, &keys[3])
                .unwrap();
        let duty = &mut reopened[usize::from(round.purpose == Tb1MiningPurpose::Panel)];
        assert_eq!((0..16).find_map(|_| duty.certificate_reference(node.api().as_ref(), input).unwrap()), Some(payload));
        (certificate, *seed.as_bytes())
    }
    let (certificate, seed) = certify(&mut node, &close, &closure, &exec_q, &plan, custody.path(), &keys, &storage_keys).await;
    let (_, certified) = node.chain.tip_state();
    let receipt = certified.tb1_exec_certificate(close.hash()).unwrap();
    assert_eq!((receipt.certificate(), receipt.seed), (certificate.hash(), seed));

    while node.api().get_header(node.chain.sink()).unwrap().blue_score + 1 < panel.close_blue_score {
        let accepted = stable_panel::next(&mut node, 0).await;
        capture(&node, accepted.header.pruning_point).await;
    }
    let (parent, state) = node.chain.tip_state();
    assert!(state.qf1_panel_intake(close.hash(), parent).unwrap().next().is_none());
    let cohort = Tb1MiningClosure {
        round: panel,
        qual_root: panel_q.root(),
        consumer_set_root: PanelConsumerCommitment::new(&closure.consumer_set_root, close.hash(), certificate.hash(), &seed, 0)
            .unwrap()
            .finish(&policy.candidates)
            .unwrap(),
        policy_root: replay_policy_id(policy.seats).as_bytes(),
    };
    let retained_exec = node.config.params.private_retained_exec_roots();
    if retained_exec {
        omit_exec_body_for_panel(&node, &close, &state);
    }
    let mut foreign_policy = policy.clone();
    foreign_policy.seats = 1;
    let foreign = stable_panel::evidence_template(&mut node, new_miner_data(), foreign_policy.carrier(close.hash(), &[]));
    assert!(marker(&foreign.transactions[0]).is_none());
    let provider_dir = kaspa_database::utils::get_kaspa_tempdir();
    let provider = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(provider_dir.path()).unwrap();
    let payload = {
        let mut duties = misaka_palw_remote::tb1_exposure::worker::BootstrapReleaseDuty::resume(
            &node.config.params,
            &plan,
            custody.path(),
            &keys[3],
        )
        .unwrap();
        (0..8).find_map(|_| duties[0].panel_close_payload(node.api().as_ref(), &plan, &policy, &provider).unwrap()).unwrap()
    };
    assert_eq!(payload, policy.carrier(close.hash(), &[]));
    let txs = stable_panel::evidence_transactions(&node, [payload]);
    assert!(misaka_palw_remote::tb1_exposure::worker::certificate::panel_close_ready(node.api().as_ref(), parent, &txs[0]).unwrap());
    let template = stable_panel::heartbeat_with_transactions(&mut node, new_miner_data(), txs);
    assert_eq!(marker(&template.transactions[0]), Some(cohort.commitment(parent)));
    assert_eq!(template.header.blue_score, panel.close_blue_score);
    let panel_close = node.take(template, "indexed PANEL close on bootstrap EXEC certificate").await;
    if retained_exec {
        assert!(node.api().get_block(close.hash()).is_err());
        assert!(node.chain.tip_state().1.tb1_pending_exec_roots(close.hash()).is_none());
    }
    capture(&node, panel_close.header.pruning_point).await;
    assert!(node.chain.tip_state().1.tb1_panel_close(panel_close.hash()).is_some());
    let (panel_certificate, panel_seed) =
        certify(&mut node, &panel_close, &cohort, &panel_q, &plan, custody.path(), &keys, &storage_keys).await;
    let (_, certified) = node.chain.tip_state();
    let retained = certified.tb1_panel_certificate(panel_close.hash()).unwrap();
    assert_eq!((retained.certificate(), retained.seed), (panel_certificate.hash(), panel_seed));
    assert_ne!(seed, panel_seed);

    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let path = dir.path().join("native-tb1-bootstrap");
    node.api().checkpoint_database(&path);
    let cold = stable_panel::reopen_checkpoint(&node.config, &path);
    let (tip, restored) =
        cold.virtual_processor().palw_state_v2_store.read().load_tip_retained_v1(&node.bundle.state).unwrap().unwrap();
    assert_eq!((tip, restored.state_root()), (panel_certificate.hash(), certified.state_root()));
    let (restored_exec, restored_panel) = restored.tb1_exec_panel_preparation(preparation, tip).unwrap();
    let restored_plan = kaspa_consensus_core::Hash64::from_bytes(restored_exec.round().schedule_id);
    assert_eq!(restored.tb1_bootstrap_prepared_block(tip, restored_plan).unwrap(), Some(preparation));
    assert!(restored.tb1_bootstrap_prepared_block(preparation, restored_plan).is_err());
    assert_eq!(restored_exec.qualification().root(), exec_q.root());
    assert_eq!(restored_panel.qualification().root(), panel_q.root());
    let restored_close = restored.tb1_exec_close_receipt(close.hash()).unwrap();
    assert_eq!((restored_close.preparation, restored_close.freeze_id), (preparation, freeze));
    let restored_seed = restored.tb1_exec_certificate(close.hash()).unwrap();
    assert_eq!((restored_seed.certificate(), restored_seed.seed), (certificate.hash(), seed));
    let restored_panel_seed = restored.tb1_panel_certificate(panel_close.hash()).unwrap();
    assert_eq!((restored_panel_seed.certificate(), restored_panel_seed.seed), (panel_certificate.hash(), panel_seed));
}

const QF1_TEST_TOKENIZER: &str =
    "10ed14bc48937bd836b309447040a8d43d38f103fde39682f7f9f2c4cbb6b4b4666658ab71ed3d90de7c6e2e00cce21c01863b4403ae41dab361b099fdfe2ec5";
const READER_DIR: &str = "MISAKA_PRIVATE_TB1_FREEZE_READER";
const READER_SLOT: &str = "MISAKA_PRIVATE_TB1_FREEZE_SLOT";

use kaspa_consensus_core::palw_tb1::{
    Tb1Field,
    freeze::{Tb1MiningClosure, Tb1MiningPurpose, Tb1MiningRound},
    qualification::{Tb1DealerEnd, Tb1PreparationCut, Tb1Qualification, Tb1Ready, Tb1Roster, Tb1VssEnd},
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures::{READY_CONTEXT, RELEASE_CONTEXT, ready_message},
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::{Tb1ExposureJournal, Tb1HolderFreeze};

use kaspa_consensus_core::{
    api::ConsensusApi, errors::consensus::ConsensusResult, header::Header, palw_native_settlement_v1::NativeSettlementSnapshotV1,
    trusted::ExternalGhostdagData,
};
use std::sync::Arc;
struct CandidateHistory<'a> {
    api: &'a dyn ConsensusApi,
    candidate: Option<Hash64>,
}
impl ConsensusApi for CandidateHistory<'_> {
    fn get_sink(&self) -> Hash64 {
        panic!("candidate validation must not consult the live sink");
    }
    fn get_header(&self, block: Hash64) -> ConsensusResult<Arc<Header>> {
        assert_ne!(self.candidate, Some(block));
        self.api.get_header(block)
    }
    fn get_block(&self, block: Hash64) -> ConsensusResult<Block> {
        assert_ne!(self.candidate, Some(block));
        self.api.get_block(block)
    }
    fn get_ghostdag_data(&self, block: Hash64) -> ConsensusResult<ExternalGhostdagData> {
        assert_ne!(self.candidate, Some(block));
        self.api.get_ghostdag_data(block)
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        assert!(self.candidate != Some(low) && self.candidate != Some(high));
        self.api.is_chain_ancestor_of(low, high)
    }
    fn palw_coinbase_commits_to(&self, chain: [u8; 64], block: Hash64, id: &[u8; 64]) -> ConsensusResult<bool> {
        assert_ne!(self.candidate, Some(block));
        self.api.palw_coinbase_commits_to(chain, block, id)
    }
}

const LIMITS: PublicationLimits = PublicationLimits { records: 4, message_bytes: 2048, matrix_cells: 100 };

#[derive(Serialize, Deserialize)]
struct ReleaseRecord {
    holder: usize,
    shares: Vec<(usize, Vec<u8>)>,
    signature: Vec<u8>,
}

struct DecodedRecord {
    holder: usize,
    shares: Vec<(usize, Tb1Field)>,
    signature: ml_dsa_87::MLDSA87Signature,
}

impl ReleaseRecord {
    fn from_packet(packet: &[u8], freeze: Tb1HolderFreeze, q: &Tb1Qualification<'_>) -> Self {
        let record = freeze.authenticate_release_packet(packet, q, LIMITS.message_bytes).unwrap();
        let signed = record.view();
        Self {
            holder: signed.row.holder_slot,
            shares: signed.row.shares.iter().map(|(dealer, value)| (*dealer, value.to_bytes().to_vec())).collect(),
            signature: signed.signature.as_slice().to_vec(),
        }
    }

    fn decode(&self) -> DecodedRecord {
        DecodedRecord {
            holder: self.holder,
            shares: self.shares.iter().map(|(d, v)| (*d, Tb1Field::from_bytes(v.as_slice().try_into().unwrap()).unwrap())).collect(),
            signature: ml_dsa_87::MLDSA87Signature::new(self.signature.as_slice().try_into().unwrap()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Publication {
    batch: RpcRawBlock,
    certificate: RpcRawBlock,
    rows: Vec<ReleaseRecord>,
}

// Private fixture transport between live instances of the same executable.
// A length-delimited full-duplex channel also separates data from test output.
fn send<T: Serialize>(socket: &mut UnixStream, value: &T) {
    let bytes = serde_json::to_vec(value).unwrap();
    socket.write_all(&u32::try_from(bytes.len()).unwrap().to_be_bytes()).unwrap();
    socket.write_all(&bytes).unwrap();
}

fn receive<T: serde::de::DeserializeOwned>(socket: &mut UnixStream) -> T {
    let mut size = [0; 4];
    socket.read_exact(&mut size).unwrap();
    let size = u32::from_be_bytes(size) as usize;
    assert!(size < 4_000_000);
    let mut bytes = vec![0; size];
    socket.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn child_reader(dir: &Path, slot: usize, stable: bool, registered: bool) -> (Child, UnixStream) {
    let (parent, child_input) = UnixStream::pair().unwrap();
    let timeout = if std::env::var_os("MISAKA_PRIVATE_QF1_FULL").is_some() { 3600 } else { 60 };
    for s in [&parent, &child_input] {
        s.set_read_timeout(Some(Duration::from_secs(timeout))).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(timeout))).unwrap();
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    if registered {
        command.args(["private_registered_tb1_pending_freeze", "--ignored"]);
    } else if stable {
        command.args(["private_tb1_stable_panel", "--ignored"]);
    } else {
        command.arg("native_withdrawal_halts_an_exposed_holder_while_its_block_is_still_selected");
    }
    let child = command
        .args(["--test-threads=1", "--nocapture"])
        .env(READER_DIR, dir)
        .env(READER_SLOT, slot.to_string())
        .stdin(Stdio::from(OwnedFd::from(child_input)))
        .spawn()
        .unwrap();
    (child, parent)
}

async fn local_carrier<const N: usize>(
    node: &mut Rig,
    parent: &mut Option<UnixStream>,
    peers: &mut [(Child, UnixStream)],
    card: usize,
    marker: [u8; N],
    label: &str,
) -> Block {
    if let Some(socket) = parent {
        let block = Block::try_from(receive::<RpcRawBlock>(socket)).unwrap();
        stable_panel::arrive(node, block.clone(), label).await;
        block
    } else {
        let miner = MinerData::new(card_payout_spk(card), marker.to_vec());
        let template = stable_panel::carrier(node, card, miner);
        let block = node.take(template, label).await;
        for (_, s) in peers {
            send(s, &RpcRawBlock::from(&block));
        }
        block
    }
}

async fn local_evidence_carrier(
    node: &mut Rig,
    parent: &mut Option<UnixStream>,
    peers: &mut [(Child, UnixStream)],
    card: usize,
    marker: [u8; 64],
    payload: Vec<u8>,
    label: &str,
) -> Block {
    if let Some(socket) = parent {
        let block = Block::try_from(receive::<RpcRawBlock>(socket)).unwrap();
        stable_panel::arrive(node, block.clone(), label).await;
        return block;
    }
    let miner = MinerData::new(card_payout_spk(card), marker.to_vec());
    let template = stable_panel::evidence_template(node, miner, payload);
    let block = node.take(template, label).await;
    for (_, socket) in peers {
        send(socket, &RpcRawBlock::from(&block));
    }
    block
}

fn views<'a>(rows: &'a [DecodedRecord], context: Tb1ReleaseContext<'a>) -> Vec<PublishedRelease<'a>> {
    rows.iter()
        .map(|r| PublishedRelease {
            row: Tb1HolderRelease { context, holder_slot: r.holder, shares: &r.shares },
            signature: &r.signature,
        })
        .collect()
}

fn field(v: usize) -> Tb1Field {
    let mut bytes = [0; 66];
    bytes[65] = v as u8;
    Tb1Field::from_bytes(&bytes).unwrap()
}

fn qualified<'a>(
    round_ref: &'a [u8],
    roster: Tb1Roster<'a>,
    keys: &[ml_dsa_87::MLDSA87KeyPair],
    dealers: &'a [usize],
    session: u8,
    transcripts: Option<&[Hash64; 4]>,
) -> Tb1Qualification<'a> {
    qualified_recording_ready(round_ref, roster, keys, dealers, session, transcripts, |_| {})
}

fn qualified_recording_ready<'a>(
    round_ref: &'a [u8],
    roster: Tb1Roster<'a>,
    keys: &[ml_dsa_87::MLDSA87KeyPair],
    dealers: &'a [usize],
    session: u8,
    transcripts: Option<&[Hash64; 4]>,
    mut record: impl FnMut(&[u8]),
) -> Tb1Qualification<'a> {
    qualification_from_ready(round_ref, roster, dealers, session, transcripts, |_, r| {
        let sig = ml_dsa_87::sign(&keys[r.holder_slot].signing_key, &ready_message(r, 2048).unwrap(), READY_CONTEXT, [9; 32]).unwrap();
        record(sig.as_slice());
        sig.as_slice().to_vec()
    })
    .unwrap()
}

fn qualification_from_ready<'a>(
    round_ref: &'a [u8],
    roster: Tb1Roster<'a>,
    dealers: &'a [usize],
    session: u8,
    transcripts: Option<&[Hash64; 4]>,
    mut signature: impl FnMut(usize, &Tb1Ready<'_>) -> Vec<u8>,
) -> Result<Tb1Qualification<'a>, kaspa_consensus_core::palw_tb1::Tb1PolynomialError> {
    let ends: Vec<_> = (0..4)
        .map(|d| {
            Some(Tb1DealerEnd {
                end: Tb1VssEnd {
                    end_anchor: [session; 64],
                    transcript_root: transcripts.map_or([session + d; 64], |t| t[d as usize].as_bytes()),
                },
                position: 1,
            })
        })
        .collect();
    let mut ready = Vec::new();
    for &dealer in dealers {
        for holder_slot in 0..3 {
            ready.push(Tb1Ready {
                round_ref,
                dealer_slot: dealer,
                holder_slot,
                position: 2,
                end: ends[dealer].unwrap().end,
                signature: &[],
            });
        }
    }
    let signatures: Vec<_> = ready.iter().enumerate().map(|(i, r)| signature(i, r)).collect();
    for (r, sig) in ready.iter_mut().zip(&signatures) {
        r.signature = sig.as_slice();
    }
    let cut = Tb1PreparationCut { round_ref, deadline_position: 3, observed_through: 3, dealer_ends: &ends, ready: &ready };
    Tb1Qualification::resolve(
        roster,
        round_ref,
        [session; 64], // reserved resources reference
        dealers,
        &cut,
        9,
        2048,
    )
}

#[tokio::test]
async fn native_withdrawal_halts_an_exposed_holder_while_its_block_is_still_selected() {
    run(false, false).await;
}

#[tokio::test]
#[ignore = "requires the RFC-0066 tokenizer asset in MISAKA_PRIVATE_QF1_TOKENIZER"]
async fn private_tb1_stable_panel() {
    assert!(std::env::var_os("MISAKA_PRIVATE_QF1_TOKENIZER").is_some());
    if std::env::var_os("MISAKA_PRIVATE_QF1_ATTENTION").is_some() {
        assert!(std::env::var_os("MISAKA_PRIVATE_QF1_EMBEDDING").is_some(), "the attention check needs authenticated input rows");
    }
    run(true, false).await;
}

#[tokio::test]
#[ignore = "validates ordinary verifier maturity and generates genuine certified history"]
async fn private_tb1_certified_floor_history() {
    use super::super::{g14_registration_e2e::private_moe2::arm_private_registration, t12_round_lane_e2e::certified_floor_history};
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
    let (config, _, premine, floats) = parts_custom(Some(FENCE), false, |p| arm_private_registration(p, true));
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let mut node = Rig::new(&(config.clone(), bundle.clone(), premine, floats.clone()), 0x12_c500_0000);
    stable_panel::arm(&mut node);
    certified_floor_history(&mut node.chain, &mut floats[0].clone()).await;
}

#[test]
#[ignore = "requires the QF1 parent and scale section and temporary space for the portable artifact"]
fn private_qf1_work_key_matches_composite_and_portable_artifact() {
    use misaka_palw_sdk::qf1_local::residual_tiles::Candidate;
    use misaka_palw_tir_exec::node::TirArtifactV1;
    use std::{fs::File, io::BufWriter};

    let parent = std::env::var_os("MISAKA_PRIVATE_QF1_FULL").expect("QF1 parent artifact");
    let section = std::env::var_os("MISAKA_PRIVATE_QF1_TILES").expect("QF1 registered scale section");
    let parent = TirArtifactV1::open(Path::new(&parent)).unwrap();
    let recipe = Candidate::over(&parent).unwrap();
    let split_artifact = recipe.open(&parent, Path::new(&section)).unwrap();
    let split = recipe.bind(&split_artifact).unwrap();

    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let path = dir.path().join("portable.palwtir");
    recipe.write_full(&split_artifact, BufWriter::new(File::create(&path).unwrap())).unwrap();
    let full_artifact = TirArtifactV1::open(&path).unwrap();
    let full = recipe.bind_full(&full_artifact).unwrap();
    assert_ne!(split.identity().class, full.identity().class);

    let prompt = [151644, 8948, 198, 1, 2, 3, 151645];
    let work = split.computational_work_key(&prompt, 2).unwrap();
    assert_eq!(full.computational_work_key(&prompt, 2).unwrap(), work);
    assert_ne!(full.computational_work_key(&prompt, 3).unwrap(), work);
    println!("QF1 composite and portable numerical work key {work}");
}

#[tokio::test]
#[ignore = "requires the registered QF1 tokenizer and an artifact or the native replay fixture"]
async fn private_registered_tb1_pending_freeze() {
    assert!(
        native_replay_fixture()
            || native_computation_court_fixture()
            || native_input_fault().is_some()
            || native_court_expiry().is_some()
            || (native_certificate_fixture() && std::env::var_os("MISAKA_PRIVATE_TB1_END_CASE").is_some())
            || std::env::var_os("MISAKA_PRIVATE_QF1_FULL").is_some()
    );
    run(true, true).await;
}

fn inconsistent_readout_fixture() -> bool {
    std::env::var_os("MISAKA_PRIVATE_QF1_INCONSISTENT_READOUT").is_some()
}

fn native_certificate_fixture() -> bool {
    std::env::var_os("MISAKA_PRIVATE_TB1_NATIVE_CERTIFICATE").is_some()
}

fn native_replay_fixture() -> bool {
    native_certificate_fixture()
        && (std::env::var_os("MISAKA_PRIVATE_TB1_NATIVE_REPLAY").is_some() || native_court_expiry() == Some(CourtExpiry::Clear))
}

fn native_computation_court_fixture() -> bool {
    native_certificate_fixture()
        && (std::env::var_os("MISAKA_PRIVATE_TB1_READOUT_COURT").is_some()
            || std::env::var_os("MISAKA_PRIVATE_TB1_TIR_COURT").is_some()
            || std::env::var_os("MISAKA_PRIVATE_TB1_DECISION_COURT").is_some()
            || std::env::var_os("MISAKA_PRIVATE_TB1_TRACE_GEOMETRY").is_some())
}

fn native_input_fault() -> Option<input_court::InputFault> {
    if !native_certificate_fixture() {
        return None;
    }
    match std::env::var("MISAKA_PRIVATE_TB1_INPUT_COURT") {
        Ok(mode) if mode == "root" => Some(input_court::InputFault::Root),
        Ok(mode) if mode == "init" => Some(input_court::InputFault::Init),
        Err(std::env::VarError::NotPresent) => None,
        _ => panic!("QF1 input Court fixture expects root or init"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CourtExpiry {
    Clear,
    Material,
    Notice,
    Case,
}

fn losing_ticket_fixture() -> bool {
    native_court_expiry() == Some(CourtExpiry::Clear) && std::env::var_os("MISAKA_PRIVATE_TB1_LOSING_TICKET").is_some()
}

fn native_court_expiry() -> Option<CourtExpiry> {
    if !native_certificate_fixture() {
        return None;
    }
    match std::env::var("MISAKA_PRIVATE_TB1_COURT_EXPIRY").as_deref() {
        Ok("clear") => Some(CourtExpiry::Clear),
        Ok("material") => Some(CourtExpiry::Material),
        Ok("notice") => Some(CourtExpiry::Notice),
        Ok("case") => Some(CourtExpiry::Case),
        Err(std::env::VarError::NotPresent) => None,
        _ => panic!("QF1 Court expiry fixture expects clear, material, notice or case"),
    }
}

fn native_fixture_panel_actors() -> [ml_dsa_87::MLDSA87KeyPair; 3] {
    [[91; 32], [92; 32], [93; 32]].map(ml_dsa_87::generate_key_pair)
}

fn native_fixture_panel_policy() -> (kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy, ml_dsa_87::MLDSA87KeyPair) {
    use kaspa_consensus_core::palw_tb1::{panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id};
    let mut candidates = native_fixture_panel_actors().map(|key| (actor_id(&key.verification_key), 1));
    candidates.sort_unstable();
    let provider = ml_dsa_87::generate_key_pair([96; 32]);
    (
        Tb1PanelPolicy {
            candidates,
            seats: if std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_SUPPLY").is_some() { 1 } else { 2 },
            material_provider: provider.verification_key.as_slice().try_into().unwrap(),
            max_originals: 1,
        },
        provider,
    )
}

async fn await_certificate_fixture_checkpoint(node: &Rig, tip: &Header) {
    if native_certificate_fixture() {
        tokio::time::timeout(Duration::from_secs(5), model_audit::await_pruning_capture(node, tip.pruning_point))
            .await
            .expect("the isolated node captured the advertised pruning point");
    }
}

async fn assert_conflicting_tb1_candidate(node: &Rig, block: Block) {
    let (parent, before) = node.chain.tip_state();
    let hash = block.hash();
    node.api().validate_and_insert_block(block).virtual_state_task.await.unwrap();
    assert_eq!(node.api().block_status(hash), BlockStatus::StatusDisqualifiedFromChain);
    let (tip, after) = node.chain.tip_state();
    assert_eq!((tip, after.state_root()), (parent, before.state_root()));
}

async fn accept_court_deadline(node: &mut Rig, original: Hash64, expected: Qf1CourtOutcome, late_verdict: Option<[u8; 64]>) {
    use kaspa_consensus_core::palw_state_v2::{Qf1OriginalVerification, revert_delta_v2};

    let (_, state) = node.chain.tip_state();
    let (_, deadline) = state.qf1_original_receipt(original).unwrap();
    let remaining = deadline.checked_sub(state.last_point().unwrap().daa_score).unwrap();
    assert!((1..=64).contains(&remaining));
    // A heartbeat advances the clock when its successor merges it against
    // an eligible cursor. Pace simulated wall time and check the template's DAA.
    for _ in 0..2 * remaining + 2 {
        let (_, parent) = node.chain.tip_state();
        let point = parent.last_point().unwrap();
        assert_eq!(parent.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
        node.chain.ctx.simulated_time += kaspa_consensus_core::palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS;
        stable_panel::arm(node);
        let mut template = stable_panel::heartbeat(node, new_miner_data());
        if template.header.daa_score == deadline
            && let Some(marker) = late_verdict
        {
            let mut miner = new_miner_data();
            miner.extra_data = marker.to_vec();
            template = stable_panel::heartbeat(node, miner);
            assert_eq!(template.header.daa_score, deadline);
        }
        let block = node.take(template, "QF1 Court deadline block").await;
        await_certificate_fixture_checkpoint(node, &block.header).await;
        if block.header.daa_score < deadline {
            continue;
        }
        assert_eq!(block.header.daa_score, deadline);
        let (_, state) = node.chain.tip_state();
        assert_eq!(state.qf1_court_outcome(original), Some(expected));
        let expected_replay = if expected == Qf1CourtOutcome::ReplayVerified {
            Qf1OriginalVerification::ReplayApproved
        } else {
            Qf1OriginalVerification::Unverified
        };
        assert_eq!(state.qf1_original_verification(original), Some(expected_replay));
        if let Some(marker) = late_verdict {
            assert!(parent.qf1_terminal_verdict_pending(&marker, point.daa_score));
            assert!(!state.qf1_terminal_verdict_pending(&marker, block.header.daa_score));
            assert!(state.qf1_terminal_blocks_award(original));
        }
        let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(block.hash()).unwrap();
        let reverted = revert_delta_v2(&state, &delta, &node.bundle.state).unwrap();
        assert_eq!(reverted.state_root(), parent.state_root());
        assert_eq!(reverted.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let path = dir.path().join("native-qf1-court-deadline");
        node.api().checkpoint_database(&path);
        let cold = stable_panel::reopen_checkpoint(&node.config, &path);
        let (at, restored) =
            cold.virtual_processor().palw_state_v2_store.read().load_tip_retained_v1(&node.bundle.state).unwrap().unwrap();
        assert_eq!((at, restored.state_root()), (block.hash(), state.state_root()));
        assert_eq!(restored.qf1_court_outcome(original), Some(expected));
        peer_log!("TB1 native Court expiry fixture={:?} outcome={expected:?} deadline={deadline} block={}", native_court_expiry(), at);
        return;
    }
    panic!("QF1 Court did not reach deadline {deadline}, current DAA {}", node.chain.tip_state().1.last_point().unwrap().daa_score);
}

fn publish_holder_fixture_maturity(node: &Rig, tip: &Block) {
    plant_frontier_with_floor(node, tip.header.blue_score, tip.hash(), true);
    place_maturing_fact(node, tip, 10, 0);
    // The fixture installed maturity after acceptance. Recompute the local
    // published heads through the native writer that holders actually read.
    let mut batch = rocksdb::WriteBatch::default();
    node.vp().update_evm_canonical_heads(&mut batch, tip.hash());
    node.vp().db.write(batch).unwrap();
}

fn selected_holder_release(
    node: &Rig,
    close: Hash64,
    closure: &Tb1MiningClosure,
    q: &Tb1Qualification<'_>,
    key: &ml_dsa_87::MLDSA87KeyPair,
    slot: usize,
    shares: &[(usize, Tb1Field)],
) -> DecodedRecord {
    let api = node.api().as_ref();
    let tip = api.get_sink();
    let other = if closure.round.purpose == Tb1MiningPurpose::Exec { Tb1MiningPurpose::Panel } else { Tb1MiningPurpose::Exec };
    assert!(api.palw_tb1_holder_round(tip, close, other).is_err());
    assert!(api.palw_tb1_holder_round(close, close, closure.round.purpose).is_err());
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let id = closure.round.id();
    Tb1ExposureJournal::provision(dir.path(), &id, &key.verification_key, slot as u32).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), &id, &key.verification_key, slot as u32).unwrap();
    let bytes = journal.sign_selected_release_packet(api, close, closure.round.purpose, shares, key, rand::random()).unwrap();
    let freeze = Tb1HolderFreeze::resolve(api, close, closure, q).unwrap();
    ReleaseRecord::from_packet(&bytes, freeze, q).decode()
}

fn omit_exec_body_for_panel(node: &Rig, close: &Block, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2) {
    use kaspa_consensus_core::{palw_native_resource_v1::preflight_kernel_served_row_v1, palw_state_v2::PalwStateCarriageV2};
    let key = [b"e".as_slice(), close.hash().as_byte_slice()].concat();
    let row = &state.kernel_route_state_v1().unwrap().aux[&(212, key.clone())];
    let closure = kaspa_consensus_core::palw_tb1::exec_close_carrier::ExecCloseCarrier::closure_from_block(
        close,
        node.config.params.max_block_mass as usize,
    )
    .unwrap();
    assert_eq!(row.as_slice(), [closure.consumer_set_root, closure.policy_root].concat());
    assert_eq!(row.len(), 128);
    preflight_kernel_served_row_v1(212, &key, row).unwrap();
    assert!(preflight_kernel_served_row_v1(212, &key, &row[..127]).is_err());
    let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(state)).unwrap();
    let restored =
        borsh::from_slice::<PalwStateCarriageV2>(&bytes).unwrap().into_state(&node.bundle.state, Some(state.state_root())).unwrap();
    assert!(restored.tb1_pending_exec_roots(close.hash()).is_some());
    let mut changed = borsh::from_slice::<PalwStateCarriageV2>(&bytes).unwrap();
    changed.kernel_route.as_mut().unwrap().aux.get_mut(&(212, key)).unwrap()[0] ^= 1;
    assert!(changed.into_state(&node.bundle.state, Some(state.state_root())).is_err());
    let mut prune = rocksdb::WriteBatch::default();
    node.vp().block_transactions_store.delete_batch(&mut prune, close.hash()).unwrap();
    node.vp().db.write(prune).unwrap();
    assert!(node.api().get_block(close.hash()).is_err());
}

async fn exercise_prepared_exec_certificate(
    node: &mut Rig,
    close: &Block,
    closure: &Tb1MiningClosure,
    q: &Tb1Qualification<'_>,
    keys: &[ml_dsa_87::MLDSA87KeyPair],
    dealers: &[usize],
    owner: &ml_dsa_87::MLDSA87SigningKey,
    slot: &kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot,
    registration: &[u8],
    inputs: &ExecInputBatch<'_>,
    observer_model: Option<&misaka_palw_tir_exec::node::qf1::LocalInstance<'_>>,
    replay: Option<(&ExecInputBatch<'_>, &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>)>,
    readout: Option<(&misaka_palw_tir_exec::node::TirArtifactV1, &kaspa_consensus_core::palw_qf1::ReadoutMetadata)>,
) {
    use crate::model::stores::palw_state_v2::PalwStateDeltaRecordV2;
    use kaspa_consensus_core::{
        palw_model_market_v1::moe2::{
            award_reference::{Moe2AwardReference, Moe2AwardSource},
            settlement::Moe2ExecSlot,
        },
        palw_qf1::{self, TreeBuilder, TreeKind, TreeRoot, readout_chunks::record_count, ticket},
        palw_state_v2::{
            PalwBlockContextV2, PalwBlockWorkV3, PalwChainStateV2, PalwDeltaEntryV2, PalwTransitionExtrasV1,
            PositiveCaseReplayInputV2, Qf1OriginalVerification, Qf1PanelOriginal, Qf1TerminalUpdate, apply_delta_v2,
            apply_palw_transition_retained_v8, revert_delta_v2,
        },
        palw_tb1::{
            panel_material::{
                MATERIAL_REQUEST_DOMAIN, encode_material_reply, encode_material_request, material_reply_marker,
                material_request_message,
            },
            panel_mismatch::{PANEL_MISMATCH_DOMAIN, encode_panel_mismatch, panel_mismatch_message},
            panel_policy::MATERIAL_DOMAIN,
            panel_reply_carrier::{
                PanelReplayCut, REPLAY_SIGNATURE_DOMAIN, actor_id, encode_panel_replies, panel_reply_commitment, replay_message,
                replay_policy_id,
            },
            publication::{
                BranchPublicationGate, ExecCertificateReference, PanelCertificateReference, verify_prepared_exec_certificate,
            },
            qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalAdmission, Qf1OriginalCarrier, signing_id},
            qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
        },
    };
    use sha3::{Digest, Sha3_512};
    for _ in 0..24 {
        let tip = node.api().get_header(node.chain.sink()).unwrap();
        await_certificate_fixture_checkpoint(node, &tip).await;
        if tip.daa_score >= closure.round.release_from_daa
            && (!native_certificate_fixture() || node.api().is_chain_ancestor_of(close.hash(), tip.pruning_point).unwrap())
        {
            break;
        }
        stable_panel::next(node, 0).await;
    }
    let settlement_at_tip = |node: &Rig, stage: &str| {
        if native_certificate_fixture() {
            let vp = node.vp();
            let state = vp.palw_candidate_state_v2_checked(node.chain.sink()).unwrap();
            vp.native_selected_branch_settlement(state).unwrap().unwrap_or_else(|| {
                panic!(
                    "{stage}: the selected branch did not finalize the close: {}",
                    serde_json::to_string(&readiness_of(node)).unwrap()
                )
            })
        } else {
            // The detached fold below tests the receipt independently of
            // normal ingress, which must refuse this unfinalized close.
            NativeSettlementSnapshotV1 { safe: Some(close.hash()), finalized: Some(close.hash()), ..snapshot_of(node).unwrap() }
        }
    };
    if native_certificate_fixture() {
        let tip = node.api().get_block(node.chain.sink()).unwrap();
        assert!(node.api().is_chain_ancestor_of(close.hash(), tip.header.pruning_point).unwrap());
        publish_holder_fixture_maturity(node, &tip);
    }
    let observation = settlement_at_tip(node, "pre-publication observation");
    assert!(node.chain.daa_of(observation.generation) >= closure.round.release_from_daa);
    let (_, state) = node.chain.tip_state();
    let retained = state.tb1_exec_close_receipt(close.hash()).unwrap();
    let round = closure.round.id();
    let context = Tb1ReleaseContext { round_ref: &round, qual_root: q.root(), freeze_id: retained.freeze_id };
    let signed: Vec<_> = keys
        .iter()
        .take(keys.len() - q.roster().f)
        .enumerate()
        .map(|(slot, key)| {
            let shares: Vec<_> = dealers.iter().map(|&d| (d, field(10 + d + slot + 1))).collect();
            if native_certificate_fixture() {
                return selected_holder_release(node, close.hash(), closure, q, key, slot, &shares);
            }
            let row = Tb1HolderRelease { context, holder_slot: slot, shares: &shares };
            let message = q.holder_release_message(&row, &key.verification_key, LIMITS.message_bytes).unwrap();
            let signature = ml_dsa_87::sign(&key.signing_key, &message, RELEASE_CONTEXT, [94; 32]).unwrap();
            DecodedRecord { holder: slot, shares, signature }
        })
        .collect();
    let rows = views(&signed, context);
    let mut miner = new_miner_data();
    miner.extra_data = batch_commitment(&rows, LIMITS).unwrap().to_vec();
    let block = stable_panel::evidence_template(node, miner, release_batch_payload(&rows, LIMITS).unwrap());
    let batch = node.take(block, "prepared EXEC release batch").await;
    await_certificate_fixture_checkpoint(node, &batch.header).await;
    let parent = batch.hash();
    let settlement = settlement_at_tip(node, "certificate parent");
    let (tip, state) = node.chain.tip_state();
    assert_eq!(tip, parent);
    let gate = BranchPublicationGate::observe(node.api().as_ref(), close.hash(), closure, q, &observation).unwrap();
    let (marker, seed) = gate.assemble_on_branch(node.api().as_ref(), parent, parent, parent, &rows, q, LIMITS).unwrap();
    let mut miner = new_miner_data();
    miner.extra_data = marker.to_vec();
    let publication = ExecCertificateReference { close: close.hash(), batch: parent }.encode();
    let template = stable_panel::evidence_template(node, miner, publication.clone());
    let candidate = template.clone().to_immutable();
    let history = CandidateHistory { api: node.api().as_ref(), candidate: Some(candidate.hash()) };
    let reference = verify_prepared_exec_certificate(
        &history,
        parent,
        &state,
        close.hash(),
        node.config.params.max_block_mass as usize,
        &kaspa_consensus_core::palw_tb1::publication::PublicationView::Finalized(observation.clone()),
        &kaspa_consensus_core::palw_tb1::publication::PublicationView::Finalized(settlement.clone()),
        parent,
        &candidate,
        LIMITS,
    )
    .unwrap();
    assert_eq!(reference.seed, *seed.as_bytes());
    let point = PalwBlockContextV2 {
        block: candidate.hash(),
        daa_score: candidate.header.daa_score,
        blue_score: candidate.header.blue_score,
        subsidy: node.vp().coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
    };
    let params = &node.bundle.state;
    let (after, delta, _, _) = apply_palw_transition_retained_v8(
        &state,
        params,
        None,
        &point,
        &[],
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        false,
        false,
        false,
        false,
        &PalwTransitionExtrasV1 { private_moe2_registration: true, ..Default::default() },
        PositiveCaseReplayInputV2 {
            selected_parent: parent,
            live_case_cap: 0,
            load: &mut |_, _| panic!("TB1 fixture has no Assignment cases"),
        },
        None,
        Some(Qf1TerminalUpdate::ExecCertificate(reference)),
    )
    .unwrap();
    let certificate = after.tb1_exec_certificate(close.hash()).unwrap();
    assert_eq!(certificate.certificate(), candidate.hash());
    assert_eq!(certificate.seed, *seed.as_bytes());
    let reverted = revert_delta_v2(&after, &delta, params).unwrap();
    assert_eq!(reverted.state_root(), state.state_root());
    assert!(reverted.tb1_exec_certificate(close.hash()).is_none());

    let accepted = node.take(template, "EXEC certificate marker").await;
    await_certificate_fixture_checkpoint(node, &accepted.header).await;
    assert_eq!(accepted.hash(), candidate.hash());
    assert!(accepted.transactions.iter().any(|tx| tx.payload == publication));
    let admitted = node.chain.tip_state().1.tb1_exec_certificate(close.hash());
    if native_certificate_fixture() {
        let admitted = admitted.expect("ordinary block acceptance recorded the verified EXEC certificate");
        assert_eq!((admitted.certificate(), admitted.seed), (accepted.hash(), *seed.as_bytes()));
    } else {
        assert!(admitted.is_none(), "the actual selected parent did not finalize this close");
        // Install only the independently verified row so the same Court
        // descendants can also run with the negative-control setup.
        let vp = node.vp();
        let mut store = vp.palw_state_v2_store.write();
        let mut actual = store.delta_of(accepted.hash()).unwrap().1;
        for prefix in [b'I', b'S'] {
            let key = [&[prefix][..], close.hash().as_byte_slice()].concat();
            let write = delta
                .entries
                .iter()
                .find(|entry| matches!(entry, PalwDeltaEntryV2::KernelRouteRow { key: row_key, .. } if row_key == &key))
                .unwrap();
            actual.entries.push(write.clone());
        }
        let retained = apply_delta_v2(&state, &actual, &node.bundle.state).unwrap();
        let record = PalwStateDeltaRecordV2 { state_root: retained.state_root(), delta_borsh: borsh::to_vec(&actual).unwrap() };
        store.set_delta_record_for_tests(accepted.hash(), record).unwrap();
        store.set_tip_for_tests(accepted.hash(), &retained).unwrap();
    }
    let chain = node.vp().palw_network_domain_v2().as_bytes();
    let correct_attempt = palw_qf1::attempt(registration, &seed).unwrap();
    let mut wrong_attempt = correct_attempt;
    wrong_attempt[0] ^= 1;
    let early_eos = native_certificate_fixture() && replay.is_none() && std::env::var_os("MISAKA_PRIVATE_TB1_EARLY_EOS").is_some();
    let end_case = native_certificate_fixture() && replay.is_none() && std::env::var_os("MISAKA_PRIVATE_TB1_END_CASE").is_some();
    assert!(!(early_eos && end_case));
    let relation = if end_case {
        Qf1TerminalRelation::End
    } else if early_eos {
        Qf1TerminalRelation::EarlyEos
    } else {
        Qf1TerminalRelation::Stop
    };
    // The disputed Original either continues after EOS or lies about its Stop reason.
    let token = 151645u32.to_le_bytes();
    let non_eos = 151646u32.to_le_bytes();
    let answers = if early_eos { &[token, non_eos, token][..] } else { &[token] };
    let t = answers.len() as u32;
    let mut answer =
        TreeBuilder::with_openings(correct_attempt, TreeKind::Answer, u64::from(t), u64::from(t), [Some(0), early_eos.then_some(1)])
            .unwrap();
    for bytes in answers {
        answer.push(bytes).unwrap();
    }
    let (answer, [early_path, ordinary_path]) = answer.finish_with_openings().unwrap();
    let mut stop = [0; 18];
    stop[0] = 3;
    stop[1..5].copy_from_slice(&13u32.to_le_bytes());
    stop[5..9].copy_from_slice(&t.to_le_bytes());
    stop[9..13].copy_from_slice(&t.to_le_bytes());
    stop[13..17].copy_from_slice(&token);
    stop[17] = u8::from(!early_eos && !end_case);
    let stop_index = u64::from(t) + 1;
    let trace_count = u64::from(record_count(t).unwrap()) + stop_index + 2;
    let input = 1u32.to_le_bytes();
    let synthetic_z = [0; 64];
    let input = if end_case && observer_model.is_some() {
        let (_, state) = node.chain.tip_state();
        let branch = inputs
            .derive_native_at_parent(node.api().as_ref(), &state, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
            .unwrap();
        let tokens = branch.derived().tokens();
        let bytes: Vec<_> = tokens.iter().map(|token| token.to_le_bytes()).collect();
        TreeRoot::build(correct_attempt, TreeKind::Input, bytes.iter().map(|word| word.as_slice()), tokens.len() as u64).unwrap()
    } else {
        TreeRoot::build(correct_attempt, TreeKind::Input, std::iter::once(input.as_slice()), 1).unwrap()
    };
    let readout_root = TreeRoot::build(correct_attempt, TreeKind::Readout, std::iter::once(synthetic_z.as_slice()), 1).unwrap();
    let (chunk, mut end) = crate::pipeline::virtual_processor::tests::qf1_terminal_records::single_token_end(
        [&input, &answer, &readout_root],
        &synthetic_z,
    );
    *end.last_mut().unwrap() ^= 1; // Contradict the final Readout digest before committing the End record.
    let mut trace = TreeBuilder::with_openings(
        correct_attempt,
        TreeKind::Trace,
        trace_count,
        trace_count,
        [Some(stop_index), end_case.then_some(trace_count - 2), end_case.then_some(trace_count - 1)],
    )
    .unwrap();
    for index in 0..trace_count {
        let record: &[u8] = if index == stop_index {
            &stop
        } else if end_case && index == trace_count - 2 {
            &chunk
        } else if end_case && index == trace_count - 1 {
            &end
        } else {
            &[1]
        };
        trace.push(record).unwrap();
    }
    let (trace, [stop_path, chunk_path, end_path]) = trace.finish_with_openings().unwrap();
    let roots = [input, answer, readout_root, trace];
    let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
    let mut writer = body.as_mut_slice();
    borsh::BorshSerialize::serialize(&roots.each_ref().map(|root| root.count()), &mut writer).unwrap();
    borsh::BorshSerialize::serialize(&roots.each_ref().map(|root| root.digest), &mut writer).unwrap();
    borsh::BorshSerialize::serialize(&ticket(roots.each_ref()).unwrap(), &mut writer).unwrap();
    let extra_trace =
        native_court_expiry() == Some(CourtExpiry::Clear) && std::env::var_os("MISAKA_PRIVATE_TB1_WORK_EXTRA_TRACE").is_some();
    let wrong_length =
        native_court_expiry() == Some(CourtExpiry::Clear) && std::env::var_os("MISAKA_PRIVATE_FOW1_WRONG_LENGTH").is_some();
    let mut independently_produced = None;
    let mut fixture = None;
    if let Some((inputs, instance)) = replay {
        let (_, state) = node.chain.tip_state();
        let branch = inputs
            .derive_native_at_parent(node.api().as_ref(), &state, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
            .unwrap();
        let input = branch.derived();
        assert_eq!((input.attempt(), input.registration_key()), (&correct_attempt, &slot.registration));
        if let Some(fault) = native_input_fault() {
            assert!(!native_computation_court_fixture());
            let case = input_court::disclosures(fault, input, instance.identity().descriptor, registration);
            borsh::BorshSerialize::serialize(&case.body, &mut body.as_mut_slice()).unwrap();
            fixture = Some(case);
        } else {
            let trace = instance
                .produce_trace(
                    input.tokens(),
                    input.terms().decode_tokens,
                    input.terms().max_leaves,
                    Hash64::from_bytes(slot.registration),
                    correct_attempt,
                    kaspa_hashes::blake2b_512_keyed(b"", registration),
                    None,
                )
                .unwrap();
            let mut roots = trace.roots;
            let mut original_ticket = trace.ticket;
            if wrong_length {
                use misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody;
                independently_produced = Some(LocalOriginalBody {
                    counts: roots.map(|root| root.count()),
                    roots: roots.map(|root| Hash64::from_bytes(root.digest)),
                    ticket: trace.ticket,
                });
                let count = match std::env::var("MISAKA_PRIVATE_FOW1_WRONG_LENGTH").unwrap().as_str() {
                    "short" => roots[1].count().checked_sub(1).filter(|n| *n > 0).unwrap(),
                    "long" => roots[1].count() + 1,
                    mode => panic!("unknown FOW1 length fixture {mode}"),
                };
                assert!(count <= u64::from(input.terms().decode_tokens));
                roots[1] = TreeRoot::from_claimed_digest(correct_attempt, TreeKind::Answer, count, roots[1].digest).unwrap();
                let n = instance.trace_leaf_count(input.tokens().len() as u32, count as u32, input.terms().max_leaves).unwrap();
                roots[3] = TreeRoot::from_claimed_digest(correct_attempt, TreeKind::Trace, n, roots[3].digest).unwrap();
                original_ticket = ticket(roots.each_ref()).unwrap();
            }
            if extra_trace {
                let trace_root = roots[3];
                roots[3] = TreeRoot::from_claimed_digest(correct_attempt, TreeKind::Trace, trace_root.count() + 1, trace_root.digest)
                    .unwrap();
                original_ticket = ticket(roots.each_ref()).unwrap();
            }
            let original = misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody {
                counts: roots.map(|root| root.count()),
                roots: roots.map(|root| Hash64::from_bytes(root.digest)),
                ticket: original_ticket,
            };
            borsh::BorshSerialize::serialize(&original, &mut body.as_mut_slice()).unwrap();
        }
    }
    if let Some((artifact, metadata)) = readout
        && native_computation_court_fixture()
    {
        let tir_artifact = std::env::var_os("MISAKA_PRIVATE_TB1_TIR_COURT").is_some().then_some(artifact);
        let class = artifact.class().unwrap();
        let case = if let Ok(mode) = std::env::var("MISAKA_PRIVATE_TB1_TRACE_GEOMETRY") {
            let extra_record = match mode.as_str() {
                "correct" => false,
                "extra" => true,
                _ => panic!("QF1 trace geometry fixture expects correct or extra"),
            };
            decision_court::geometry(&class, metadata, correct_attempt, extra_record)
        } else if std::env::var_os("MISAKA_PRIVATE_TB1_DECISION_COURT").is_some() {
            decision_court::disclosures(&class, metadata, correct_attempt, 3)
        } else {
            readout_court::committed_disclosures(&class, metadata, correct_attempt, 3, tir_artifact)
        };
        borsh::BorshSerialize::serialize(&case.body, &mut body.as_mut_slice()).unwrap();
        fixture = Some(case);
    }
    let original_template = |node: &mut Rig, attempt, body: &[u8; QF1_ORIGINAL_BODY_BYTES], automatic_marker: bool| {
        let claim = signing_id(&chain, &slot.registration, slot.slot, &attempt, body);
        let signature = ml_dsa_87::sign(
            owner,
            claim.as_byte_slice(),
            misaka_palw_remote::tb1_exposure::exec_input::LOCAL_ORIGINAL_DOMAIN,
            [94; 32],
        )
        .unwrap();
        let reference = Moe2AwardReference::for_slot(claim, attempt, slot);
        let original = Qf1OriginalCarrier { gc2: None, body, signature: signature.as_slice().try_into().unwrap() };
        let mut payloads = vec![original.encode(), reference.encode_with_registration(registration).unwrap()];
        if std::env::var_os("MISAKA_PRIVATE_FOW1_PRODUCER_CONSENT").is_some() {
            use kaspa_consensus_core::palw_tb1::exec_registration::{
                PRODUCER_CONSENT_DOMAIN, producer_consent_message, producer_consent_payload,
            };
            let card = TestConsensus::palw_v2_registry_keypair(0);
            let sig = libcrux_ml_dsa::ml_dsa_87::sign(
                &card.signing_key,
                &producer_consent_message(&chain, &slot.registration, slot.slot),
                PRODUCER_CONSENT_DOMAIN,
                [76; 32],
            )
            .unwrap();
            payloads.push(producer_consent_payload(&node.chain.bonds[0], &sig));
        }
        let txs = stable_panel::evidence_transactions(node, payloads);
        let txids: Vec<_> = txs.iter().map(|tx| tx.id()).collect();
        let mut miner = new_miner_data();
        if !automatic_marker {
            miner.extra_data = claim.as_byte_slice().to_vec();
        }
        (claim, txids, stable_panel::heartbeat_with_transactions(node, miner, txs))
    };
    let (_, before_original) = node.chain.tip_state();
    let before_credit = (before_original.safe_weight(), before_original.safe_frontier(), before_original.settled_attempt_finals());
    drop(before_original);
    if native_court_expiry() == Some(CourtExpiry::Clear) {
        let mut forged_ticket = body;
        forged_ticket[QF1_ORIGINAL_BODY_BYTES - 32..].fill(0);
        let (claim, txids, template) = original_template(node, correct_attempt, &forged_ticket, false);
        let block = node.take(template, "QF1 Original with a signed substituted Ticket").await;
        await_certificate_fixture_checkpoint(node, &block.header).await;
        assert!(txids.iter().all(|id| block.transactions.iter().any(|tx| tx.id() == *id)));
        let (tip, state) = node.chain.tip_state();
        assert_eq!(tip, block.hash());
        assert!(state.qf1_original_receipt(claim).is_none());
        assert!(state.qf1_panel_intake(close.hash(), tip).unwrap().next().is_none());
        peer_log!("TB1 native withheld Original and PANEL intake for a signed substituted Ticket");
    }
    for (attempt, expected) in [(wrong_attempt, None), (correct_attempt, Some(Qf1OriginalVerification::AwaitingReplay))] {
        let (claim, txids, template) = original_template(node, attempt, &body, expected.is_some());
        let block = node.take(template, "QF1 Original referencing the retained EXEC certificate").await;
        await_certificate_fixture_checkpoint(node, &block.header).await;
        assert!(txids.iter().all(|id| block.transactions.iter().any(|tx| tx.id() == *id)));
        let (tip, state) = node.chain.tip_state();
        assert_eq!(tip, block.hash());
        assert_eq!(state.qf1_original_verification(claim), expected);
        let producer = expected.and_then(|_| std::env::var_os("MISAKA_PRIVATE_FOW1_PRODUCER_CONSENT").map(|_| node.chain.bonds[0]));
        assert_eq!(state.qf1_original_producer(claim, tip), producer);
        assert!(state.qf1_original_producer(claim, close.hash()).is_none());
        if producer.is_some() {
            use kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2;
            let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&state)).unwrap();
            let restored = borsh::from_slice::<PalwStateCarriageV2>(&bytes)
                .unwrap()
                .into_state(&node.bundle.state, Some(state.state_root()))
                .unwrap();
            assert_eq!(restored.qf1_original_producer(claim, tip), producer);
            let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(tip).unwrap();
            let previous = revert_delta_v2(&restored, &journal, &node.bundle.state).unwrap();
            assert!(previous.qf1_original_producer(claim, tip).is_none());
            let reapplied = apply_delta_v2(&previous, &journal, &node.bundle.state).unwrap();
            assert_eq!(reapplied.state_root(), state.state_root());
            assert_eq!(reapplied.qf1_original_producer(claim, tip), producer);
        }
        let mut intake = state.qf1_panel_intake(close.hash(), tip).unwrap();
        let admitted = expected.map(|_| {
            (
                slot.slot,
                claim,
                Qf1PanelOriginal {
                    original_block: tip,
                    deadline: state.qf1_original_receipt(claim).unwrap().1,
                    registration: Hash64::from_bytes(slot.registration),
                    funding_ref: Hash64::from_bytes(Moe2ExecSlot::consent_ref(slot.registration, slot.slot)),
                },
            )
        });
        assert_eq!(intake.next().transpose().unwrap(), admitted);
        assert!(intake.next().is_none());
        assert!(state.bond_budget().unwrap().claim_row(&slot.reservation_key()).is_none());
    }
    let original_block = node.chain.sink();
    let original = signing_id(&chain, &slot.registration, slot.slot, &correct_attempt, &body);
    if let Some(expected) = independently_produced {
        let (_, parent) = node.chain.tip_state();
        let branch = inputs
            .derive_native_at_parent(node.api().as_ref(), &parent, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
            .unwrap();
        let instance = replay.unwrap().1;
        assert_eq!(branch.derived().registered_qf1_identity().unwrap(), instance.identity());
        let (claimed, actual) = branch.replay_accepted_original(node.api().as_ref(), original_block, original, instance).unwrap();
        assert_ne!(claimed.counts[1], actual.counts[1]);
        assert_eq!(actual, expected);
        let audit = inputs
            .audit_live_original(node.api().as_ref(), &parent, original, node.config.params.max_block_mass as usize, instance)
            .unwrap();
        assert!(matches!(audit, misaka_palw_remote::tb1_exposure::exec_input::PublicOriginalAudit::MismatchNeedsOpenings));
        assert!(parent.qf1_panel_approval_block(original).is_none());
        peer_log!("FOW1 independent replay found actual answer length {} against signed {}", actual.counts[1], claimed.counts[1]);
        return;
    }
    let assert_no_fow1_credit = |state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, work: Hash64| {
        assert_eq!((state.safe_weight(), state.safe_frontier(), state.settled_attempt_finals()), before_credit);
        assert!(!state.round_finals().1.values().any(|row| row.claim_id == original));
        assert!(state.private_moe2_attempt_work(&correct_attempt).is_none());
        assert!(state.private_moe2_work_claim(&work).is_none());
        assert!(state.private_moe2_exec_settlement(&original).is_none());
    };
    let mut fow1_subject = None;
    if native_court_expiry() == Some(CourtExpiry::Clear) {
        use kaspa_consensus_core::errors::block::RuleError::PrivateMoe2AwardMalformed;
        let (_, parent) = node.chain.tip_state();
        let block = node.api().get_block(original_block).unwrap();
        let source = Moe2AwardSource::from_transactions(block.transactions.iter()).unwrap();
        let check = node.vp().check_private_moe2_award_ticket(&parent, source);
        if losing_ticket_fixture() {
            assert!(matches!(check, Err(PrivateMoe2AwardMalformed("QF1 Original Ticket misses the frozen EXEC target"))));
        } else {
            check.unwrap();
            use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{TAG, disclosure_payload, work_disclosure};
            use misaka_palw_tir_exec::node::TirParamOpenerV1;
            let (artifact, metadata) = readout.expect("registered work metadata");
            let (inputs, instance) = replay.expect("certified EXEC inputs");
            let branch = inputs
                .derive_native_at_parent(
                    node.api().as_ref(),
                    &parent,
                    close.hash(),
                    slot.slot,
                    node.config.params.max_block_mass as usize,
                )
                .unwrap();
            let input = branch.derived();
            let class = artifact.class().unwrap();
            let opening = artifact.param_opening(0).unwrap();
            let payload = disclosure_payload(&class.layout, metadata, input.terms().job_tokens, &opening).unwrap();
            let job_offset = payload.len() - TAG.len() - borsh::object_length(&opening).unwrap() - 4 * input.terms().job_tokens.len();
            let transactions = stable_panel::evidence_transactions(node, [payload]);
            let wire = work_disclosure(&transactions).unwrap();
            let resolved = node.vp().resolve_private_moe2_award_work(&parent, source, wire);
            if extra_trace {
                assert!(matches!(
                    resolved,
                    Err(PrivateMoe2AwardMalformed("QF1 Readout trace differs from program or registration geometry"))
                ));
                peer_log!("FOW1 rejected target-meeting Original {original} with an extra signed trace leaf");
                return;
            }
            let work = resolved.unwrap();
            // Keep the accepted header and all signed carriers; change only transaction order.
            for replace_close in [false, true] {
                let accepted = if replace_close { close } else { &block };
                let mut txs: Vec<_> = accepted.transactions.iter().cloned().collect();
                txs.swap(0, 1);
                let reordered = kaspa_consensus_core::block::Block::from_arcs(accepted.header.clone(), txs);
                let (exec, original) = if replace_close { (&reordered, &block) } else { (close, &reordered) };
                assert!(matches!(
                    kaspa_consensus_core::palw_tb1::qf1_work_carrier::resolve_certified_work(
                        &chain, &parent, source, exec, original, wire
                    ),
                    Err(kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(
                        kaspa_consensus_core::palw_tb1::qf1_work_carrier::WorkError::History
                    ))
                ));
            }
            let producer = std::env::var_os("MISAKA_PRIVATE_FOW1_PRODUCER_CONSENT").map(|_| node.chain.bonds[0]);
            assert_eq!(work.certification_subject().producer(), producer);
            let key = instance.computational_work_key(input.tokens(), input.terms().decode_tokens).unwrap();
            assert_eq!(work.key(), key);
            let parent_block = parent.last_point().unwrap().block;
            work.check_binding(parent_block, source.reference, wire, key).unwrap();
            assert!(work.check_binding(close.hash(), source.reference, wire, key).is_err());
            let replaced_source = Moe2AwardReference { attempt: wrong_attempt, ..source.reference };
            assert!(work.check_binding(parent_block, replaced_source, wire, key).is_err());
            assert!(work.check_binding(parent_block, source.reference, wire, Hash64::default()).is_err());
            let mut bad_job = wire.to_vec();
            bad_job[job_offset] ^= 1;
            assert!(work.check_binding(parent_block, source.reference, &bad_job, key).is_err());
            assert!(matches!(
                node.vp().resolve_private_moe2_award_work(&parent, source, &bad_job),
                Err(PrivateMoe2AwardMalformed("QF1 job tokens differ from the signed EXEC commitment"))
            ));
            let mut bad_inventory = wire.to_vec();
            *bad_inventory.last_mut().unwrap() ^= 1;
            assert!(node.vp().resolve_private_moe2_award_work(&parent, source, &bad_inventory).is_err());
            use kaspa_consensus_core::palw_security_certification_v1::{
                palw_certification_id_v1, palw_kernel_claim_certification_id_v1, palw_native_certification_id_v39,
            };
            if std::env::var_os("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").is_some() {
                let signature = ml_dsa_87::sign(owner, &slot.registration, REGISTRATION_DOMAIN, [97; 32]).unwrap();
                mad2_registered_qf1::exercise(node, source, wire, registration, &signature, inputs, slot.slot).await;
                return;
            }
            let subject = work.certification_subject();
            assert_ne!(*subject.id(), palw_certification_id_v1(&original));
            assert_ne!(*subject.id(), palw_kernel_claim_certification_id_v1(&original.as_bytes()));
            assert_ne!(*subject.id(), palw_native_certification_id_v39(&original));
            assert_eq!(parent.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
            assert_no_fow1_credit(&parent, key);
            assert!(subject.certified_payment(&parent, &node.bundle.state, parent.last_point().unwrap().daa_score).is_none());
            fow1_subject = Some((subject, key));
            peer_log!("TB1 native checked settlement binding for numerical work {key}");
        }
        let wrong_source = Moe2AwardSource::archived(Moe2AwardReference { attempt: wrong_attempt, ..source.reference });
        assert!(matches!(
            node.vp().check_private_moe2_award_ticket(&parent, wrong_source),
            Err(PrivateMoe2AwardMalformed("QF1 winning Ticket differs from the admitted Original"))
        ));
        peer_log!("TB1 native checked frozen EXEC target losing={}", losing_ticket_fixture());
    }
    if let Some(mut fixture) = fixture {
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling;
        let relation = fixture.relation;
        let (case_domain, verdict_domain) = relation.certified_case_domains().unwrap();
        let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
        let case_template = |node: &mut Rig, disclosure: &[u8]| {
            let marker: [u8; 64] = Sha3_512::new()
                .chain_update(case_domain)
                .chain_update(chain)
                .chain_update(original_block.as_bytes())
                .chain_update(original.as_bytes())
                .chain_update(disclosure)
                .finalize()
                .into();
            let payload = Qf1TerminalCarrier { relation, original_block, disclosure }.encode().unwrap();
            let mut miner = new_miner_data();
            miner.extra_data = marker.to_vec();
            let txs = stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()]);
            (marker, stable_panel::heartbeat_with_transactions(node, miner, txs))
        };
        let (_, state) = node.chain.tip_state();
        let origin = node.api().get_block(original_block).unwrap();
        if relation != Qf1TerminalRelation::ExecInput {
            let mut wrong_metadata = fixture.cases[0].0.clone();
            let metadata_offset = u32::from_le_bytes(wrong_metadata[..4].try_into().unwrap()) as usize + 4;
            wrong_metadata[metadata_offset] ^= 1;
            fixture.rejected.push((wrong_metadata, "QF1 Readout metadata differs from the signed descriptor"));
        }
        for (wire, failure) in fixture.rejected {
            let (_, template) = case_template(node, &wire);
            let candidate = template.to_immutable();
            let source = Moe2AwardSource::from_transactions(candidate.transactions.iter()).unwrap();
            assert_eq!(
                Qf1TerminalRuling::prepare_certified(&node.config.params, chain, &state, source, close, &origin, &candidate).err(),
                Some(failure)
            );
        }

        for (disclosure, refuted) in fixture.cases {
            let (marker, template) = case_template(node, &disclosure);
            let case = node.take(template, "QF1 committed computation case").await;
            await_certificate_fixture_checkpoint(node, &case.header).await;
            let verdict: [u8; 64] = Sha3_512::new()
                .chain_update(verdict_domain)
                .chain_update(case.hash().as_bytes())
                .chain_update(marker)
                .chain_update([u8::from(refuted)])
                .finalize()
                .into();
            let (_, pending) = node.chain.tip_state();
            assert!(pending.qf1_terminal_verdict_pending(&verdict, case.header.daa_score));
            let mut miner = new_miner_data();
            miner.extra_data = verdict.to_vec();
            let template = stable_panel::heartbeat(node, miner);
            let decision = node.take(template, "QF1 committed computation verdict").await;
            await_certificate_fixture_checkpoint(node, &decision.header).await;
            let (_, state) = node.chain.tip_state();
            assert_eq!(state.qf1_terminal_blocks_award(original), refuted);
            assert!(!state.qf1_terminal_verdict_pending(&verdict, decision.header.daa_score));
            let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(decision.hash()).unwrap();
            let restored = revert_delta_v2(&state, &journal, &node.bundle.state).unwrap();
            assert_eq!(restored.state_root(), pending.state_root());
            assert!(restored.qf1_terminal_verdict_pending(&verdict, decision.header.daa_score));
            if relation == Qf1TerminalRelation::ExecInput {
                use kaspa_consensus_core::palw_qf1::terminal::TerminalOutcome;
                let (inputs, _) = replay.unwrap();
                let api = node.api().as_ref();
                let branch = inputs
                    .derive_native_at_parent(api, &state, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                    .unwrap();
                let readback = branch.read_published_terminal_verdict(api, original, case.hash(), decision.hash()).unwrap();
                assert_eq!(readback == TerminalOutcome::ComputationRefuted, refuted);
            }
            peer_log!("TB1 native Court relation={relation:?} refuted={refuted} case={} verdict={}", case.hash(), decision.hash());
        }
        return;
    }
    let mut panel_close_hash = None;
    let mut panel_certificate = None;
    if native_certificate_fixture() {
        let (at, state) = node.chain.tip_state();
        let receipt = state.tb1_exec_close_receipt(close.hash()).unwrap();
        let (_, panel) = state.tb1_exec_panel_preparation(receipt.preparation, at).unwrap();
        let round = panel.round();
        let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(original_block).unwrap();
        let reverted = revert_delta_v2(&state, &delta, &node.bundle.state).unwrap();
        let parent = reverted.last_point().unwrap().block;
        assert!(reverted.qf1_panel_intake(close.hash(), parent).unwrap().next().is_none());
        assert!(reverted.qf1_original_receipt(original).is_none());

        let tip_intake = state.qf1_panel_intake(close.hash(), at).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert!(
            tip_intake
                .iter()
                .any(|(index, claim, row)| *index == slot.slot && *claim == original && row.original_block == original_block)
        );
        let carrying_tip = node.api().get_block(original_block).unwrap();
        assert!(Qf1OriginalAdmission::tip_carries_slot(&chain, &reverted, close, slot.slot, &carrying_tip));
        assert!(!Qf1OriginalAdmission::tip_carries_slot(&chain, &reverted, close, slot.slot + 1, &carrying_tip));

        let mut alternative_roots = roots;
        let answer = 151646u32.to_le_bytes();
        alternative_roots[1] = TreeRoot::build(correct_attempt, TreeKind::Answer, std::iter::once(answer.as_slice()), 1).unwrap();
        let mut alternative = [0; QF1_ORIGINAL_BODY_BYTES];
        let mut writer = alternative.as_mut_slice();
        borsh::BorshSerialize::serialize(&alternative_roots.each_ref().map(|root| root.count()), &mut writer).unwrap();
        borsh::BorshSerialize::serialize(&alternative_roots.each_ref().map(|root| root.digest), &mut writer).unwrap();
        borsh::BorshSerialize::serialize(&ticket(alternative_roots.each_ref()).unwrap(), &mut writer).unwrap();

        let (duplicate, _, template) = original_template(node, correct_attempt, &alternative, false);
        assert_ne!(duplicate, original);
        let (_, admitted) = node.chain.tip_state();
        assert_eq!(
            Qf1OriginalAdmission::check_certified_slot_open(&admitted, close.hash(), slot.slot, template.header.blue_score),
            Err("QF1 PANEL slot already has an Original"),
        );
        drop(admitted);
        assert!(template.header.blue_score < round.close_blue_score);
        let competing = node.take(template, "second signed Original for the same EXEC slot").await;
        await_certificate_fixture_checkpoint(node, &competing.header).await;
        let (_, state) = node.chain.tip_state();
        assert!(state.qf1_original_receipt(duplicate).is_none());
        assert_eq!(state.qf1_original_receipt(original).unwrap().0, original_block);

        for _ in 0..16 {
            let parent_header = node.api().get_header(node.chain.sink()).unwrap();
            if parent_header.blue_score + 1 == round.close_blue_score {
                break;
            }
            let heartbeat = stable_panel::next(node, 0).await;
            await_certificate_fixture_checkpoint(node, &heartbeat.header).await;
        }
        let (panel_parent, state) = node.chain.tip_state();
        let (_, _, late) = original_template(node, correct_attempt, &alternative, false);
        let late = late.to_immutable();
        assert_eq!(late.header.blue_score, round.close_blue_score);
        let source = Moe2AwardSource::from_transactions(late.transactions.iter()).unwrap();
        assert_eq!(
            Qf1OriginalAdmission::prepare_certified(&chain, &state, source, close, &late).err(),
            Some("QF1 Original arrived at or after PANEL close"),
        );

        let (panel_policy, provider) = native_fixture_panel_policy();
        let candidates = panel_policy.candidates;
        let material = Hash64::from_u64_word(83);
        let policy = replay_policy_id(panel_policy.seats);
        // Compute the historical consumer commitment independently. Sign the
        // assignment to this admitted Original under the genesis-pinned key.
        let (_, _, row) = state.qf1_panel_intake(close.hash(), panel_parent).unwrap().next().unwrap().unwrap();
        let message = panel_policy.material_message(chain, close.hash(), original, &row, material);
        let assignment = ml_dsa_87::sign(&provider.signing_key, &message, MATERIAL_DOMAIN, [97; 32]).unwrap();
        let mut consumers = Sha3_512::new()
            .chain_update(b"MISAKA/private/QF1/local-panel-inputs/v1")
            .chain_update(closure.consumer_set_root)
            .chain_update(close.hash().as_bytes())
            .chain_update(accepted.hash().as_bytes())
            .chain_update(seed.as_bytes())
            .chain_update(1u32.to_be_bytes())
            .chain_update(slot.slot.to_be_bytes())
            .chain_update(slot.registration)
            .chain_update(original.as_bytes())
            .chain_update(original_block.as_bytes())
            .chain_update(Moe2ExecSlot::consent_ref(slot.registration, slot.slot))
            .chain_update(material.as_bytes())
            .chain_update(state.qf1_original_receipt(original).unwrap().1.to_be_bytes())
            .chain_update((candidates.len() as u32).to_be_bytes());
        for &(id, weight) in &candidates {
            consumers.update(id.as_bytes());
            consumers.update(weight.to_be_bytes());
        }
        let cohort = Tb1MiningClosure {
            round,
            qual_root: panel.qualification().root(),
            consumer_set_root: consumers.finalize().into(),
            policy_root: policy.as_bytes(),
        };
        let mut miner = new_miner_data();
        miner.extra_data = cohort.commitment(panel_parent).to_vec();
        let retained_exec = node.config.params.private_retained_exec_roots();
        if retained_exec {
            omit_exec_body_for_panel(node, close, &state);
        }
        let invalid_payload = panel_policy.carrier(close.hash(), &[(Hash64::from_u64_word(84), &assignment)]);
        let invalid = stable_panel::evidence_template(node, miner.clone(), invalid_payload).to_immutable();
        assert!(node.vp().resolve_private_tb1_panel_close(&invalid, panel_parent, &state).unwrap().is_none());
        let missing = stable_panel::evidence_template(node, miner.clone(), panel_policy.carrier(close.hash(), &[])).to_immutable();
        assert!(node.vp().resolve_private_tb1_panel_close(&missing, panel_parent, &state).unwrap().is_none());
        let provider_dir = kaspa_database::utils::get_kaspa_tempdir();
        let outbox = misaka_palw_remote::tb1_exposure::worker::ReleaseOutbox::open(provider_dir.path()).unwrap();
        let prepare = |node: &Rig| {
            let txs = stable_panel::evidence_transactions(node, [outbox.panel_payload(close.hash(), &panel_policy).unwrap()]);
            let ready =
                misaka_palw_remote::tb1_exposure::worker::certificate::panel_close_ready(node.api().as_ref(), panel_parent, &txs[0])
                    .unwrap();
            (txs, ready)
        };
        assert!(!prepare(node).1);
        outbox.publish_panel_assignments(close.hash(), &panel_policy, &[(Hash64::from_u64_word(84), &assignment)]).unwrap();
        assert!(!prepare(node).1);
        outbox.publish_panel_assignments(close.hash(), &panel_policy, &[(material, &assignment)]).unwrap();
        let (txs, ready) = prepare(node);
        assert!(ready);
        use kaspa_consensus_core::{
            coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
            merkle::{calc_hash_merkle_root, calc_hash_merkle_root_pre_crescendo},
        };
        let clocked = node.api().has_validation_time_for_test();
        if clocked {
            node.chain.ctx.simulated_time += node.config.params.target_time_per_block();
            stable_panel::arm(node);
        }
        let expected_marker = cohort.commitment(panel_parent);
        let carrier = txs[0].id();
        let build = |miner_data| {
            node.api()
                .build_block_template(miner_data, Box::new(OnetimeTxSelector::new(txs.clone())), TemplateBuildMode::Standard)
                .expect("standard PANEL close template")
        };
        let check = |block: &MutableBlock| {
            assert_eq!(block.header.blue_score, round.close_blue_score);
            let coinbase = &block.transactions[0];
            let marker = coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker);
            assert_eq!(marker, Some(expected_marker));
            assert!(block.transactions.iter().skip(1).any(|tx| tx.id() == carrier));
            assert!(block.transactions.iter().all(Transaction::id_is_current));
            let root = if node.config.params.crescendo_activation.is_active(block.header.daa_score) {
                calc_hash_merkle_root(block.transactions.iter())
            } else {
                calc_hash_merkle_root_pre_crescendo(block.transactions.iter())
            };
            assert_eq!(block.header.hash_merkle_root, root);
        };
        let empty = new_miner_data();
        assert!(empty.extra_data.is_empty());
        let mut template = build(empty);
        assert_eq!(template.selected_parent_hash, panel_parent);
        assert_eq!(template.miner_data.extra_data.as_slice(), &expected_marker);
        // The standard builder must commit the marker before the heartbeat
        // adapter gets another chance to attach it.
        check(&template.block);
        let explicit = build(miner);
        assert_eq!(explicit.miner_data.extra_data.as_slice(), &expected_marker);
        check(&explicit.block);

        node.nonce += 1;
        template.block.header.nonce = node.nonce;
        template.block.header.finalize();
        let (template, _) = node.vp().heartbeat_adapt_block_template(template).expect("the heartbeat lane is open");
        if clocked {
            node.chain.ctx.simulated_time = node.chain.ctx.simulated_time.max(template.block.header.timestamp);
            stable_panel::arm(node);
        }
        let panel_close = node.take(template.block, "PANEL close committing the indexed intake and signed material").await;
        let (_, retained) = node.chain.tip_state();
        let recorded = retained.tb1_panel_close(panel_close.hash()).expect("ordinary acceptance recorded the PANEL close");
        assert_eq!(recorded.closure().commitment(panel_parent), cohort.commitment(panel_parent));
        let (_, actual) = node.vp().palw_state_v2_store.read().delta_of(panel_close.hash()).unwrap();
        let reverted = revert_delta_v2(&retained, &actual, &node.bundle.state).unwrap();
        assert_eq!(reverted.state_root(), state.state_root());
        assert!(reverted.tb1_panel_close(panel_close.hash()).is_none());
        if retained_exec {
            assert!(node.api().get_block(close.hash()).is_err());
            assert!(retained.tb1_pending_exec_roots(close.hash()).is_none());
            assert!(reverted.tb1_pending_exec_roots(close.hash()).is_some());
            if let Some((inputs, _)) = replay {
                let api = node.api().as_ref();
                let (_, payload) = inputs.close_carrier(closure.policy_root, node.config.params.max_block_mass as usize).unwrap();
                let derive = |limit| inputs.derive_native_at_parent(api, &retained, close.hash(), slot.slot, limit);
                let branch = derive(payload.len()).unwrap();
                assert_eq!(branch.derived().registration_key(), &slot.registration);
                assert_eq!(branch.derived().attempt(), &correct_attempt);
                assert!(derive(payload.len() - 1).is_err());
                assert!(api.palw_tb1_certified_exec(panel_parent, close.hash()).is_err());
                let checkpoint = kaspa_database::utils::get_kaspa_tempdir();
                let target = checkpoint.path().join("pruned-exec-input");
                node.api().checkpoint_database(&target);
                let cold = stable_panel::reopen_checkpoint(&node.config, &target);
                let (tip, reopened) = cold.virtual_processor().palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
                assert_eq!((tip, reopened.state_root()), (panel_close.hash(), retained.state_root()));
                assert!(cold.get_block(close.hash()).is_err());
                let preparation = reopened.tb1_exec_close_receipt(close.hash()).unwrap().preparation;
                let price_anchor = cold.get_ghostdag_data(preparation).unwrap().selected_parent;
                let blue = cold.get_header(price_anchor).unwrap().blue_score;
                let vp = cold.virtual_processor();
                assert_eq!(
                    vp.exec_reservation_anchor_score(&reopened, tip, close.hash(), slot.slot, slot.reservation_key()),
                    Ok(blue)
                );
                assert!(
                    vp.exec_reservation_anchor_score(&reopened, preparation, close.hash(), slot.slot, slot.reservation_key()).is_err()
                );
                peer_log!("pruned EXEC close retains quote anchor blue score {blue}");
                let recovered =
                    inputs.derive_native_at_parent(cold.as_ref(), &reopened, close.hash(), slot.slot, payload.len()).unwrap();
                assert_eq!(recovered.derived().tokens(), branch.derived().tokens());
                assert_eq!(recovered.derived().attempt(), branch.derived().attempt());
                peer_log!("FOW1 EXEC input recovered after close-body pruning at exact carrier length {}", payload.len());
            }
            // Subsequent audit helpers independently reconstruct the original slot from its carrier.
            let mut restore = rocksdb::WriteBatch::default();
            node.vp().block_transactions_store.insert_batch(&mut restore, close.hash(), close.transactions.clone()).unwrap();
            node.vp().db.write(restore).unwrap();
            peer_log!("PANEL committed a signed Original with the EXEC body pruned and recovered its roots on rollback");
        }
        panel_close_hash = Some((panel_close.hash(), panel_parent, cohort.commitment(panel_parent)));
        await_certificate_fixture_checkpoint(node, &panel_close.header).await;
        let panel_q = panel.qualification();
        let tip = loop {
            let tip = node.api().get_block(node.chain.sink()).unwrap();
            if tip.header.daa_score >= round.release_from_daa
                && node.api().is_chain_ancestor_of(panel_close.hash(), tip.header.pruning_point).unwrap()
            {
                break tip;
            }
            assert!(tip.header.daa_score + 2 < round.deadline_exclusive_daa, "PANEL close did not reach pruning in its window");
            let heartbeat = stable_panel::next(node, 0).await;
            await_certificate_fixture_checkpoint(node, &heartbeat.header).await;
        };
        publish_holder_fixture_maturity(node, &tip);
        let observation = settlement_at_tip(node, "pre-publication PANEL");
        let panel_round = round.id();
        let context =
            Tb1ReleaseContext { round_ref: &panel_round, qual_root: panel_q.root(), freeze_id: cohort.commitment(panel_parent) };
        let signed: Vec<_> = keys
            .iter()
            .take(keys.len() - panel_q.roster().f)
            .enumerate()
            .map(|(slot, key)| {
                let shares: Vec<_> = dealers.iter().map(|&dealer| (dealer, field(50 + dealer + slot + 1))).collect();
                selected_holder_release(node, panel_close.hash(), &cohort, &panel_q, key, slot, &shares)
            })
            .collect();
        let rows = views(&signed, context);
        let mut miner = new_miner_data();
        miner.extra_data = batch_commitment(&rows, LIMITS).unwrap().to_vec();
        let block = stable_panel::evidence_template(node, miner, release_batch_payload(&rows, LIMITS).unwrap());
        let panel_batch = node.take(block, "prepared PANEL release batch").await;
        await_certificate_fixture_checkpoint(node, &panel_batch.header).await;
        let parent = panel_batch.hash();
        let api = node.api().as_ref();
        let gate = BranchPublicationGate::observe(api, panel_close.hash(), &cohort, &panel_q, &observation).unwrap();
        let (marker, panel_seed) = gate.assemble_on_branch(api, parent, parent, parent, &rows, &panel_q, LIMITS).unwrap();
        assert_ne!(panel_seed, seed);
        let mut miner = new_miner_data();
        miner.extra_data = marker.to_vec();
        let reference = PanelCertificateReference { close: panel_close.hash(), batch: parent };
        let retained = node.config.params.private_retained_panel_draw();
        if retained {
            let mut prune = rocksdb::WriteBatch::default();
            node.vp().block_transactions_store.delete_batch(&mut prune, panel_close.hash()).unwrap();
            node.vp().db.write(prune).unwrap();
            assert!(node.api().get_block(panel_close.hash()).is_err());
        }
        let template = stable_panel::evidence_template(node, miner, reference.encode());
        let (_, before_certificate) = node.chain.tip_state();
        let panel_cert = node.take(template, "PANEL certificate and draw").await;
        await_certificate_fixture_checkpoint(node, &panel_cert.header).await;
        let (_, state) = node.chain.tip_state();
        let cert = state.tb1_panel_certificate(panel_close.hash()).expect("ordinary block acceptance recorded PANEL certificate");
        assert_eq!((cert.certificate(), cert.seed), (panel_cert.hash(), *panel_seed.as_bytes()));
        let exec_cert = state.tb1_exec_certificate(close.hash()).unwrap().certificate();
        assert_eq!(state.tb1_certificate_pair(close.hash()), Some((exec_cert, panel_close.hash(), panel_cert.hash())));
        assert!(state.tb1_certificate_pair(panel_close.hash()).is_none());
        panel_certificate = Some((panel_cert.hash(), *panel_seed.as_bytes()));

        let draw = state.qf1_panel_draw(original).expect("ordinary PANEL certificate acceptance recorded the draw");
        assert_eq!(state.tb1_certificate_pair_for_duty(close.hash(), &draw), Some((exec_cert, panel_close.hash(), panel_cert.hash())));
        let mut unrelated = draw.clone();
        unrelated.certificate = exec_cert;
        assert!(state.tb1_certificate_pair_for_duty(close.hash(), &unrelated).is_none());
        let expected = PanelReplayCut {
            closure: &cohort,
            close: panel_close.hash(),
            freeze_id: cohort.commitment(panel_parent),
            original,
            original_block,
            deadline: row.deadline,
            candidates: &candidates,
            seats: panel_policy.seats,
        }
        .draw(panel_cert.hash(), panel_seed)
        .unwrap();
        assert_eq!((&draw.selected, draw.duty), (&expected.selected, expected.duty));
        let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(panel_cert.hash()).unwrap();
        let reverted = revert_delta_v2(&state, &journal, &node.bundle.state).unwrap();
        assert_eq!(reverted.state_root(), before_certificate.state_root());
        assert!(reverted.qf1_panel_draw(original).is_none());
        assert!(reverted.tb1_panel_certificate(panel_close.hash()).is_none());
        assert!(reverted.tb1_certificate_pair(close.hash()).is_none());
        if retained {
            assert!(node.api().get_block(panel_close.hash()).is_err());
            use kaspa_consensus_core::{palw_native_resource_v1::preflight_kernel_served_row_v1, palw_state_v2::PalwStateCarriageV2};
            let key = [b"h".as_slice(), panel_close.hash().as_byte_slice()].concat();
            let wire = &before_certificate.kernel_route_state_v1().unwrap().aux[&(212, key.clone())];
            assert_eq!(wire.len(), 285);
            preflight_kernel_served_row_v1(212, &key, wire).unwrap();
            assert!(preflight_kernel_served_row_v1(212, &key, &wire[..284]).is_err());
            let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&before_certificate)).unwrap();
            let snapshot = borsh::from_slice::<PalwStateCarriageV2>(&bytes)
                .unwrap()
                .into_state(&node.bundle.state, Some(before_certificate.state_root()))
                .unwrap();
            assert!(snapshot.tb1_panel_draw_inputs(panel_close.hash()).is_some());
            assert!(state.tb1_panel_draw_inputs(panel_close.hash()).is_none());
            assert!(reverted.tb1_panel_draw_inputs(panel_close.hash()).is_some());
            let mut restore = rocksdb::WriteBatch::default();
            node.vp()
                .block_transactions_store
                .insert_batch(&mut restore, panel_close.hash(), panel_close.transactions.clone())
                .unwrap();
            node.vp().db.write(restore).unwrap();
            peer_log!("PANEL duty matched for a pruned close with an admitted Original; rollback restored draw inputs");
        }

        let actors = native_fixture_panel_actors();
        let selected: Vec<_> =
            draw.selected.iter().map(|&id| actors.iter().find(|key| actor_id(&key.verification_key) == id).unwrap()).collect();
        let sign_reply = |key: &ml_dsa_87::MLDSA87KeyPair| {
            let message = replay_message(&draw.duty, actor_id(&key.verification_key));
            ml_dsa_87::sign(&key.signing_key, &message, REPLAY_SIGNATURE_DOMAIN, [98; 32]).unwrap()
        };
        let outsider = actors.iter().find(|key| !draw.selected.contains(&actor_id(&key.verification_key))).unwrap();
        let signatures: Vec<_> = if let Some((inputs, instance)) = replay {
            let api = node.api().as_ref();
            let limit = node.config.params.max_block_mass as usize;
            let branch = inputs.derive_native_at_parent(api, &state, close.hash(), slot.slot, limit).unwrap();
            let verifier = node.chain.bonds[0];
            assert_eq!(api.fow1_certification_duties_v1(verifier, branch.parent()), Some(Vec::new()));
            assert!(api.fow1_certification_duties_v1(verifier, close.hash()).is_none());
            assert!(branch.replay_fow1_certification(api, verifier, draw.duty, instance).is_err());
            let key = TestConsensus::palw_v2_registry_keypair(0);
            assert_eq!(api.palw_bond_of_pubkey_v2(key.verification_key.as_slice()).unwrap().0, verifier);
            assert!(matches!(inputs.signed_fow1_certification_with_resolver(api, &state, draw.duty, limit,
                |_| panic!("a PANEL draw must not open Gate C model material"), key, [23; 32]),
                Err(why) if why.to_string() == "no outstanding FOW1 certification draw"));
            peer_log!("FOW1 Gate C reader rejects a stale sink and a PANEL draw at the selected Original");
            assert!(branch.replay_native_panel_message(api, &state, original, instance, &outsider.verification_key).is_err());
            assert!(branch.replay_native_panel_message(api, &reverted, original, instance, &selected[0].verification_key).is_err());
            selected
                .iter()
                .map(|key| {
                    let message = branch.replay_native_panel_message(api, &state, original, instance, &key.verification_key).unwrap();
                    ml_dsa_87::sign(&key.signing_key, &message, REPLAY_SIGNATURE_DOMAIN, [98; 32]).unwrap()
                })
                .collect()
        } else {
            selected.iter().map(|key| sign_reply(key)).collect()
        };
        let replies: Vec<_> = selected.iter().zip(&signatures).map(|(key, signature)| (&key.verification_key, signature)).collect();
        let marker = panel_reply_commitment(&draw.duty, &draw.selected, &replies).unwrap();
        let outsider_signature = sign_reply(outsider);
        let mut substituted = replies.clone();
        substituted[0] = (&outsider.verification_key, &outsider_signature);

        let approval_template = |node: &mut Rig, replies| {
            let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
            let txs = stable_panel::evidence_transactions(node, [encode_panel_replies(replies), reference.encode().to_vec()]);
            stable_panel::heartbeat_with_transactions(node, new_miner_data(), txs)
        };
        let read_marker = |block: &kaspa_consensus_core::block::MutableBlock| {
            kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&block.transactions[0].payload)
                .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker)
        };
        let rejected = approval_template(node, &substituted);
        assert!(read_marker(&rejected).is_none());
        let rejected = rejected.to_immutable();
        assert!(state.qf1_panel_reply_for_candidate(chain, original, panel_cert.hash(), &rejected).is_none());
        if native_court_expiry() == Some(CourtExpiry::Clear) {
            let request_key = &selected[0].verification_key;
            let request_marker = material_request_message(&draw, actor_id(request_key), 0);
            let signature = ml_dsa_87::sign(&selected[0].signing_key, &request_marker, MATERIAL_REQUEST_DOMAIN, [100; 32]).unwrap();
            let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
            let txs = stable_panel::evidence_transactions(
                node,
                [encode_panel_replies(&replies), encode_material_request(request_key, 0, &signature), reference.encode().to_vec()],
            );
            let mut miner = new_miner_data();
            miner.extra_data = marker.to_vec();
            let mixed = stable_panel::heartbeat_with_transactions(node, miner, txs).to_immutable();
            assert!(state.qf1_panel_reply_for_candidate(chain, original, panel_cert.hash(), &mixed).is_some());
            assert_conflicting_tb1_candidate(node, mixed).await;
            peer_log!("TB1 native rejected PANEL approval mixed with material request");
        }
        let template = approval_template(node, &replies);
        assert_eq!(read_marker(&template), Some(marker));
        let approval = node.take(template, "PANEL replay approval").await;
        await_certificate_fixture_checkpoint(node, &approval.header).await;
        assert_eq!(node.chain.tip_state().1.qf1_original_verification(original), Some(Qf1OriginalVerification::ReplayApproved));

        if replay.is_some() {
            let (_, admitted) = node.chain.tip_state();
            if let Some(model) = observer_model {
                let api = node.api().as_ref();
                let audit =
                    inputs.audit_live_original(api, &admitted, original, node.config.params.max_block_mass as usize, model).unwrap();
                assert!(matches!(audit, misaka_palw_remote::tb1_exposure::exec_input::PublicOriginalAudit::Matches));
                let (_, branch) =
                    inputs.live_original_branch(api, &admitted, original, node.config.params.max_block_mass as usize).unwrap();
                assert!(branch.public_trace_geometry_case(api, &admitted, original, model).unwrap().is_none());
            }
            let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(approval.hash()).unwrap();
            let reverted = revert_delta_v2(&admitted, &journal, &node.bundle.state).unwrap();
            assert_eq!(reverted.state_root(), state.state_root());
            assert_eq!(reverted.qf1_original_verification(original), Some(Qf1OriginalVerification::AwaitingReplay));
            assert!(admitted.bond_budget().unwrap().claim_row(&slot.reservation_key()).is_none());
            if native_court_expiry() == Some(CourtExpiry::Clear) {
                accept_court_deadline(node, original, Qf1CourtOutcome::ReplayVerified, None).await;
                if let Some((subject, work)) = fow1_subject {
                    let (_, state) = node.chain.tip_state();
                    let now = state.last_point().unwrap().daa_score;
                    assert!(node.bundle.state.rfc0018_v1().is_some_and(|mirror| mirror.gate_c_at(now)));
                    assert!(!subject.is_security_certified(&state, &node.bundle.state, now));
                    assert_no_fow1_credit(&state, work);
                    assert!(subject.certified_payment(&state, &node.bundle.state, now).is_none());
                    peer_log!(
                        "FOW1 Original {original} work {work}: Pending, replay approval and elapsed Court deadline gave no uncertified credit"
                    );
                }
                if let Some((subject, work)) = fow1_subject {
                    assert_eq!(admitted.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
                    assert_no_fow1_credit(&admitted, work);
                    assert!(subject.certified_payment(&admitted, &node.bundle.state, approval.header.daa_score).is_none());
                }
            }
            peer_log!("TB1 native replay original={} approval={}", original, approval.hash());
            return;
        }
        if std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_SUPPLY").is_some() {
            use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::public_end_material_request;
            assert_eq!(draw.selected.len(), 1, "the public Court fixture uses one G14 replay seat");
            let api = node.api().as_ref();
            let (tip, approved_state) = node.chain.tip_state();
            let (claims, next) = api.palw_qf1_live_original_page(tip, None).unwrap();
            assert!(next.is_none());
            let [(discovered, _)] = claims.as_slice() else { panic!("expected one live Original") };
            assert_eq!(approved_state.qf1_panel_approval_block(*discovered), Some(approval.hash()));
            let limit = node.config.params.max_block_mass as usize;
            let model = observer_model.unwrap();
            assert_eq!(
                inputs.replay_live_original(api, &state, *discovered, limit, model).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            let original = *discovered;
            if std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_GEOMETRY").is_some() {
                use misaka_palw_remote::tb1_exposure::exec_input::PublicOriginalAudit;
                let audit = inputs.audit_live_original(api, &approved_state, original, limit, model).unwrap();
                let PublicOriginalAudit::TraceGeometry { filing: filings } = audit else { panic!("unlocalized trace geometry") };
                let pool = stable_panel::panel_mempool(node);
                let txs = stable_panel::evidence_transactions(node, filings);
                let evidence = txs[0].id();
                let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
                let marker = read_marker(&template).expect("public geometry filing must create a Court commitment");
                let candidate = template.clone().to_immutable();
                let public_case = Qf1TerminalCarrier::from_block(&candidate).unwrap().relation;
                assert_eq!(public_case, Qf1TerminalRelation::TraceGeometry);
                let mut wrong_marker = marker;
                wrong_marker[0] ^= 1;
                let (source, _) = approved_state.qf1_original_receipt(original).unwrap();
                let reference = Moe2AwardSource::from_transactions(candidate.transactions.iter()).unwrap();
                let api = node.api().as_ref();
                let source = api.get_block(source).unwrap();
                let close = api.get_block(reference.reference.close).unwrap();
                let params = node.config.params.clone();
                let check = |block: &Block| {
                    kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling::prepare_certified(
                        &params,
                        chain,
                        &approved_state,
                        reference,
                        &close,
                        &source,
                        block,
                    )
                };
                assert!(check(&candidate).is_ok());
                let mut wrong_miner = new_miner_data();
                wrong_miner.extra_data = wrong_marker.to_vec();
                let carriers = candidate.transactions.iter().skip(1).cloned().collect();
                let wrong = stable_panel::heartbeat_with_transactions(node, wrong_miner, carriers).to_immutable();
                assert!(check(&wrong).is_err());
                let case = node.take(template, "public trace geometry case after replay approval").await;
                pool.handle_new_block_transactions(node.api().as_ref(), case.header.daa_score, &case.transactions).unwrap();
                let (_, pending) = node.chain.tip_state();
                assert_eq!(pending.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
                assert!(pending.qf1_terminal_blocks_award(original));
                let api = node.api().as_ref();
                let (_, branch) = inputs.live_original_branch(api, &pending, original, limit).unwrap();
                let verdict = branch.public_terminal_verdict_request(api, &pending, original, case.hash()).unwrap();
                let txs = stable_panel::evidence_transactions(node, [verdict]);
                let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
                let decision = node.take(template, "Court adjudicates publicly located trace geometry violation").await;
                let (_, decided) = node.chain.tip_state();
                assert_eq!(decided.qf1_court_outcome(original), Some(Qf1CourtOutcome::Refuted));
                if node.config.params.private_qf1_filing_source() {
                    let receipt = decided.qf1_first_refutation(original).unwrap();
                    assert_eq!((receipt.case, receipt.decision, receipt.filing.transaction), (case.hash(), decision.hash(), evidence));
                }
                peer_log!("public trace geometry refuted Original {} at {} before any material requests", original, decision.hash());
                return;
            }
            let (claimed, actual) = inputs.replay_live_original(api, &approved_state, original, limit, model).unwrap();
            assert_eq!(claimed.roots[0], actual.roots[0]);
            assert_ne!(claimed.roots[3], actual.roots[3]);
            peer_log!("public verifier discovered and replayed approved Original {} on the selected history", original);
            let funding = if std::env::var_os("MISAKA_PRIVATE_QF1_PROCESS_PAIR").is_some() {
                let payment = material_process::fund_roles(node);
                let id = payment.id();
                let template = stable_panel::heartbeat_with_transactions(node, new_miner_data(), vec![payment]);
                let block = node.take(template, "fund public material requester").await;
                await_certificate_fixture_checkpoint(node, &block.header).await;
                Some(id)
            } else {
                None
            };
            let tip = node.api().get_sink();
            let record = PublicEndRecord::End;
            let key = record.request_key(original);
            let (claims, _) = node.api().palw_qf1_live_original_page(tip, None).unwrap();
            assert_eq!(claims.as_slice(), &[(original, original_block)]);
            let chunk_record = PublicEndRecord::LastChunk;
            let chunk_key = chunk_record.request_key(original);
            let chunk_packets = public_end_material_request(node.api().as_ref(), tip, original, chunk_record).unwrap().unwrap();
            let pool = stable_panel::panel_mempool(node);
            let txs = stable_panel::evidence_transactions(node, chunk_packets);
            let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
            let chunk_request = node.take(template, "public final Readout chunk request").await;
            pool.handle_new_block_transactions(node.api().as_ref(), chunk_request.header.daa_score, &chunk_request.transactions)
                .unwrap();
            let retained = [chunk.as_slice(), chunk_path.as_flattened(), end.as_slice(), end_path.as_flattened()].concat();
            let (reply, reference) = misaka_palw_remote::tb1_exposure::exec_input::material_request::end_material_reply(
                node.api().as_ref(),
                chunk_request.hash(),
                original,
                chunk_key,
                || Ok(&retained),
            )
            .unwrap()
            .unwrap();
            let txs = stable_panel::evidence_transactions(node, [reply, reference.encode().to_vec()]);
            let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
            let supplied = node.take(template, "third party supplies public final Readout chunk").await;
            pool.handle_new_block_transactions(node.api().as_ref(), supplied.header.daa_score, &supplied.transactions).unwrap();
            let (tip, before) = node.chain.tip_state();
            assert_eq!(tip, supplied.hash());
            assert_eq!(before.qf1_answered_trace_opening(original, &supplied, 2), Some((chunk.as_slice(), chunk_path.as_flattened())));
            assert!(!before.qf1_terminal_blocks_award(original));
            assert_eq!(before.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
            assert!(public_end_material_request(node.api().as_ref(), tip, original, chunk_record).unwrap().is_none());
            let packets = public_end_material_request(node.api().as_ref(), tip, claims[0].0, record).unwrap().unwrap();
            let mut invalid = packets.clone();
            *invalid[0].last_mut().unwrap() ^= 1;
            let txs = stable_panel::evidence_transactions(node, invalid);
            assert!(read_marker(&stable_panel::heartbeat_with_transactions(node, new_miner_data(), txs)).is_none());
            let mut resident_answer = None;
            let template = if let Some(id) = funding {
                use kaspa_consensus_core::tx::TransactionOutpoint;
                let assignment =
                    material_process::Assignment { points: [0, 1].map(|index| TransactionOutpoint::new(id, index)), disclosure: None };
                let block = if std::env::var_os("MISAKA_PRIVATE_QF1_PROCESS_ANSWER").is_some() {
                    let responder = material_process::Assignment {
                        points: [2, 3].map(|index| TransactionOutpoint::new(id, index)),
                        disclosure: Some((original, &retained, false)),
                    };
                    let [request, answer] = material_process::deliver(node, key, [assignment, responder]).await;
                    resident_answer = Some(answer);
                    request
                } else {
                    let [request] = material_process::deliver(node, key, [assignment]).await;
                    request
                };
                let txs = material_process::verified_pair(node, &block, material_process::REQUEST_PAYER);
                assert_eq!([&txs[0].payload, &txs[1].payload], [&packets[0], &packets[1]]);
                node.chain.ctx.simulated_time = node.chain.ctx.simulated_time.max(block.header.timestamp);
                stable_panel::arm(node);
                block
            } else {
                let txs = stable_panel::evidence_transactions(node, packets.clone());
                stable_panel::heartbeat_from_pool(node, &pool, txs)
            };
            assert!(read_marker(&template).is_some());
            let opened = node.take(template, "shared public End request without a seat").await;
            let (_, pending) = node.chain.tip_state();
            assert!(pending.qf1_pending_material_case(original, key).unwrap().is_some());
            let (_, deadline) = pending.qf1_original_receipt(original).unwrap();
            assert!(pending.qf1_pending_material_case_at(original, key, deadline - 1).unwrap().is_some());
            assert!(pending.qf1_pending_material_case_at(original, key, deadline).unwrap().is_none());
            assert!(pending.qf1_terminal_blocks_award(original));
            assert_eq!(pending.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
            let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(opened.hash()).unwrap();
            assert_eq!(revert_delta_v2(&pending, &delta, &node.bundle.state).unwrap().state_root(), before.state_root());
            assert!(public_end_material_request(node.api().as_ref(), opened.hash(), original, record).unwrap().is_none());
            let retry = stable_panel::evidence_transactions(node, packets);
            assert!(read_marker(&stable_panel::heartbeat_with_transactions(node, new_miner_data(), retry)).is_none());
            assert!(pending.qf1_public_answer_request(original, record).is_none());
            if let Some(answer) = resident_answer {
                let txs = material_process::verified_pair(node, &answer, material_process::ANSWER_PAYER);
                let expected = kaspa_consensus_core::palw_tb1::panel_material::encode_material_reply(key, &end, &end_path).unwrap();
                assert_eq!(txs[0].payload, expected);
                node.chain.ctx.simulated_time = node.chain.ctx.simulated_time.max(answer.header.timestamp);
                stable_panel::arm(node);
                let answered = node.take(answer, "resident provider answers public End request").await;
                let (_, supplied_state) = node.chain.tip_state();
                assert_eq!(
                    supplied_state.qf1_answered_trace_opening(original, &answered, 1),
                    Some((end.as_slice(), end_path.as_flattened()))
                );
                assert_eq!(supplied_state.qf1_public_answer_request(original, record), Some(opened.hash()));
                assert!(supplied_state.qf1_public_answer_opening(original, &answered, chunk_record).is_none());
                await_certificate_fixture_checkpoint(node, &answered.header).await;
                let idle_pool = stable_panel::panel_mempool(node);
                let idle = stable_panel::heartbeat_from_pool(node, &idle_pool, vec![]);
                let late = node.take(idle, "late verifier joins after published answers").await;
                await_certificate_fixture_checkpoint(node, &late.header).await;
                let (_, late_state) = node.chain.tip_state();
                let api = node.api().as_ref();
                let branch = inputs
                    .derive_native_at_parent(api, &late_state, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                    .unwrap();
                assert_eq!(
                    branch.public_end_refutation_from_requests(api, &late_state, original, 1).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                assert_eq!(
                    branch.public_end_refutation_from_history(api, &late_state, original, 2).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                let filings = branch.public_end_refutation_from_requests(api, &late_state, original, 2).unwrap();
                let txs = stable_panel::evidence_transactions(node, filings);
                let evidence_id = txs[0].id();
                let evidence_input = txs[0].inputs[0].previous_outpoint;
                let destination =
                    kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&txs[0].outputs[0].script_public_key).unwrap();
                if node.config.params.private_qf1_filing_source() {
                    use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1FilingSource;
                    let entry = node.api().get_virtual_utxo_entry(evidence_input).unwrap();
                    let source =
                        |tx: &kaspa_consensus_core::tx::Transaction| Qf1FilingSource::from_transaction(tx, |_| Some(entry.clone()));
                    assert_eq!(source(&txs[0]).funding, Some((evidence_input, destination)));
                    let mut wrong = txs[0].clone();
                    wrong.inputs[0].signature_script[12] ^= 1;
                    assert!(source(&wrong).funding.is_none());
                    let mut wrong = txs[0].clone();
                    wrong.outputs[0].value = entry.amount;
                    assert!(source(&wrong).funding.is_none());
                    let mut wrong = txs[0].clone();
                    wrong.payload.push(0);
                    wrong.finalize();
                    assert!(source(&wrong).funding.is_none());
                    assert!(Qf1FilingSource::from_transaction(&txs[0], |_| None).funding.is_none());
                }
                let pool = stable_panel::panel_mempool(node);
                let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
                assert!(read_marker(&template).is_some());
                let case = node.take(template, "file refutation from the two public answers").await;
                pool.handle_new_block_transactions(node.api().as_ref(), case.header.daa_score, &case.transactions).unwrap();
                let (_, pending) = node.chain.tip_state();
                assert!(pending.qf1_terminal_blocks_award(original));
                assert_eq!(pending.qf1_court_outcome(original), Some(Qf1CourtOutcome::Pending));
                let api = node.api().as_ref();
                let branch = inputs
                    .derive_native_at_parent(api, &pending, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                    .unwrap();
                let request = branch.public_terminal_verdict_request(api, &pending, original, case.hash()).unwrap();
                let txs = stable_panel::evidence_transactions(node, [request]);
                let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
                let verdict_marker = read_marker(&template).unwrap();
                let decision = node.take(template, "rule on public End material from resident provider").await;
                let (_, decided) = node.chain.tip_state();
                assert_eq!(decided.qf1_court_outcome(original), Some(Qf1CourtOutcome::Refuted));
                assert!(pending.qf1_first_refutation(original).is_none());
                if node.config.params.private_qf1_filing_source() {
                    let receipt = decided.qf1_first_refutation(original).unwrap();
                    assert_eq!(
                        (receipt.case, receipt.decision, receipt.verdict_marker),
                        (case.hash(), decision.hash(), verdict_marker)
                    );
                    assert_eq!(
                        (receipt.filing.transaction, receipt.filing.funding),
                        (evidence_id, Some((evidence_input, destination)))
                    );
                    use misaka_palw_remote::tb1_exposure::exec_input::panel_cut::refuted_panel_approval;
                    let api = node.api().as_ref();
                    for signer in &draw.selected {
                        let (signed, adverse) = refuted_panel_approval(api, &decided, original, *signer).unwrap().unwrap();
                        assert_eq!((signed.original(), signed.accepting_block(), adverse), (original, approval.hash(), receipt));
                    }
                    assert!(refuted_panel_approval(api, &decided, original, actor_id(&outsider.verification_key)).unwrap().is_none());
                    let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(decision.hash()).unwrap();
                    let reverted = revert_delta_v2(&decided, &delta, &node.bundle.state).unwrap();
                    assert_eq!(reverted.state_root(), pending.state_root());
                    assert!(reverted.qf1_first_refutation(original).is_none());
                    let dir = kaspa_database::utils::get_kaspa_tempdir();
                    let path = dir.path().join("filing-source");
                    node.api().checkpoint_database(&path);
                    let cold = stable_panel::reopen_checkpoint(&node.config, &path);
                    let (tip, restored) = cold.virtual_processor().palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
                    assert_eq!((tip, restored.state_root()), (decision.hash(), decided.state_root()));
                    assert_eq!(restored.qf1_first_refutation(original), Some(receipt));
                    let cold_api = cold.consensus_clone();
                    assert_eq!(
                        refuted_panel_approval(cold_api.as_ref(), &pending, original, draw.selected[0]).unwrap_err().kind(),
                        std::io::ErrorKind::WouldBlock
                    );
                    for signer in &draw.selected {
                        let (signed, adverse) =
                            refuted_panel_approval(cold_api.as_ref(), &restored, original, *signer).unwrap().unwrap();
                        assert_eq!((signed.original(), signed.accepting_block(), adverse), (original, approval.hash(), receipt));
                    }
                    for actor in
                        actors.iter().map(|key| actor_id(&key.verification_key)).filter(|actor| !draw.selected.contains(actor))
                    {
                        assert!(refuted_panel_approval(cold_api.as_ref(), &restored, original, actor).unwrap().is_none());
                    }
                } else {
                    assert!(decided.qf1_first_refutation(original).is_none());
                }
                peer_log!("QF1 Court refuted Original from resident material delivery: {}", decision.hash());
                return;
            }
            accept_court_deadline(node, original, Qf1CourtOutcome::Unverified, None).await;
            return;
        }
        if std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_REFUTATION").is_some() {
            assert!(end_case && replay.is_none());
            use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
            let unsupported = node.api().palw_qf1_public_end_original(node.api().get_sink(), original, PublicEndRecord::End);
            assert_eq!(unsupported.unwrap_err().kind(), std::io::ErrorKind::Unsupported);
            let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
            let ignored =
                stable_panel::evidence_transactions(node, [PublicEndRecord::End.encode(original, 0), reference.encode().to_vec()]);
            assert!(read_marker(&stable_panel::heartbeat_with_transactions(node, new_miner_data(), ignored)).is_none());
            let (tip, before) = node.chain.tip_state();
            let (claims, next) = node.api().palw_qf1_live_original_page(tip, None).unwrap();
            assert!(next.is_none());
            let [(observed_claim, observed_block)] = claims.as_slice() else { panic!("expected one live QF1 Original") };
            assert_eq!((*observed_claim, *observed_block), (original, original_block));
            assert!(node.api().palw_qf1_live_original_page(original_block, None).is_err());
            assert_eq!(before.qf1_original_verification(original), Some(Qf1OriginalVerification::ReplayApproved));
            assert!(!before.qf1_panel_mismatch_pending(original, relation));
            let wire = [chunk.as_slice(), chunk_path.as_flattened(), end.as_slice(), end_path.as_flattened()].concat();
            let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
            let transactions = |node: &mut Rig, disclosure: &[u8]| {
                let payload = Qf1TerminalCarrier { relation, original_block, disclosure }.encode().unwrap();
                stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()])
            };
            // This Original lies about End. Its authenticated Stop record agrees with the EOS token.
            let stop_wire = [token.as_slice(), &stop, early_path.as_flattened(), stop_path.as_flattened()].concat();
            let stop_payload =
                Qf1TerminalCarrier { relation: Qf1TerminalRelation::Stop, original_block, disclosure: &stop_wire }.encode().unwrap();
            let benign = stable_panel::evidence_transactions(node, [stop_payload, reference.encode().to_vec()]);
            let no_hold = stable_panel::heartbeat_with_transactions(node, new_miner_data(), benign);
            assert!(read_marker(&no_hold).is_none());
            let mut wrong = wire.clone();
            wrong[0] ^= 1;
            let invalid = transactions(node, &wrong);
            let rejected = stable_panel::heartbeat_with_transactions(node, new_miner_data(), invalid);
            assert!(read_marker(&rejected).is_none());
            let pool = stable_panel::panel_mempool(node);
            let api = node.api().as_ref();
            let branch = inputs
                .derive_native_at_parent(api, &before, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                .unwrap();
            assert!(branch.public_terminal_refutation(api, &before, original, relation, &wrong).is_err());
            assert!(branch.public_terminal_refutation(api, &before, original, Qf1TerminalRelation::Stop, &stop_wire).is_err());
            let filings = branch.public_terminal_refutation(api, &before, *observed_claim, relation, &wire).unwrap();
            let txs = stable_panel::evidence_transactions(node, filings);
            let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
            let marker: [u8; 64] = Sha3_512::new()
                .chain_update(b"MISAKA/private/QF1/court/readout-end/v1")
                .chain_update(chain)
                .chain_update(original_block.as_bytes())
                .chain_update(original.as_bytes())
                .chain_update(&wire)
                .finalize()
                .into();
            assert_eq!(read_marker(&template), Some(marker));
            let case = node.take(template, "public contradictory End opening").await;
            pool.handle_new_block_transactions(node.api().as_ref(), case.header.daa_score, &case.transactions).unwrap();
            await_certificate_fixture_checkpoint(node, &case.header).await;
            let verdict: [u8; 64] = Sha3_512::new()
                .chain_update(b"MISAKA/private/QF1/court/readout-end/verdict/v1")
                .chain_update(case.hash().as_bytes())
                .chain_update(marker)
                .chain_update([1])
                .finalize()
                .into();
            let (_, pending) = node.chain.tip_state();
            assert!(pending.qf1_terminal_verdict_pending(&verdict, case.header.daa_score));
            assert!(pending.qf1_terminal_blocks_award(original));
            let api = node.api().as_ref();
            let branch = inputs
                .derive_native_at_parent(api, &pending, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                .unwrap();
            let request = branch.public_terminal_verdict_request(api, &pending, original, case.hash()).unwrap();
            let txs = stable_panel::evidence_transactions(node, [request.clone()]);
            let template = stable_panel::heartbeat_from_pool(node, &pool, txs);
            assert_eq!(read_marker(&template), Some(verdict));
            let decision = node.take(template, "public End verdict after false Panel approval").await;
            let (_, decided) = node.chain.tip_state();
            assert_eq!(decided.qf1_court_outcome(original), Some(Qf1CourtOutcome::Refuted));
            let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(decision.hash()).unwrap();
            assert_eq!(revert_delta_v2(&decided, &delta, &node.bundle.state).unwrap().state_root(), pending.state_root());
            let retry = stable_panel::evidence_transactions(node, [request]);
            let stale = stable_panel::heartbeat_with_transactions(node, new_miner_data(), retry);
            assert!(read_marker(&stale).is_none());
            peer_log!("QF1 public End refutation via mempool without selected seat notice, verdict={}", decision.hash());
            return;
        }
        // The contradictory Original in the dispute fixture was signed
        // without replay. The Stop case below still has to block it.
        let request_key = &selected[0].verification_key;
        let actor = actor_id(request_key);
        let (index, record, path) =
            if end_case { (trace_count - 2, chunk.as_slice(), &chunk_path) } else { (stop_index, stop.as_slice(), &stop_path) };
        let marker = material_request_message(&draw, actor, index);
        let signature = ml_dsa_87::sign(&selected[0].signing_key, &marker, MATERIAL_REQUEST_DOMAIN, [100; 32]).unwrap();
        let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
        let material_template = |node: &mut Rig, payload: Vec<u8>| {
            let txs = stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()]);
            stable_panel::heartbeat_with_transactions(node, new_miner_data(), txs)
        };
        let payload = encode_material_request(request_key, index, &signature);
        use misaka_palw_remote::tb1_exposure::exec_input::end_case::{
            EndOpening, end_material_request, end_material_request_for_draw,
        };
        let pool = end_case.then(|| stable_panel::panel_mempool(node));
        let request_for = |node: &Rig, opening, key: &ml_dsa_87::MLDSA87KeyPair, entropy| {
            let api = node.api().as_ref();
            let tip = api.get_sink();
            let page = api.palw_qf1_material_duties(tip, actor_id(&key.verification_key), None, 1).unwrap();
            assert!(page.next_after.is_none());
            page.draws.first().map(|duty| end_material_request_for_draw(api, tip, duty, opening, key, entropy).unwrap())
        };
        let mut holder_funding = None;
        let template = if end_case {
            let api = node.api().as_ref();
            assert!(api.palw_qf1_material_duties(api.get_sink(), actor, Some(original), 1).unwrap().draws.is_empty());
            assert!(api.palw_qf1_material_duties(api.get_sink(), actor, None, 0).is_err());
            assert!(api.palw_qf1_material_duties(api.get_sink(), actor, None, 65).is_err());
            assert_eq!(
                end_material_request_for_draw(api, api.get_sink(), &draw, EndOpening::End, outsider, [101; 32]).unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
            assert!(request_for(node, EndOpening::LastReadoutChunk, outsider, [100; 32]).is_none());
            let (request, discovered) = request_for(node, EndOpening::LastReadoutChunk, selected[0], [100; 32]).unwrap();
            assert_eq!((&request, discovered), (&payload, reference));
            if std::env::var_os("MISAKA_PRIVATE_QF1_SPLIT_REQUEST").is_some() {
                let manager = pool.as_ref().unwrap();
                let split = stable_panel::evidence_transactions(node, [request.clone(), discovered.encode().to_vec()]);
                use misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_change;
                let points = [split[0].inputs[0].previous_outpoint, split[1].inputs[0].previous_outpoint];
                let reference_packet = discovered.encode();
                let change_for = |node: &Rig, signed: &[u8]| {
                    let api = node.api().as_ref();
                    material_pair_change(api, api.get_sink(), draw.original_block, points, [signed, &reference_packet]).unwrap()
                };
                assert!(change_for(node, &request).is_none());
                for tx in split {
                    let input = tx.inputs[0].previous_outpoint;
                    let coin = node.api().get_virtual_utxo_entry(input).unwrap();
                    let change = kaspa_consensus_core::tx::TransactionOutpoint::new(tx.id(), 0);
                    let mut transactions = vec![tx];
                    if input == points[0] && std::env::var_os("MISAKA_PRIVATE_QF1_PROCESS_PAIR").is_some() {
                        let payment = material_process::fund_roles(node);
                        holder_funding = Some(payment.id());
                        transactions.push(payment);
                    }
                    let template = stable_panel::heartbeat_from_pool(node, manager, transactions);
                    assert_eq!(read_marker(&template), None);
                    let single = node.take(template, "separately mined PANEL carrier").await;
                    manager.handle_new_block_transactions(node.api().as_ref(), single.header.daa_score, &single.transactions).unwrap();
                    await_certificate_fixture_checkpoint(node, &single.header).await;
                    assert!(node.api().get_virtual_utxo_entry(input).is_none());
                    let remaining = node.api().get_virtual_utxo_entry(change).unwrap();
                    assert_eq!(coin.amount - remaining.amount, 2_000_000);
                    assert_eq!(coin.script_public_key, remaining.script_public_key);
                    if input == points[0] {
                        assert!(change_for(node, &request).is_none());
                    }
                    let (_, live) = node.chain.tip_state();
                    assert!(!live.qf1_material_request_exists(original, actor));
                    assert!(!live.qf1_panel_material_pending(original));
                }
                let (retry, current) = request_for(node, EndOpening::LastReadoutChunk, selected[0], [102; 32]).unwrap();
                assert_ne!(request, retry);
                assert_eq!(current, discovered);
                assert!(change_for(node, &retry).is_none());
                let [first, second] = change_for(node, &request).expect("selected carriers have both live change outputs");
                let txs = vec![
                    stable_panel::evidence_change_spend(node, first, retry),
                    stable_panel::evidence_change_spend(node, second, current.encode().to_vec()),
                ];
                peer_log!("QF1 split request and reference each paid; selected seat retry uses live fee inputs");
                material_retry_block(node, manager, txs, original, selected[0], Some((EndOpening::LastReadoutChunk, 102)), None).await
            } else {
                let txs = stable_panel::evidence_transactions(node, [request, discovered.encode().to_vec()]);
                stable_panel::heartbeat_from_pool(node, pool.as_ref().unwrap(), txs)
            }
        } else {
            material_template(node, payload)
        };
        assert_eq!(read_marker(&template), Some(marker));
        let request = node.take(template, "selected PANEL request for a trace opening").await;
        if let Some(manager) = &pool {
            manager.handle_new_block_transactions(node.api().as_ref(), request.header.daa_score, &request.transactions).unwrap();
        }
        await_certificate_fixture_checkpoint(node, &request.header).await;
        let (_, missing) = node.chain.tip_state();
        if end_case {
            assert_eq!(
                node.api().palw_qf1_material_duty(approval.hash(), close.hash(), slot.slot, actor).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            assert_eq!(
                node.api().palw_qf1_material_duties(approval.hash(), actor, None, 1).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            let (_, delta) = node.vp().palw_state_v2_store.read().delta_of(request.hash()).unwrap();
            let previous = revert_delta_v2(&missing, &delta, &node.bundle.state).unwrap();
            assert_eq!(previous.qf1_material_duty_for_slot(close.hash(), slot.slot, actor).unwrap(), Some(draw.clone()));
            assert!(missing.qf1_material_duty_for_slot(close.hash(), slot.slot, actor).unwrap().is_none());
            // A submitted material request does not remove the Original from G14/Final discovery.
            let (claim, intake) = missing.qf1_original_for_slot(close.hash(), slot.slot).unwrap().unwrap();
            assert_eq!((claim, intake.original_block, intake.deadline), (draw.original, draw.original_block, draw.deadline));
            assert!(missing.qf1_original_for_slot(close.hash(), u64::MAX).unwrap().is_none());
        }
        assert!(missing.qf1_panel_material_pending(original));
        assert!(missing.qf1_terminal_blocks_award(original));
        if native_court_expiry() == Some(CourtExpiry::Material) {
            accept_court_deadline(node, original, Qf1CourtOutcome::Unverified, None).await;
            return;
        }
        let mut expired = kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2::from_state(&missing);
        expired.last_point.as_mut().unwrap().daa_score = draw.deadline;
        let expired = expired.into_state(&node.bundle.state, None).unwrap();
        if end_case {
            let other = actor_id(&selected[1].verification_key);
            assert!(missing.qf1_material_duty_for_slot(close.hash(), slot.slot, other).unwrap().is_some());
            assert!(expired.qf1_material_duty_for_slot(close.hash(), slot.slot, other).unwrap().is_none());
            assert!(expired.qf1_pending_material_case(original, actor).unwrap().is_none());
        }
        assert_eq!(expired.qf1_original_verification(original), Some(Qf1OriginalVerification::Unverified));

        let mut wrong_record = record.to_vec();
        wrong_record[0] ^= 1;
        let reply = encode_material_reply(actor, &wrong_record, path).unwrap();
        let wrong = material_template(node, reply);
        assert!(read_marker(&wrong).is_none());
        let wrong = wrong.to_immutable();
        assert!(missing.qf1_material_reply_for_candidate(original, request.hash(), &wrong).is_none());
        let reply = encode_material_reply(actor, record, path).unwrap();
        let marker = material_reply_marker(original, request.hash(), &reply);
        use misaka_palw_remote::tb1_exposure::exec_input::material_request::end_material_reply;
        let retained = [chunk.as_slice(), chunk_path.as_flattened(), end.as_slice(), end_path.as_flattened()].concat();
        let source_template = |node: &mut Rig, actor, expected: Vec<u8>| {
            let api = node.api().as_ref();
            let (packet, binding) = end_material_reply(api, api.get_sink(), original, actor, || Ok(&retained)).unwrap().unwrap();
            assert_eq!((&packet, binding), (&expected, reference));
            let txs = stable_panel::evidence_transactions(node, [packet, binding.encode().to_vec()]);
            stable_panel::heartbeat_from_pool(node, pool.as_ref().unwrap(), txs)
        };
        let template = if end_case {
            let api = node.api().as_ref();
            let mut corrupted = retained.clone();
            corrupted[0] ^= 1;
            assert_eq!(
                end_material_reply(api, api.get_sink(), original, actor, || Ok(&corrupted)).unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
            assert!(
                end_material_reply(api, api.get_sink(), original, actor_id(&selected[1].verification_key), || Ok(&retained))
                    .unwrap()
                    .is_none()
            );
            source_template(node, actor, reply)
        } else {
            material_template(node, reply)
        };
        assert_eq!(read_marker(&template), Some(marker));
        {
            // Isolate body removal from the live dispute and its other archive owners.
            let checkpoint = kaspa_database::utils::get_kaspa_tempdir();
            let path = checkpoint.path().join("pending-panel-material");
            node.api().checkpoint_database(&path);
            let cold = stable_panel::reopen_checkpoint(&node.config, &path);
            let vp = cold.virtual_processor();
            let mut prune = rocksdb::WriteBatch::default();
            vp.block_transactions_store.delete_batch(&mut prune, original_block).unwrap();
            vp.db.write(prune).unwrap();
            assert!(cold.get_block(original_block).is_err());
            let (tip, reopened) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
            assert_eq!((tip, reopened.state_root()), (request.hash(), missing.state_root()));
            if end_case {
                assert!(end_material_reply(cold.as_ref(), tip, original, actor, || Ok(&retained)).unwrap().is_some());
                let first = actor_id(&selected[0].verification_key);
                let second = actor_id(&selected[1].verification_key);
                assert!(cold.palw_qf1_material_duty(tip, close.hash(), slot.slot, first).unwrap().is_none());
                assert_eq!(cold.palw_qf1_material_duty(tip, close.hash(), slot.slot, second).unwrap().unwrap().original, original);
                assert_eq!(
                    end_material_request(cold.as_ref(), close.hash(), slot.slot, EndOpening::End, selected[1], [101; 32])
                        .unwrap_err()
                        .kind(),
                    std::io::ErrorKind::WouldBlock
                );
            }
            assert!(reopened.qf1_terminal_blocks_award(original));
            let candidate = template.clone().to_immutable();
            assert_eq!(reopened.qf1_material_reply_marker(original, tip, &candidate), Some(marker));
            assert!(reopened.qf1_material_reply_for_candidate(original, tip, &candidate).is_some());
            assert!(reopened.qf1_material_reply_for_candidate(original, tip, &wrong).is_none());
            if end_case {
                let mut prune = rocksdb::WriteBatch::default();
                vp.block_transactions_store.delete_batch(&mut prune, request.hash()).unwrap();
                vp.db.write(prune).unwrap();
                assert!(cold.palw_qf1_pending_material_case(tip, original, actor).unwrap().is_some());
                assert_eq!(
                    end_material_reply(cold.as_ref(), tip, original, actor, || Ok(&retained)).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                cold.palw_qf1_import_original(tip, original, node.api().get_block(original_block).unwrap()).unwrap();
                let (packet, binding) = end_material_reply(cold.as_ref(), tip, original, actor, || Ok(&retained)).unwrap().unwrap();
                assert_eq!(binding, reference);
                assert_eq!(material_reply_marker(original, request.hash(), &packet), marker);
                assert!(cold.get_block(request.hash()).is_err() && cold.get_block(original_block).is_err());
                // Restore only the authenticated Original body in this isolated checkpoint.
                let mut restore = rocksdb::WriteBatch::default();
                vp.block_transactions_store
                    .insert_batch(&mut restore, original_block, node.api().get_block(original_block).unwrap().transactions.clone())
                    .unwrap();
                vp.db.write(restore).unwrap();
                assert!(cold.get_block(request.hash()).is_err());
                let (packet, recovered) = end_material_reply(cold.as_ref(), tip, original, actor, || Ok(&retained)).unwrap().unwrap();
                assert_eq!(recovered, reference);
                assert_eq!(material_reply_marker(original, request.hash(), &packet), marker);
                // An unreadable request must stop the reply even when the Original is available.
                let prefix: Vec<u8> = kaspa_database::registry::DatabaseStorePrefixes::BlockTransactions.into();
                let key = kaspa_database::prelude::DbKey::new(&prefix, request.hash());
                vp.db.put(&key, [0xff]).unwrap();
                let error = end_material_reply(cold.as_ref(), tip, original, actor, || Ok(&retained)).unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::Other);
            }
        }
        let answered = node.take(template, "authenticated trace opening answers the material request").await;
        if let Some(manager) = &pool {
            manager.handle_new_block_transactions(node.api().as_ref(), answered.header.daa_score, &answered.transactions).unwrap();
            assert!(end_material_reply(node.api().as_ref(), answered.hash(), original, actor, || Ok(&retained)).unwrap().is_none());
        }
        await_certificate_fixture_checkpoint(node, &answered.header).await;
        let (_, answered_state) = node.chain.tip_state();
        assert!(!answered_state.qf1_panel_material_pending(original));
        assert!(!answered_state.qf1_terminal_blocks_award(original));
        let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(answered.hash()).unwrap();
        let reverted = revert_delta_v2(&answered_state, &journal, &node.bundle.state).unwrap();
        assert_eq!(reverted.state_root(), missing.state_root());
        assert!(reverted.qf1_panel_material_pending(original));

        let split_answer = std::env::var_os("MISAKA_PRIVATE_QF1_SPLIT_ANSWER").is_some();
        let reply_only = std::env::var("MISAKA_PRIVATE_QF1_SPLIT_ANSWER").as_deref() == Ok("reply-only");
        let mut reply_tip = answered.hash();
        if end_case {
            let other = selected[1];
            let actor = actor_id(&other.verification_key);
            let index = trace_count - 1;
            let marker = material_request_message(&draw, actor, index);
            let signature = ml_dsa_87::sign(&other.signing_key, &marker, MATERIAL_REQUEST_DOMAIN, [0; 32]).unwrap();
            assert!(request_for(node, EndOpening::End, selected[0], [0; 32]).is_none());
            let process_pair = std::env::var_os("MISAKA_PRIVATE_QF1_PROCESS_PAIR").is_some();
            assert!(!reply_only || process_pair);
            let role_points =
                |indices: [u32; 2]| indices.map(|i| kaspa_consensus_core::tx::TransactionOutpoint::new(holder_funding.unwrap(), i));
            use material_process::{ANSWER_PAYER, Assignment, REQUEST_PAYER};
            let mut resident_answer = None;
            let (txs, received) = if process_pair {
                assert!(std::env::var_os("MISAKA_PRIVATE_QF1_RELAY_GENESIS_MS").is_some());
                let requester = Assignment { points: role_points([0, 1]), disclosure: None };
                let block = if split_answer {
                    let [request] = material_process::deliver(node, actor, [requester]).await;
                    request
                } else {
                    let responder = Assignment { points: role_points([2, 3]), disclosure: Some((original, &retained, false)) };
                    let [request, answer] = material_process::deliver(node, actor, [requester, responder]).await;
                    resident_answer = Some(answer);
                    request
                };
                (material_process::verified_pair(node, &block, REQUEST_PAYER), Some(block))
            } else {
                let (payload, discovered) = request_for(node, EndOpening::End, other, [0; 32]).unwrap();
                (stable_panel::evidence_transactions(node, [payload, discovered.encode().to_vec()]), None)
            };
            assert_eq!(txs[0].payload, encode_material_request(&other.verification_key, index, &signature));
            assert_eq!(txs[1].payload, reference.encode());
            let template = if process_pair {
                material_retry_block(node, pool.as_ref().unwrap(), txs, original, other, Some((EndOpening::End, 0)), received).await
            } else {
                stable_panel::heartbeat_from_pool(node, pool.as_ref().unwrap(), txs)
            };
            let request = node.take(template, "PANEL request for End").await;
            pool.as_ref()
                .unwrap()
                .handle_new_block_transactions(node.api().as_ref(), request.header.daa_score, &request.transactions)
                .unwrap();
            await_certificate_fixture_checkpoint(node, &request.header).await;
            let expected = encode_material_reply(actor, &end, &end_path).unwrap();
            let expected_marker = material_reply_marker(original, request.hash(), &expected);
            let template = if split_answer {
                use misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_change;
                let manager = pool.as_ref().unwrap();
                let packet = reference.encode();
                let split = if process_pair {
                    role_points([2, 3])
                        .into_iter()
                        .zip([expected.clone(), packet.to_vec()])
                        .map(|(point, payload)| {
                            stable_panel::evidence_spend(
                                &node.config,
                                point,
                                node.api().get_virtual_utxo_entry(point).unwrap(),
                                payload,
                                material_process::ANSWER_PAYER,
                            )
                        })
                        .collect()
                } else {
                    stable_panel::evidence_transactions(node, [expected.clone(), packet.to_vec()])
                };
                let points = [split[0].inputs[0].previous_outpoint, split[1].inputs[0].previous_outpoint];
                let reply_change = kaspa_consensus_core::tx::TransactionOutpoint::new(split[0].id(), 0);
                for tx in split.into_iter().take(if reply_only { 1 } else { 2 }) {
                    let single = stable_panel::heartbeat_from_pool(node, manager, vec![tx]);
                    assert!(read_marker(&single).is_none());
                    let block = node.take(single, "separately mined QF1 End response carrier").await;
                    manager.handle_new_block_transactions(node.api().as_ref(), block.header.daa_score, &block.transactions).unwrap();
                    await_certificate_fixture_checkpoint(node, &block.header).await;
                    assert!(node.api().palw_qf1_pending_material_case(block.hash(), original, actor).unwrap().is_some());
                }
                let api = node.api().as_ref();
                let tip = api.get_sink();
                let (discovered, next) = api.palw_qf1_pending_material_page(tip, actor, None).unwrap();
                assert_eq!((discovered.as_slice(), next), ([original].as_slice(), None));
                let (txs, received) = if process_pair {
                    let [answer] =
                        material_process::deliver(node, actor, [Assignment { points, disclosure: Some((original, &retained, true)) }])
                            .await;
                    (material_process::verified_pair(node, &answer, ANSWER_PAYER), Some(answer))
                } else {
                    let (reply, binding) = end_material_reply(api, tip, discovered[0], actor, || Ok(&retained)).unwrap().unwrap();
                    assert_eq!(binding, reference);
                    let [a, b] = material_pair_change(api, tip, request.hash(), points, [&reply, &packet]).unwrap().unwrap();
                    (
                        vec![
                            stable_panel::evidence_change_spend(node, a, reply),
                            stable_panel::evidence_change_spend(node, b, packet.to_vec()),
                        ],
                        None,
                    )
                };
                if reply_only {
                    assert_eq!(txs[0].inputs[0].previous_outpoint, reply_change);
                    assert_eq!(txs[1].inputs[0].previous_outpoint, points[1]);
                }
                assert_eq!(txs[0].payload, expected);
                assert_eq!(txs[1].payload, packet);
                material_retry_block(node, manager, txs, original, other, None, received).await
            } else if let Some(answer) = resident_answer {
                let txs = material_process::verified_pair(node, &answer, ANSWER_PAYER);
                let received = Some(answer);
                assert_eq!(txs[0].payload, expected);
                assert_eq!(txs[1].payload, reference.encode());
                material_retry_block(node, pool.as_ref().unwrap(), txs, original, other, None, received).await
            } else {
                source_template(node, actor, expected)
            };
            assert_eq!(read_marker(&template), Some(expected_marker));
            let reply = node.take(template, "authenticated End opening").await;
            pool.as_ref()
                .unwrap()
                .handle_new_block_transactions(node.api().as_ref(), reply.header.daa_score, &reply.transactions)
                .unwrap();
            await_certificate_fixture_checkpoint(node, &reply.header).await;
            reply_tip = reply.hash();
        }
        if native_court_expiry() != Some(CourtExpiry::Case) {
            let (_, before_notice) = node.chain.tip_state();
            assert!(!before_notice.qf1_terminal_blocks_award(original));
            let observation = Hash64::from_u64_word(89);
            let notice_template = |node: &mut Rig, key: &ml_dsa_87::MLDSA87KeyPair| {
                let marker = panel_mismatch_message(&draw, actor_id(&key.verification_key), relation, observation);
                let signature = ml_dsa_87::sign(&key.signing_key, &marker, PANEL_MISMATCH_DOMAIN, [99; 32]).unwrap();
                let payload = encode_panel_mismatch(&key.verification_key, relation, observation, &signature);
                let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
                let txs = stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()]);
                use kaspa_consensus_core::palw_tb1::panel_mismatch::PublishedPanelMismatch;
                let expected = draw.selected.contains(&actor_id(&key.verification_key)).then_some((relation, marker));
                assert_eq!(PublishedPanelMismatch::check_notice_group(&draw, &txs, draw.deadline - 1), expected);
                assert!(PublishedPanelMismatch::check_notice_group(&draw, &txs, draw.deadline).is_none());
                (stable_panel::heartbeat_with_transactions(node, new_miner_data(), txs), marker)
            };
            let (rejected, _) = notice_template(node, outsider);
            assert!(read_marker(&rejected).is_none());
            assert!(
                before_notice.qf1_panel_mismatch_for_candidate(chain, original, reply_tip, &rejected.clone().to_immutable()).is_none()
            );
            let disclosure = if end_case {
                [chunk.as_slice(), chunk_path.as_flattened(), end.as_slice(), end_path.as_flattened()].concat()
            } else if early_eos {
                [&0u32.to_le_bytes()[..], &token, early_path.as_flattened()].concat()
            } else {
                [&token[..], &stop, early_path.as_flattened(), stop_path.as_flattened()].concat()
            };
            let carrier = Qf1TerminalCarrier { relation, original_block, disclosure: &disclosure };
            let api = node.api().as_ref();
            let branch = inputs
                .derive_native_at_parent(api, &before_notice, close.hash(), slot.slot, node.config.params.max_block_mass as usize)
                .unwrap();
            assert!(branch.signed_panel_mismatch(api, &before_notice, original, carrier, outsider, [99; 32]).is_err());
            assert!(
                branch
                    .signed_panel_mismatch(
                        api,
                        &before_notice,
                        original,
                        Qf1TerminalCarrier { disclosure: &disclosure[1..], ..carrier },
                        selected[0],
                        [99; 32]
                    )
                    .is_err()
            );
            let (payload, marker) =
                branch.signed_panel_mismatch(api, &before_notice, original, carrier, selected[0], [99; 32]).unwrap();
            let (payload, marker) = if end_case {
                let depth = if reply_only {
                    4
                } else if split_answer {
                    5
                } else {
                    3
                };
                assert_eq!(
                    branch.public_end_refutation_from_history(api, &before_notice, original, depth - 1).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                assert_eq!(
                    branch.public_end_refutation_from_history(api, &before_notice, original, depth).unwrap(),
                    [carrier.encode().unwrap(), reference.encode().to_vec()]
                );
                assert_eq!(
                    branch
                        .signed_panel_end_from_history(api, &before_notice, original, depth - 1, selected[0], [99; 32])
                        .unwrap_err()
                        .kind(),
                    std::io::ErrorKind::WouldBlock
                );
                let signed =
                    branch.signed_panel_end_from_history(api, &before_notice, original, depth, selected[0], [99; 32]).unwrap();
                assert_eq!(signed, (payload, marker));
                signed
            } else {
                (payload, marker)
            };
            let template = if end_case {
                let txs = stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()]);
                stable_panel::heartbeat_from_pool(node, pool.as_ref().unwrap(), txs)
            } else {
                material_template(node, payload)
            };
            assert_eq!(read_marker(&template), Some(marker));
            {
                let checkpoint = kaspa_database::utils::get_kaspa_tempdir();
                let path = checkpoint.path().join("panel-notice");
                node.api().checkpoint_database(&path);
                let cold = stable_panel::reopen_checkpoint(&node.config, &path);
                let vp = cold.virtual_processor();
                let mut prune = rocksdb::WriteBatch::default();
                for block in [original_block, panel_cert.hash()] {
                    vp.block_transactions_store.delete_batch(&mut prune, block).unwrap();
                }
                vp.db.write(prune).unwrap();
                let (tip, cold_parent) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
                assert_eq!((tip, cold_parent.state_root()), (reply_tip, before_notice.state_root()));
                let mut unmarked = template.clone();
                unmarked.transactions[0] = rejected.transactions[0].clone();
                let unmarked = unmarked.to_immutable();
                assert_eq!(cold_parent.qf1_panel_mismatch_marker(chain, original, tip, &unmarked), Some(marker));
                let mut other_chain = chain;
                other_chain[0] ^= 1;
                assert!(cold_parent.qf1_panel_mismatch_marker(other_chain, original, tip, &unmarked).is_none());
                assert!(cold_parent.qf1_panel_mismatch_marker(chain, original, panel_cert.hash(), &unmarked).is_none());
                assert!(cold_parent.qf1_panel_mismatch_for_candidate(chain, original, tip, &unmarked).is_none());
                assert!(
                    cold_parent.qf1_panel_mismatch_for_candidate(chain, original, tip, &template.clone().to_immutable()).is_some()
                );
            }
            let fee_spends = template
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .map(|tx| {
                    assert_eq!((tx.inputs.len(), tx.outputs.len()), (1, 1));
                    let spent = tx.inputs[0].previous_outpoint;
                    let funding = node.api().get_virtual_utxo_entry(spent).unwrap();
                    assert_eq!(funding.amount - tx.outputs[0].value, 2_000_000);
                    (spent, kaspa_consensus_core::tx::TransactionOutpoint::new(tx.id(), 0), tx.outputs[0].clone())
                })
                .collect::<Vec<_>>();
            assert_eq!(fee_spends.len(), 2);
            let notice = node.take(template, "selected PANEL mismatch notice").await;
            for (spent, change, output) in fee_spends {
                assert!(node.api().get_virtual_utxo_entry(spent).is_none());
                let paid = node.api().get_virtual_utxo_entry(change).unwrap();
                assert_eq!((paid.amount, paid.script_public_key), (output.value, output.script_public_key));
            }
            peer_log!("selected PANEL {relation:?} mismatch paid notice and reference fees, block={}", notice.hash());
            await_certificate_fixture_checkpoint(node, &notice.header).await;
            let (_, held) = node.chain.tip_state();
            assert!(held.qf1_panel_mismatch_pending(original, relation));
            assert!(held.qf1_terminal_blocks_award(original));
            let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(notice.hash()).unwrap();
            let reverted = revert_delta_v2(&held, &journal, &node.bundle.state).unwrap();
            assert_eq!(reverted.state_root(), before_notice.state_root());
            assert!(!reverted.qf1_panel_mismatch_pending(original, relation));
            if native_court_expiry() == Some(CourtExpiry::Notice) {
                accept_court_deadline(node, original, Qf1CourtOutcome::Unverified, None).await;
                return;
            }
        }
    }
    let case_hash = |domain: &[u8]| {
        Sha3_512::new()
            .chain_update(domain)
            .chain_update(chain)
            .chain_update(original_block.as_bytes())
            .chain_update(original.as_bytes())
    };
    let early_eos_disclosure =
        |index: u32, token: &[u8; 4], path: &[[u8; 64]]| [&index.to_le_bytes()[..], token, path.as_flattened()].concat();
    let reference = Moe2AwardReference::for_slot(original, correct_attempt, slot);
    let case_template = |node: &mut Rig, disclosure: &[u8], marker: [u8; 64]| {
        let payload = Qf1TerminalCarrier { relation, original_block, disclosure }.encode().unwrap();
        let txs = stable_panel::evidence_transactions(node, [payload, reference.encode().to_vec()]);
        let mut miner = new_miner_data();
        miner.extra_data = marker.to_vec();
        stable_panel::heartbeat_with_transactions(node, miner, txs)
    };
    let (disclosure, marker, verdict_domain): (_, [u8; 64], &[u8]) = if end_case {
        let wire = [chunk.as_slice(), chunk_path.as_flattened(), end.as_slice(), end_path.as_flattened()].concat();
        let marker = case_hash(b"MISAKA/private/QF1/court/readout-end/v1").chain_update(&wire).finalize().into();
        (wire, marker, b"MISAKA/private/QF1/court/readout-end/verdict/v1")
    } else if early_eos {
        let domain = b"MISAKA/private/QF1/court/early-eos/v1";
        let verdict_domain = b"MISAKA/private/QF1/court/early-eos/verdict/v1";
        let ordinary = early_eos_disclosure(1, &non_eos, &ordinary_path);
        for disclosure in [early_eos_disclosure(t - 1, &token, &early_path), early_eos_disclosure(0, &token, &ordinary_path)] {
            let marker = case_hash(domain).chain_update(&disclosure).finalize().into();
            let rejected = case_template(node, &disclosure, marker).to_immutable();
            let (_, state) = node.chain.tip_state();
            let source = Moe2AwardSource::from_transactions(rejected.transactions.iter()).unwrap();
            let origin = node.api().get_block(original_block).unwrap();
            assert_eq!(
                kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling::prepare_certified(
                    &node.config.params,
                    chain,
                    &state,
                    source,
                    close,
                    &origin,
                    &rejected,
                )
                .err(),
                Some("invalid native QF1 terminal disclosure")
            );
        }
        let marker = case_hash(domain).chain_update(&ordinary).finalize().into();
        let template = case_template(node, &ordinary, marker);
        let failed_case = node.take(template, "QF1 early EOS case opening an ordinary token").await;
        await_certificate_fixture_checkpoint(node, &failed_case.header).await;
        let verdict: [u8; 64] = Sha3_512::new()
            .chain_update(verdict_domain)
            .chain_update(failed_case.hash().as_bytes())
            .chain_update(marker)
            .chain_update([0])
            .finalize()
            .into();
        assert!(node.chain.tip_state().1.qf1_terminal_verdict_pending(&verdict, failed_case.header.daa_score));
        let mut miner = new_miner_data();
        miner.extra_data = verdict.to_vec();
        let template = stable_panel::heartbeat(node, miner);
        let failed_decision = node.take(template, "QF1 early EOS challenge not established").await;
        await_certificate_fixture_checkpoint(node, &failed_decision.header).await;
        let (_, state) = node.chain.tip_state();
        assert!(!state.qf1_terminal_verdict_pending(&verdict, failed_decision.header.daa_score));
        assert!(state.qf1_panel_mismatch_pending(original, relation));
        let wire = early_eos_disclosure(0, &token, &early_path);
        let marker = case_hash(domain).chain_update(&wire).finalize().into();
        (wire, marker, verdict_domain)
    } else {
        let record = [token.as_slice(), &stop].concat();
        let marker = case_hash(b"MISAKA/private/QF1/court/last-answer-stop/v1")
            .chain_update(&record)
            .chain_update([0, stop_path.len() as u8])
            .chain_update(stop_path.as_flattened())
            .finalize()
            .into();
        let disclosure = [record.as_slice(), stop_path.as_flattened()].concat();
        (disclosure, marker, b"MISAKA/private/QF1/court/last-answer-stop/verdict/v1")
    };
    let template = case_template(node, &disclosure, marker);
    let case = node.take(template, "QF1 case against the certified Original").await;
    await_certificate_fixture_checkpoint(node, &case.header).await;
    let verdict: [u8; 64] = Sha3_512::new()
        .chain_update(verdict_domain)
        .chain_update(case.hash().as_bytes())
        .chain_update(marker)
        .chain_update([1])
        .finalize()
        .into();
    let (_, pending) = node.chain.tip_state();
    assert!(pending.qf1_terminal_verdict_pending(&verdict, case.header.daa_score));
    if native_court_expiry() == Some(CourtExpiry::Case) {
        assert!(!pending.qf1_panel_mismatch_pending(original, relation));
        assert!(!pending.qf1_panel_material_pending(original));
        let mixed = case_template(node, &disclosure, verdict).to_immutable();
        assert!(pending.qf1_terminal_verdict_pending(&verdict, mixed.header.daa_score));
        assert!(Qf1TerminalCarrier::from_block(&mixed).is_ok());
        assert_conflicting_tb1_candidate(node, mixed).await;
        peer_log!("TB1 native rejected pending verdict mixed with a Court case");
        accept_court_deadline(node, original, Qf1CourtOutcome::Unverified, Some(verdict)).await;
        return;
    }
    if native_certificate_fixture() {
        assert!(pending.qf1_panel_mismatch_pending(original, relation));
        let rows = &pending.kernel_route_state_v1().unwrap().aux;
        for prefix in [b'V', b'X'] {
            let key = [&[prefix][..], &verdict].concat();
            kaspa_consensus_core::palw_native_resource_v1::preflight_kernel_served_row_v1(212, &key, &rows[&(212, key.clone())])
                .unwrap();
        }
    }
    let mut miner = new_miner_data();
    miner.extra_data = verdict.to_vec();
    let template = stable_panel::heartbeat(node, miner);
    let decision = node.take(template, "QF1 terminal verdict").await;
    let (_, decided) = node.chain.tip_state();
    assert!(!decided.qf1_terminal_verdict_pending(&verdict, decision.header.daa_score));
    assert!(decided.qf1_terminal_blocks_award(original));
    assert_eq!(decided.qf1_court_outcome(original), Some(Qf1CourtOutcome::Refuted));
    assert!(decided.bond_budget().unwrap().claim_row(&slot.reservation_key()).is_none());
    if native_certificate_fixture() {
        assert!(!decided.qf1_panel_mismatch_pending(original, relation));
        let (_, journal) = node.vp().palw_state_v2_store.read().delta_of(decision.hash()).unwrap();
        let reverted = revert_delta_v2(&decided, &journal, &node.bundle.state).unwrap();
        assert_eq!(reverted.state_root(), pending.state_root());
        assert!(reverted.qf1_panel_mismatch_pending(original, relation));
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let path = dir.path().join("native-exec-court");
        node.api().checkpoint_database(&path);
        let cold = stable_panel::reopen_checkpoint(&node.config, &path);
        let (at, restored) =
            cold.virtual_processor().palw_state_v2_store.read().load_tip_retained_v1(&node.bundle.state).unwrap().unwrap();
        assert_eq!((at, restored.state_root()), (decision.hash(), decided.state_root()));
        let certificate = restored.tb1_exec_certificate(close.hash()).unwrap();
        assert_eq!((certificate.certificate(), certificate.seed), (accepted.hash(), *seed.as_bytes()));
        assert_eq!(restored.qf1_original_receipt(original), decided.qf1_original_receipt(original));
        let intake =
            |state: &PalwChainStateV2| state.qf1_panel_intake(close.hash(), at).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(intake(&restored), intake(&decided));
        assert!(restored.qf1_panel_intake(close.hash(), original_block).is_none());
        assert!(restored.qf1_terminal_blocks_award(original));
        let mut prefixes = std::collections::BTreeSet::new();
        for ((table, key), row) in &restored.kernel_route_state_v1().unwrap().aux {
            if *table == 212 {
                kaspa_consensus_core::palw_native_resource_v1::preflight_kernel_served_row_v1(*table, key, row).unwrap();
                prefixes.insert(key[0]);
            }
        }
        let (panel_close, panel_parent, freeze) = panel_close_hash.unwrap();
        assert_eq!(restored.tb1_panel_close(panel_close).unwrap().closure().commitment(panel_parent), freeze);
        let cert = restored.tb1_panel_certificate(panel_close).unwrap();
        assert_eq!((cert.certificate(), cert.seed), panel_certificate.unwrap());
        let restored_draw = restored.qf1_panel_draw(original).unwrap();
        assert_eq!(restored_draw.certificate, cert.certificate());
        assert_eq!(restored.qf1_original_verification(original), Some(Qf1OriginalVerification::ReplayApproved));
        assert!(!restored.qf1_panel_material_pending(original));
        assert_eq!(prefixes, [b'A', b'B', b'C', b'D', b'E', b'I', b'M', b'N', b'O', b'P', b'R', b'S'].into_iter().collect());
        peer_log!(
            "TB1 native EXEC and Court relation={relation:?} close={} certificate={} verdict={}",
            close.hash(),
            accepted.hash(),
            decision.hash()
        );
    }
}

async fn material_retry_block(
    node: &mut Rig,
    manager: &kaspa_mining::manager::MiningManager,
    txs: Vec<kaspa_consensus_core::tx::Transaction>,
    original: Hash64,
    seat: &ml_dsa_87::MLDSA87KeyPair,
    request: Option<(misaka_palw_remote::tb1_exposure::exec_input::material_request::EndOpening, u8)>,
    received: Option<kaspa_consensus_core::block::MutableBlock>,
) -> kaspa_consensus_core::block::MutableBlock {
    if std::env::var_os("MISAKA_PRIVATE_QF1_RELAY_GENESIS_MS").is_none() {
        return stable_panel::heartbeat_from_pool(node, manager, txs);
    }
    let block =
        super::super::g14_kernel_route_e2e::relay_material_pair(node.api(), &node.config, &txs, original, seat, request, received)
            .await;
    node.chain.ctx.simulated_time = node.chain.ctx.simulated_time.max(block.header.timestamp);
    stable_panel::arm(node);
    block
}

async fn run(stable: bool, registered: bool) {
    use super::super::g14_registration_e2e::{private_moe2::arm_private_registration, tb1_registration_prefix};
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
    let child_dir = std::env::var_os(READER_DIR).map(std::path::PathBuf::from);
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let full = std::env::var_os("MISAKA_PRIVATE_QF1_FULL");
    let tokenizer = std::env::var_os("MISAKA_PRIVATE_QF1_TOKENIZER");
    assert!(full.is_none() || (stable && tokenizer.is_some()), "the full class uses the stable round and pinned tokenizer");
    assert!(!inconsistent_readout_fixture() || (stable && !registered && tokenizer.is_some()));
    let held = full.as_ref().map(|p| misaka_palw_tir_exec::node::TirArtifactV1::open(Path::new(p)).unwrap());
    let tiles = std::env::var_os("MISAKA_PRIVATE_QF1_TILES").map(|path| {
        let parent = held.as_ref().expect("QF1 tile scales require their registered parent");
        let recipe = misaka_palw_sdk::qf1_local::residual_tiles::Candidate::over(parent).unwrap();
        let asset = recipe.open(parent, Path::new(&path)).unwrap();
        (recipe, asset)
    });
    let (recipe, held) = match tiles {
        Some((recipe, asset)) => (Some(recipe), Some(asset)),
        None => (None, held),
    };
    let exercise = tokenizer.as_ref().map(|_| match held {
        Some(a) => {
            let norm = recipe.as_ref().map_or_else(|| misaka_palw_sdk::qf1_local::program().unwrap().final_norm, |r| r.final_norm());
            (a, norm)
        }
        None => prediction::artifact(&dir.path().join("schedule.palwtir")),
    });
    let instance = exercise.as_ref().map(|(a, norm)| match (&recipe, &full) {
        (Some(candidate), _) => candidate.bind_full(a).unwrap(),
        (_, Some(_)) => misaka_palw_sdk::qf1_local::bind(a).unwrap(),
        _ => prediction::bind(a, *norm),
    });
    let parts = if registered {
        let (mut config, _, premine, floats) = parts_custom(Some(FENCE), false, |p| {
            let mut base = p.genesis.clone();
            // All child processes inherit one timestamp for the private relay fixture.
            // Live P2P mempool admission uses wall time to reject stale tips.
            if let Ok(stamp) = std::env::var("MISAKA_PRIVATE_QF1_RELAY_GENESIS_MS") {
                assert!(native_certificate_fixture() && std::env::var_os("MISAKA_PRIVATE_TB1_END_CASE").is_some());
                assert!(std::env::var_os("MISAKA_PRIVATE_QF1_SPLIT_REQUEST").is_some());
                assert!(
                    std::env::var_os("MISAKA_PRIVATE_QF1_SPLIT_ANSWER").is_some()
                        || std::env::var_os("MISAKA_PRIVATE_QF1_PROCESS_PAIR").is_some()
                );
                base.timestamp = stamp.parse().unwrap();
                base.hash = Header::from(&base).hash;
            }
            arm_private_registration(p, true);
            if native_certificate_fixture() {
                // The registered QF1 fixture still supplies its verified preparation
                // directly. Only this isolated genesis pins the PANEL policy.
                let plan = Hash64::from_u64_word(64);
                let panel = native_fixture_panel_policy().0.id();
                p.genesis = if std::env::var_os("MISAKA_PRIVATE_QF1_FILING_SOURCE").is_some() {
                    kaspa_consensus_core::palw_g14_gates_v1::palw_private_qf1_filing_source_genesis(&base, plan, panel)
                } else if std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_SUPPLY").is_some() {
                    kaspa_consensus_core::palw_g14_gates_v1::palw_private_qf1_public_material_genesis(&base, plan, panel)
                } else if std::env::var_os("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").is_some() {
                    let (bootstrap, _) = mad2_registered_qf1::enrollment();
                    let mut legacy = p.clone();
                    legacy.genesis =
                        kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_genesis(&base, &bootstrap, panel).unwrap();
                    assert_eq!(legacy.private_mad2_plan(), Some(bootstrap.id()));
                    assert!(!legacy.private_mad2_ballot_ledger());
                    legacy.genesis =
                        kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_ballot_ledger_genesis(&base, &bootstrap, panel)
                            .unwrap();
                    assert!(legacy.private_mad2_ballot_ledger());
                    assert!(!legacy.private_mad2_generations());
                    let generations =
                        kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_generation_genesis(&base, &bootstrap, panel);
                    if std::env::var("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").as_deref() == Ok("pre-draw") {
                        legacy.genesis = generations.unwrap();
                        assert!(legacy.private_mad2_generations() && !legacy.private_mad2_exec_intent());
                        kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_exec_intent_genesis(&base, &bootstrap, panel)
                    } else if std::env::var("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").as_deref() == Ok("burn") {
                        kaspa_consensus_core::palw_g14_gates_v1::palw_private_mad2_burn_genesis(&base, &bootstrap, panel)
                    } else {
                        generations
                    }
                } else if std::env::var_os("MISAKA_PRIVATE_TB1_RETAIN_EXEC_ROOTS").is_some() {
                    let (bootstrap, _) = mad2_registered_qf1::enrollment();
                    kaspa_consensus_core::palw_g14_gates_v1::palw_private_retained_exec_roots_genesis(&base, &bootstrap, panel)
                } else if std::env::var_os("MISAKA_PRIVATE_TB1_RETAIN_DRAW").is_some() {
                    let (bootstrap, _) = mad2_registered_qf1::enrollment();
                    kaspa_consensus_core::palw_g14_gates_v1::palw_private_retained_panel_genesis(&base, &bootstrap, panel)
                } else {
                    kaspa_consensus_core::palw_g14_gates_v1::palw_private_moe2_tb1_panel_genesis(&base, plan, panel)
                }
                .unwrap();
            }
        });
        if native_certificate_fixture() {
            // The burn fixture switches a two-block spend and acceptance pair below finality.
            config.params.blockrate.finality_depth = if config.params.private_mad2_burn_policy().is_some() {
                8
            } else if std::env::var("MISAKA_PRIVATE_QF1_MATERIAL_REORG").as_deref() == Ok("within-window") {
                // Allow a two-block sibling to be displaced in this separate private fork profile.
                assert!(std::env::var_os("MISAKA_PRIVATE_QF1_FRESH_IBD").is_some());
                3
            } else {
                1
            };
            // The native certificate fixture supplies maturity outside a block transition.
            // Keep those fixture inputs below the imported point for the QF1 suffix test.
            config.params.blockrate.pruning_depth = if std::env::var_os("MISAKA_PRIVATE_QF1_FRESH_IBD").is_some() {
                assert!(std::env::var_os("MISAKA_PRIVATE_QF1_RELAY_GENESIS_MS").is_some());
                4
            } else {
                12
            };
            config.is_archival = true;
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
        let bundle = bundle.clone();
        (config, bundle, premine, floats)
    } else {
        parts(Some(FENCE))
    };
    if material_process::read_if_requested(&parts.0, &parts.1).await {
        return;
    }
    let mut node = Rig::new(&parts, 0x12_c500_0000);
    let genesis = node.chain.sink();
    if stable {
        stable_panel::arm(&mut node);
    }
    let mut early_vote = None;
    let mut registered_quote = None;
    let mut quote_anchor_state = None;
    let registration = if registered {
        let class = exercise.as_ref().unwrap().0.class().unwrap();
        let inventory = instance.as_ref().unwrap().identity().inventory;
        let class_id = class.class_id(&inventory);
        let filename = "held-registration.json";
        let prefix: Vec<Block> = if let Some(path) = &child_dir {
            let raw: Vec<RpcRawBlock> = serde_json::from_reader(File::open(path.join(filename)).unwrap()).unwrap();
            raw.into_iter().map(|r| Block::try_from(r).unwrap()).collect()
        } else {
            let blocks = tb1_registration_prefix(&parts, class.clone(), inventory).await;
            let raw: Vec<_> = blocks.iter().map(RpcRawBlock::from).collect();
            serde_json::to_writer(File::create_new(dir.path().join(filename)).unwrap(), &raw).unwrap();
            blocks
        };
        assert!(node.api().palw_tir_class_record_v1(class_id).is_none());
        for block in prefix {
            stable_panel::arrive(&mut node, block, "native model registration prefix").await;
        }
        let (fold, state) = node.chain.tip_state();
        assert_eq!(fold, node.chain.sink());
        let registered = state.class(&class_id).expect("model registration on the EXEC chain");
        assert_eq!(registered.artifact_root, inventory);
        assert!(state.model_market(&class_id).is_some());
        let native = node.api().palw_tir_class_record_v1(class_id).unwrap();
        assert_eq!(
            (native.graph_ir_root, native.layout_digest, native.tokenizer_id),
            (class.graph_ir_root(), class.layout_digest(), class.tokenizer_id)
        );
        // Derive numerical identity from accepted registration metadata without
        // using artifact weights. This is a fixed input, before TB1 release.
        {
            use kaspa_consensus_core::{
                palw_qf1::{ReadoutBinding, WorkInput},
                palw_tir_step_v1::PalwTirStepSpaceV1,
            };
            let mut preimage = class;
            preimage.program = native.program.as_ref().clone();
            assert_eq!(preimage.class_id(&registered.artifact_root), class_id);
            let space = PalwTirStepSpaceV1::new(&preimage).unwrap();
            let norm = exercise.as_ref().unwrap().1;
            let readout = ReadoutBinding::from_step_space(&space, norm).unwrap();
            assert!(ReadoutBinding::from_step_space(&space, u16::MAX).is_err());
            let prompt = [151644, 8948, 198, 1, 2, 3, 151645];
            let input = || WorkInput::new(&prompt, 2).unwrap();
            let model = readout.work_model(native.graph_ir_root, registered.artifact_root);
            let work = model.work_key(input());
            assert_eq!(instance.as_ref().unwrap().computational_work_key(&prompt, 2).unwrap(), work);
            assert_ne!(readout.work_model(native.graph_ir_root, Hash64::default()).work_key(input()), work);
            peer_log!("QF1 key from registered metadata pid={} key={work}", std::process::id());
        }
        peer_log!(
            "QF1 registered pid={} block={} class={} artifact={} state={} daa={} blue={}",
            std::process::id(),
            fold,
            class_id,
            inventory,
            state.state_root(),
            node.chain.daa_of(fold),
            node.api().get_header(fold).unwrap().blue_score
        );
        if std::env::var("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").as_deref() == Ok("pre-draw") {
            let (artifact, norm) = exercise.as_ref().unwrap();
            let mut program = Vec::new();
            kaspa_consensus_core::palw_tb1::qf1_work_carrier::write_program_disclosure(
                &mut program,
                &artifact.class().unwrap().layout,
                &prediction::readout_metadata(*norm, b"unit scale"),
            )
            .unwrap();
            let model = kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration {
                class: class_id,
                artifact: inventory,
                tokenizer: native.tokenizer_id,
                descriptor: instance.as_ref().unwrap().identity().descriptor,
                max_leaves: exec_input::terms(fold).max_leaves,
            };
            early_vote = Some(
                mad2_registered_qf1::vote_before_preparation(
                    &mut node,
                    dir.path(),
                    mad2_registered_qf1::enrollment().1,
                    &model,
                    &program,
                )
                .await,
            );
            node.chain.ctx.simulated_time += kaspa_consensus_core::palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS;
            stable_panel::arm(&mut node);
            let heartbeat = stable_panel::heartbeat(&mut node, new_miner_data());
            let prefix = node.take(heartbeat, "accepted heartbeat before the fork boundary fixture").await;
            await_certificate_fixture_checkpoint(&node, &prefix.header).await;
        }
        let (_, state) = node.chain.tip_state();
        registered_quote = Some(super::super::g14_registration_e2e::private_moe2::moe2_reservation::registration_quote(
            &state,
            class_id,
            node.chain.bonds[1],
            node.bundle.state.bond_budget().unwrap().policy.digest(),
        ));
        quote_anchor_state = Some(state);
        Some((fold, class_id))
    } else {
        None
    };
    let prefix_tip = node.api().get_header(node.chain.sink()).unwrap();
    let (daa_offset, blue_offset) = if registration.is_some() { (prefix_tip.daa_score, prefix_tip.blue_score) } else { (0, 0) };
    let template = node.beat();
    let keys: Vec<_> = (1..=4).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect();
    let public: Vec<_> = keys.iter().map(|kp| kp.verification_key.clone()).collect();
    let coordinates: Vec<_> = (1..=4).map(field).collect();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
    let round = Tb1MiningRound {
        chain_id: node.domain.as_bytes(),
        roster_root: roster.root().unwrap(),
        role_epoch: 1,
        logical_round: 2,
        purpose: Tb1MiningPurpose::Exec,
        schedule_id: [9; 64],
        close_blue_score: template.header.blue_score + 1,
        release_from_daa: if stable { daa_offset + 4 } else { template.header.daa_score + 1 },
        deadline_exclusive_daa: if stable { daa_offset + 32 } else { template.header.daa_score + 11 },
    };
    let round_ref = round.id();
    let round_ref = round_ref.as_slice();
    let dealers = [0, 1, 2];
    let panel = Tb1MiningRound {
        purpose: Tb1MiningPurpose::Panel,
        logical_round: 3,
        // Seven selected blocks take EXEC close to its certificate; the
        // next two carry the signed Original and the private PANEL close.
        close_blue_score: if stable { blue_offset + 25 } else { round.close_blue_score + 9 },
        release_from_daa: if stable { daa_offset + 26 } else { 20 },
        deadline_exclusive_daa: if stable { daa_offset + 50 } else { 30 },
        ..round
    };
    let panel_id = panel.id();
    let q = qualified(round_ref, roster, &keys, &dealers, 7, None);
    let slot = if child_dir.is_some() { std::env::var(READER_SLOT).unwrap().parse::<usize>().unwrap() } else { 0 };
    let setup = stable.then(|| stable_panel::provision(dir.path(), child_dir.as_deref(), slot, &panel_id));
    let mut panel_ready = Vec::new();
    let panel_q = qualified_recording_ready(&panel_id, roster, &keys, &dealers, 29, setup.as_ref().map(|p| &p.roots), |sig| {
        panel_ready.push(sig.to_vec())
    });
    assert!(QualifiedExecPanel::new(round, &q, panel, &q).is_err());
    assert!(QualifiedExecPanel::new(round, &panel_q, panel, &q).is_err());
    let rounds = QualifiedExecPanel::new(round, &q, panel, &panel_q).unwrap();
    let preparation_parent = (registered && early_vote.is_none()).then(|| node.chain.tip_state());
    let preparation = if let Some(path) = &child_dir {
        let raw: RpcRawBlock = serde_json::from_reader(File::open(path.join("preparation.json")).unwrap()).unwrap();
        let block = Block::try_from(raw).unwrap();
        stable_panel::arrive(&mut node, block.clone(), "recorded EXEC/PANEL preparation").await;
        block
    } else {
        let mut miner = new_miner_data();
        miner.extra_data = rounds.commitment().to_vec();
        if early_vote.is_some() {
            // Make preparation eligible to advance DAA when the close template merges it.
            node.chain.ctx.simulated_time += kaspa_consensus_core::palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS;
            stable_panel::arm(&mut node);
        }
        let t = stable_panel::heartbeat(&mut node, miner);
        let block = node.take(t, "joint EXEC/PANEL qualification").await;
        serde_json::to_writer(File::create_new(dir.path().join("preparation.json")).unwrap(), &RpcRawBlock::from(&block)).unwrap();
        block
    };
    let parent = preparation.hash();
    assert_eq!(node.chain.sink(), parent);
    let prepared = preparation_parent.map(|(before_hash, before)| {
        use crate::model::stores::palw_state_v2::PalwStateDeltaRecordV2;
        use kaspa_consensus_core::{
            palw_state_v2::{
                PalwBlockWorkV3, PalwDeltaEntryV2, PalwTransitionExtrasV1, PositiveCaseReplayInputV2, Qf1TerminalUpdate,
                apply_delta_v2, apply_palw_transition_retained_v8, revert_delta_v2,
            },
            palw_tb1::qualification::PreparedExecPanelCandidate,
        };
        let point = *node.chain.tip_state().1.last_point().unwrap();
        let prepared =
            PreparedExecPanelCandidate::verify(node.domain.as_bytes(), before_hash, &preparation, round, &q, panel, &panel_q).unwrap();
        let node_extras = node.vp().palw_test_resolved_transition_extras_v1(&point);
        let extras =
            PalwTransitionExtrasV1 { private_moe2_registration: true, kernel_route: node_extras.kernel_route, ..Default::default() };
        let params = &parts.1.state;
        let (after, delta, _, _) = apply_palw_transition_retained_v8(
            &before,
            params,
            None,
            &point,
            &[],
            PalwBlockWorkV3::None,
            &[],
            Hash64::default(),
            false,
            false,
            false,
            false,
            &extras,
            PositiveCaseReplayInputV2 {
                selected_parent: before_hash,
                live_case_cap: 0,
                load: &mut |_, _| panic!("TB1 fixture has no Assignment cases"),
            },
            None,
            Some(Qf1TerminalUpdate::Preparation(prepared)),
        )
        .unwrap();
        assert_eq!(revert_delta_v2(&after, &delta, params).unwrap().state_root(), before.state_root());
        // Only the validated preparation fact is fixture input. Preserve all
        // ordinary writes in the accepted block's existing journal.
        let key = [b"P".as_slice(), parent.as_byte_slice()].concat();
        let write = delta
            .entries
            .iter()
            .find(|entry| {
                matches!(
                    entry, PalwDeltaEntryV2::KernelRouteRow { key: row_key, .. } if row_key == &key
                )
            })
            .unwrap();
        let (_, mut actual) = node.vp().palw_state_v2_store.read().delta_of(parent).unwrap();
        actual.entries.push(write.clone());
        let prepared = apply_delta_v2(&before, &actual, params).unwrap();
        let record = PalwStateDeltaRecordV2 { state_root: prepared.state_root(), delta_borsh: borsh::to_vec(&actual).unwrap() };
        (prepared.tb1_exec_panel_preparation(parent, parent).unwrap(), prepared, record)
    });
    let q = prepared.as_ref().map_or(q, |((exec, _), _, _)| exec.qualification());
    let panel_q = prepared.as_ref().map_or(panel_q, |((_, panel), _, _)| panel.qualification());
    let (round, panel) = prepared.as_ref().map_or((round, panel), |((exec, panel), _, _)| (exec.round(), panel.round()));
    let restored_rounds = QualifiedExecPanel::new(round, &q, panel, &panel_q).unwrap();
    assert_eq!(restored_rounds.commitment(), rounds.commitment());
    let rounds = restored_rounds;
    let mut terms = exec_input::terms(parent);
    if stable {
        terms.deadline_exclusive_daa = daa_offset + 60;
    }
    let owner = ml_dsa_87::generate_key_pair([82; 32]);
    let key = terms.registration_key(parent, &rounds, &owner.verification_key, 16).unwrap();
    let owner_sig = if let Some(path) = std::env::var_os(READER_DIR) {
        let bytes = std::fs::read(Path::new(&path).join("input.sig")).unwrap();
        ml_dsa_87::MLDSA87Signature::new(bytes.as_slice().try_into().unwrap())
    } else {
        let sig = ml_dsa_87::sign(&owner.signing_key, &key, REGISTRATION_DOMAIN, [83; 32]).unwrap();
        std::fs::write(dir.path().join("input.sig"), sig.as_slice()).unwrap();
        sig
    };
    let entry = SignedExecInput {
        terms: &terms,
        owner: &owner.verification_key,
        signature: &owner_sig,
        slot: 7,
        funding_ref: [23; 64],
        quote_consent: None,
    };
    let changed = misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms { job_tokens: &[42, 108, 18], ..terms };
    assert!(
        ExecInputBatch::from_signed(node.api().as_ref(), parent, &rounds, &[SignedExecInput { terms: &changed, ..entry }], 4, 16)
            .is_err()
    );
    assert!(
        ExecInputBatch::from_signed(
            node.api().as_ref(),
            parent,
            &rounds,
            &[SignedExecInput { slot: 8, ..entry }, SignedExecInput { ..entry }],
            4,
            16
        )
        .is_err()
    );
    assert!(ExecInputBatch::from_signed(node.api().as_ref(), genesis, &rounds, &[], 4, 16).is_err());
    let changed_panel_q = qualified(&panel_id, roster, &keys, &dealers, 30, None);
    let other_rounds = QualifiedExecPanel::new(round, &q, panel, &changed_panel_q).unwrap();
    assert!(ExecInputBatch::from_signed(node.api().as_ref(), parent, &other_rounds, &[], 4, 16).is_err());
    let early_terms = misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms { registration_anchor: genesis, ..terms };
    let early_key = early_terms.registration_key(parent, &rounds, &owner.verification_key, 16).unwrap();
    let early_sig = ml_dsa_87::sign(&owner.signing_key, &early_key, REGISTRATION_DOMAIN, [83; 32]).unwrap();
    assert!(
        ExecInputBatch::from_signed(
            node.api().as_ref(),
            parent,
            &rounds,
            &[SignedExecInput { terms: &early_terms, signature: &early_sig, ..entry }],
            4,
            16
        )
        .is_err()
    );
    let other_key = terms.registration_key(parent, &other_rounds, &owner.verification_key, 16).unwrap();
    assert_ne!(other_key, key);
    let wrong_pair_sig = ml_dsa_87::sign(&owner.signing_key, &other_key, REGISTRATION_DOMAIN, [83; 32]).unwrap();
    assert!(
        ExecInputBatch::from_signed(
            node.api().as_ref(),
            parent,
            &rounds,
            &[SignedExecInput { signature: &wrong_pair_sig, ..entry }],
            4,
            16
        )
        .is_err()
    );
    if let Some((block, class_id)) = registration {
        assert_eq!(instance.as_ref().unwrap().identity().class, class_id);
        assert!(node.api().is_chain_ancestor_of(block, parent).unwrap());
        let bound = instance.as_ref().unwrap();
        // The folding block's header still commits its parent, before the class was installed.
        assert!(misaka_palw_sdk::qf1_local::registration_at(node.api().as_ref(), block, bound).is_err());
        let root = misaka_palw_sdk::qf1_local::registration_at(node.api().as_ref(), parent, bound).unwrap();
        peer_log!(
            "QF1 registered EXEC pid={} registration={} preparation={} parent_state={}",
            std::process::id(),
            block,
            parent,
            root
        );
    }
    let qf1 = tokenizer.as_ref().map(|path| {
        use misaka_palw_remote::tb1_exposure::qf1::Qf1Prompt;
        let bytes = std::fs::read(path).unwrap();
        let expected: Hash64 = QF1_TEST_TOKENIZER.parse().unwrap();
        let job = std::env::var("MISAKA_PRIVATE_QF1_JOB").unwrap_or_else(|error| match error {
            std::env::VarError::NotPresent => "2 + 2?".to_owned(),
            _ => panic!("QF1 job must be UTF-8"),
        });
        Qf1Prompt::from_registered_tokenizer(&bytes, expected, instance.as_ref().unwrap().identity().descriptor, &job, 16_000_000, 128)
            .unwrap()
    });
    let qf1_terms = qf1.as_ref().map(|prompt| misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms {
        qf1: Some(Qf1Use::LocalInference(prompt)),
        moe2_quote: registered_quote,
        beneficiary: if std::env::var_os("MISAKA_PRIVATE_FOW1_PRODUCER_CONSENT").is_some() {
            let producer = node.chain.bonds[0];
            let payout = node.chain.tip_state().1.bond(&producer).unwrap().payout_payload;
            kaspa_consensus_core::palw_tb1::exec_registration::bonded_beneficiary(&producer, payout).as_bytes()
        } else {
            terms.beneficiary
        },
        tokenizer: QF1_TEST_TOKENIZER.parse().unwrap(),
        job_tokens: prompt.job_tokens(),
        vocab: 151936,
        max_positions: 8192,
        model_root: instance.as_ref().unwrap().identity().inventory,
        class_id: instance.as_ref().unwrap().identity().class,
        // An isolated fixture fixes the target before the EXEC close.
        target: if stable {
            let mut t = [0; 33];
            t[0] = u8::from(!losing_ticket_fixture());
            t
        } else {
            terms.target
        },
        decode_tokens: if recipe.is_some() { 16 } else { 3 },
        max_leaves: if full.is_some() { 32_000_000 } else { terms.max_leaves },
        ..terms
    });
    if let (Some(prompt), Some(terms)) = (&qf1, &qf1_terms) {
        let mining = misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms { qf1: Some(Qf1Use::NewMining(prompt)), ..*terms };
        assert!(
            mining.registration_key(parent, &rounds, &owner.verification_key, 16).unwrap_err().to_string().contains("REVIEW_HOLD")
        );
    }
    // A separate fresh job uses the same model and funder. Its owner and
    // funder sign a later economic horizon *before* this common close.
    let long_terms = registered_quote.map(|quote| {
        let cert = node.bundle.state.rfc0018_v1().unwrap().certification;
        let original = qf1_terms.as_ref().unwrap();
        let wait = node.bundle.state.window_court().max(cert.verifier_maturity_daa + cert.lifetime_daa());
        let deadline = original.deadline_exclusive_daa + wait + 1;
        misaka_palw_remote::tb1_exposure::exec_input::ExecInputTerms {
            nonce: [0x36; 32],
            moe2_quote: Some(kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote { deadline, ..quote }),
            ..*original
        }
    });
    let mut entries = vec![entry];
    let mut signatures = Vec::new();
    for (slot, terms) in [(9, qf1_terms.as_ref()), (10, long_terms.as_ref())] {
        let Some(terms) = terms else { continue };
        let key = terms.registration_key(parent, &rounds, &owner.verification_key, 16).unwrap();
        let sig = offers::Signatures::read_or_sign(child_dir.as_deref(), dir.path(), &owner, key, slot, terms.moe2_quote.is_some());
        signatures.push((slot, terms, sig));
    }
    for (slot, terms, sig) in &signatures {
        let entry = sig.entry(terms, &owner.verification_key, *slot);
        if let Some(quote) = terms.moe2_quote {
            exec_input::check_quote_substitutions(node.api().as_ref(), parent, &rounds, &entry, quote);
        }
        entries.push(entry);
    }
    let inputs = ExecInputBatch::from_signed(node.api().as_ref(), parent, &rounds, &entries, 4, 16).unwrap();
    if let Some(signed) = entries.iter().find(|entry| entry.slot == 10) {
        let preimage = signed.terms.registration_preimage(parent, &rounds, signed.owner, 16).unwrap();
        let (registration, _) =
            kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::verify(&preimage, signed.signature).unwrap();
        assert_eq!(registration.deadline_exclusive_daa, qf1_terms.as_ref().unwrap().deadline_exclusive_daa);
        let deadline = registration.quote.unwrap().deadline;
        assert!(deadline > registration.deadline_exclusive_daa + node.bundle.state.window_court());
        peer_log!("slot 10 signed Original deadline {} and economic deadline {}", registration.deadline_exclusive_daa, deadline);
    }
    if std::env::var_os("MISAKA_PRIVATE_MAD2_REGISTERED_BALLOT").is_some() {
        let (artifact, norm) = exercise.as_ref().unwrap();
        let metadata = prediction::readout_metadata(*norm, b"unit scale");
        let mut program = Vec::new();
        kaspa_consensus_core::palw_tb1::qf1_work_carrier::write_program_disclosure(
            &mut program,
            &artifact.class().unwrap().layout,
            &metadata,
        )
        .unwrap();
        if let Some(accepted) = early_vote {
            let vote = inputs.pre_draw_registration_vote(node.api().as_ref(), parent, 9, &program).unwrap().unwrap();
            assert_eq!((vote.accepted(), vote.decision()), (accepted, misaka_palw_remote::tb1_exposure::mad2_ballot::Vote::Yes));
            let header = node.api().get_header(parent).unwrap();
            assert!(header.blue_score < round.close_blue_score && header.daa_score < round.release_from_daa);
            let checkpoint = dir.path().join("pre-draw-vote");
            node.api().checkpoint_database(&checkpoint);
            let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
            assert_eq!(inputs.pre_draw_registration_vote(cold.as_ref(), parent, 9, &program).unwrap(), Some(vote));
            *program.last_mut().unwrap() ^= 1;
            assert!(inputs.pre_draw_registration_vote(cold.as_ref(), parent, 9, &program).is_err());
            peer_log!("MAD2 signed EXEC slot accepted existing YES before close and release, including cold reopen");
            let evidence = kaspa_consensus_core::palw_tb1::moe2_exec_close::ballot_program_payload(
                instance.as_ref().unwrap().identity().descriptor,
                &artifact.class().unwrap().layout,
                &metadata,
            )
            .unwrap();
            mad2_registered_qf1::check_mining_intent(
                &mut node,
                &rounds,
                &owner,
                entries.iter().find(|entry| entry.slot == 9).unwrap(),
                accepted,
                evidence,
                quote_anchor_state.as_ref().unwrap(),
            );
            return;
        }
        let error = inputs.pre_draw_registration_vote(node.api().as_ref(), parent, 9, &program).unwrap_err();
        assert_eq!(error.to_string(), "MAD2 authority unavailable");
        peer_log!("MAD2 pre-draw registration checked before EXEC close without an enrolled authority");
    }
    let closure = Tb1MiningClosure { round, qual_root: q.root(), consumer_set_root: inputs.root(), policy_root: terms.policy };

    let freeze_id = closure.commitment(parent);
    peer_log!(
        "TB1 qualification pid={} preparation={} exec={} panel={} consumer={}",
        std::process::id(),
        parent,
        Hash64::from_bytes(q.root()),
        Hash64::from_bytes(panel_q.root()),
        Hash64::from_bytes(inputs.root())
    );
    if let Some((model_block, _)) = registration {
        let (prepared_tip, close_parent_state) = node.chain.tip_state();
        assert_eq!(prepared_tip, parent);
        let file = "pending-freeze-blocks.json";
        let (anchor, assignment) = if let Some(dir) = &child_dir {
            let raw: Vec<RpcRawBlock> = serde_json::from_reader(File::open(dir.join(file)).unwrap()).unwrap();
            let assignment = Block::try_from(raw[2].clone()).unwrap().hash();
            let mut blocks = raw.into_iter().map(|r| Block::try_from(r).unwrap());
            let close = blocks.next().unwrap();
            let anchor = close.hash();
            stable_panel::arrive(&mut node, close, "registered EXEC close").await;
            for block in blocks {
                stable_panel::arrive(&mut node, block, "registered release window").await;
            }
            (anchor, assignment)
        } else {
            use kaspa_consensus_core::{
                palw_tb1::{exec_close_carrier::ExecCloseCarrier, exec_registration::SignedExecRegistration},
                subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                tx::{Transaction, TransactionInput, TransactionOutput},
            };
            let preimages: Vec<_> =
                entries.iter().map(|row| row.terms.registration_preimage(parent, &rounds, row.owner, 16).unwrap()).collect();
            let rows: Vec<_> = entries
                .iter()
                .zip(&preimages)
                .map(|(row, context)| SignedExecRegistration {
                    context,
                    owner_signature: row.signature,
                    slot: row.slot,
                    funding_ref: row.funding_ref,
                    quote_consent: row.quote_consent,
                })
                .collect();
            let payload = ExecCloseCarrier::encode(
                &closure,
                parent,
                Hash64::from_bytes(rounds.commitment()),
                &rows,
                entries.len(),
                node.config.params.max_block_mass as usize,
            )
            .unwrap();
            let funding = &parts.3[3];
            let mut tx = Transaction::new(
                crate::constants::TX_VERSION,
                vec![TransactionInput::new(funding.0, vec![], 0, 1)],
                vec![TransactionOutput::new(funding.1.amount - 2_000_000, card_payout_spk(3))],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                payload,
            );
            super::super::t12_round_lane_e2e::sign_spend(&mut tx, funding.1.clone(), 3, node.config.params.storage_mass_parameter);
            let carrier = tx.id();
            let mut miner = new_miner_data();
            miner.extra_data = freeze_id.to_vec();
            let t = stable_panel::heartbeat_with_transactions(&mut node, miner, vec![tx]);
            // Only the preparation is fixture input on this separate receiver.
            // The original branch retains its native finality journal.
            let (_, prepared_state, prepared_delta) = prepared.as_ref().unwrap();
            let path = dir.path().join("native-tb1-close");
            node.api().checkpoint_database(&path);
            let receiver = stable_panel::reopen_checkpoint(&node.config, &path);
            let receiver_vp = receiver.virtual_processor();
            {
                let mut store = receiver_vp.palw_state_v2_store.write();
                store.set_delta_record_for_tests(parent, prepared_delta.clone()).unwrap();
                store.set_tip_for_tests(parent, prepared_state).unwrap();
            }
            let chain = super::super::t12_round_lane_e2e::t12_reopened_chain(
                receiver,
                &node.config,
                &node.bundle,
                t.header.timestamp,
                node.nonce,
            );
            let mut receiver = Rig::resumed(chain, &parts, node.wallets.clone(), node.nonce);
            stable_panel::arm(&mut receiver);
            let mut native = t.clone();
            native.header.palw_state_root = prepared_state.state_root();
            native.header.finalize();
            let close_daa = native.header.daa_score;
            let native = receiver.take(native, "EXEC close with a retained preparation").await;
            let native_hash = native.hash();
            let (_, state) = receiver.chain.tip_state();
            let receipt = state.tb1_exec_close_receipt(native_hash).expect("normal acceptance recorded the EXEC close");
            assert_eq!((receipt.preparation, receipt.freeze_id), (parent, freeze_id));
            let mut original_input = None;
            for (entry, context) in entries.iter().zip(&preimages) {
                if let Some(quote) = entry.terms.moe2_quote {
                    let slot = kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot {
                        registration: kaspa_consensus_core::palw_tb1::exec_registration::registration_key(context),
                        slot: entry.slot,
                        close: native_hash,
                        close_daa,
                        quote,
                    };
                    assert!(state.bond_budget().unwrap().claim_row(&slot.reservation_key()).is_none());
                    if native_court_expiry().is_none() || entry.slot == 9 {
                        original_input = Some((slot, context));
                    }
                }
            }
            let (slot, context) = original_input.unwrap();
            let readout = (native_computation_court_fixture() || native_court_expiry() == Some(CourtExpiry::Clear)).then(|| {
                assert!(full.is_none());
                let (artifact, norm) = exercise.as_ref().unwrap();
                (artifact, prediction::readout_metadata(*norm, b"unit scale"))
            });
            exercise_prepared_exec_certificate(
                &mut receiver,
                &native,
                &closure,
                &q,
                &keys,
                &dealers,
                &owner.signing_key,
                &slot,
                context,
                &inputs,
                std::env::var_os("MISAKA_PRIVATE_QF1_PUBLIC_SUPPLY").and(instance.as_ref()),
                (native_replay_fixture() || native_input_fault().is_some()).then(|| (&inputs, instance.as_ref().unwrap())),
                readout.as_ref().map(|(artifact, metadata)| (*artifact, metadata)),
            )
            .await;
            if native_certificate_fixture() {
                // The short pruning geometry is for the certificate-to-Court
                // branch. The separate holder and audit cases use their own run.
                return;
            }
            let close = node.take(t, "registered EXEC close").await;
            assert!(close.transactions.iter().any(|tx| tx.id() == carrier));
            let mut blocks = vec![RpcRawBlock::from(&close)];
            let mut funding = parts.3[0].clone();
            blocks.extend(offers::assign(&mut node, registered_quote.unwrap(), &mut funding).await);
            assert!(
                node.api()
                    .get_virtual_utxos(None, 1_000_000, false)
                    .iter()
                    .any(|(out, _)| { *out == kaspa_consensus_core::tx::TransactionOutpoint::new(carrier, 0) })
            );
            let assignment = node.chain.sink();
            while node.chain.daa_of(node.chain.sink()) < round.release_from_daa {
                assert!(blocks.len() < 120, "native release DAA did not advance");
                blocks.push(RpcRawBlock::from(&stable_panel::next(&mut node, 0).await));
            }
            serde_json::to_writer(File::create_new(dir.path().join(file)).unwrap(), &blocks).unwrap();
            (close.hash(), assignment)
        };
        let before = snapshot_of(&node).unwrap();
        let daa = node.chain.daa_of(before.generation);
        assert!((round.release_from_daa..round.deadline_exclusive_daa).contains(&daa));
        assert_eq!(before.generation, node.chain.sink());
        let api = node.api().as_ref();
        assert!(before.finalized.is_none());
        let ready = readiness_of(&node);
        assert_eq!(ready.stop, Some(kaspa_consensus_core::palw_native_settlement_v1::SettlementStopV1::FrontierNotCovered));
        let freeze = Tb1HolderFreeze::resolve(api, anchor, &closure, &q).unwrap();
        let closed_quote = inputs.read_closed_moe2_quote(api, anchor, &closure, &q, 9).unwrap();
        let long = inputs.read_closed_moe2_quote(api, anchor, &closure, &q, 10).unwrap();
        assert_eq!(long.terms(), long_terms.as_ref().unwrap().moe2_quote.unwrap());
        let original_deadline = qf1_terms.as_ref().unwrap().deadline_exclusive_daa;
        assert_eq!(long_terms.as_ref().unwrap().deadline_exclusive_daa, original_deadline);
        assert!(long.terms().deadline > original_deadline + node.bundle.state.window_court());
        let quote = closed_quote.terms();
        assert_eq!(Some(quote), registered_quote);
        assert!(inputs.read_closed_moe2_quote(api, anchor, &closure, &q, 7).is_err());
        assert!(inputs.read_closed_moe2_quote(api, parent, &closure, &q, 9).is_err());
        for row in &entries {
            let key = row.terms.registration_key(parent, &rounds, row.owner, 16).unwrap();
            peer_log!(
                "MOE2 allocation row pid={} rounds={} slot={} key={} reference={}",
                std::process::id(),
                Hash64::from_bytes(rounds.commitment()),
                row.slot,
                Hash64::from_bytes(key),
                Hash64::from_bytes(row.funding_ref)
            );
        }
        let original_state = quote_anchor_state.as_ref().unwrap();
        assert_eq!(original_state.state_root(), api.get_header(parent).unwrap().palw_state_root);
        let public_t12 = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let budget_preview = |config, state| inputs.preview_closed_moe2_budget(api, config, anchor, &closure, &q, state);
        assert!(budget_preview(&public_t12, &close_parent_state).is_err());
        assert!(budget_preview(&node.config.params, original_state).is_err());
        let full = budget_preview(&node.config.params, &close_parent_state).unwrap();
        assert_eq!(full.keys().copied().collect::<Vec<_>>(), [9, 10]);
        {
            let history = CandidateHistory { api, candidate: None };
            let batch_at = |candidate_parent, state| {
                ExecInputBatch::from_signed_at_parent(&history, candidate_parent, parent, state, &rounds, &entries, 4, 16)
            };
            assert!(batch_at(parent, &close_parent_state).is_err());
            assert!(batch_at(original_state.last_point().unwrap().block, original_state).is_err());
            let candidate_batch = batch_at(parent, original_state).unwrap();
            assert_eq!(candidate_batch.root(), inputs.root());
            {
                use kaspa_consensus_core::palw_tb1::exec_registration::{
                    ExecInputSetBinding, ExecRegistration, ExecRegistrationError, ExecRegistrationProfile, REGISTRATION_DOMAIN,
                    SignedExecRegistration, registration_key,
                };
                let preimages: Vec<_> =
                    entries.iter().map(|entry| entry.terms.registration_preimage(parent, &rounds, entry.owner, 16).unwrap()).collect();
                let rows: Vec<_> = entries
                    .iter()
                    .zip(&preimages)
                    .map(|(entry, context)| SignedExecRegistration {
                        context,
                        owner_signature: entry.signature,
                        slot: entry.slot,
                        funding_ref: entry.funding_ref,
                        quote_consent: entry.quote_consent,
                    })
                    .collect();
                let binding = ExecInputSetBinding {
                    preparation: parent,
                    qualified_rounds: Hash64::from_bytes(rounds.commitment()),
                    consumer_set_root: closure.consumer_set_root,
                };
                let funder = |quote: &kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote| {
                    original_state.bond(&quote.funding_bond).map(|row| row.pubkey.as_slice())
                };
                let decoded = binding.verify(&rows, 4, funder).unwrap();
                assert!(matches!(decoded[&9].profile, ExecRegistrationProfile::Qf1Local { .. }));
                assert_eq!(decoded[&9].quote, registered_quote);
                assert_eq!(decoded[&10].quote, long_terms.as_ref().unwrap().moe2_quote);
                use kaspa_consensus_core::palw_tb1::exec_close_carrier::{ExecCloseCarrier, ExecCloseCarrierError};
                let block = history.get_block(anchor).unwrap();
                let carrier = ExecCloseCarrier::from_block(&block, 4, node.config.params.max_block_mass as usize).unwrap();
                let from_body = carrier.verify(parent, block.header.blue_score, block.header.daa_score, freeze_id, funder).unwrap();
                assert_eq!(from_body[&9].quote, registered_quote);
                assert_eq!(from_body[&10].quote, decoded[&10].quote);
                assert!(matches!(
                    carrier.verify(parent, block.header.blue_score, block.header.daa_score, [0; 64], funder),
                    Err(ExecCloseCarrierError::Freeze)
                ));
                assert!(matches!(ExecCloseCarrier::from_block(&block, 2, usize::MAX), Err(ExecCloseCarrierError::Limit)));
                assert_eq!(block.transactions.len(), 2);
                peer_log!(
                    "TB1 EXEC carrier pid={} close={} transaction={} bytes={} slots={:?}",
                    std::process::id(),
                    block.hash(),
                    block.transactions[1].id(),
                    block.transactions[1].payload.len(),
                    from_body.keys().copied().collect::<Vec<_>>(),
                );
                let mut trailing = block.transactions[1].payload.clone();
                trailing.push(0);
                assert!(matches!(ExecCloseCarrier::decode(&trailing, 4, usize::MAX), Err(ExecCloseCarrierError::Encoding)));
                assert!(matches!(binding.verify(&rows[..2], 4, funder), Err(ExecRegistrationError::InputSetRoot)));
                let mut malleated = preimages[1].clone();
                malleated.push(0);
                let signature =
                    ml_dsa_87::sign(&owner.signing_key, &registration_key(&malleated), REGISTRATION_DOMAIN, [91; 32]).unwrap();
                assert!(matches!(ExecRegistration::verify(&malleated, &signature), Err(ExecRegistrationError::Encoding)));
            }
            use kaspa_consensus_core::palw_state_v2::apply_delta_v2;
            let params = &node.bundle.state;
            let (published, mut delta) = node.vp().palw_state_v2_store.read().delta_of(anchor).unwrap();
            let original_delta = borsh::to_vec(&delta).unwrap();
            use misaka_palw_remote::tb1_exposure::exec_input::moe2::read_moe2_exec_close_at_parent;
            let read = |preparation_state, rounds, max_records, max_tokens| {
                read_moe2_exec_close_at_parent(
                    &history,
                    &node.config.params,
                    &delta.point,
                    rounds,
                    &q,
                    &close_parent_state,
                    preparation_state,
                    max_records,
                    max_tokens,
                )
            };
            let body_close = read(original_state, &rounds, 4, 16).unwrap();
            assert_eq!(body_close.quoted_slots(), &[*closed_quote.exec_slot(), *long.exec_slot()]);
            use kaspa_consensus_core::palw_tb1::moe2_exec_close::verify_moe2_exec_close_candidate;
            let candidate = api.get_block(anchor).unwrap();
            let close_parent = close_parent_state.last_point().unwrap().block;
            let marker = node.vp().coinbase_manager.palw_coinbase_commitment(&candidate.transactions[0].payload).unwrap().unwrap();
            let history_before_candidate = CandidateHistory { api, candidate: Some(anchor) };
            let verify_candidate = |selected_parent, marker| {
                verify_moe2_exec_close_candidate(
                    &history_before_candidate,
                    &node.config.params,
                    &delta.point,
                    &candidate,
                    selected_parent,
                    |_, expected| Ok(expected == &marker),
                    &rounds,
                    &close_parent_state,
                    original_state,
                    4,
                    16,
                )
            };
            let pending = verify_candidate(close_parent, marker).unwrap();
            assert_eq!(pending.quoted_slots(), body_close.quoted_slots());
            use kaspa_consensus_core::{
                errors::block::RuleError,
                palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardReferenceError, Moe2AwardSource},
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::{HistoryUnavailable, StoreUnreadable},
                subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            };
            let checkpoint = dir.path().join("before-moe2-price-recovery");
            node.api().checkpoint_database(&checkpoint);
            let recovered = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
            let recovered_vp = recovered.virtual_processor();
            let mut carried_awards = Vec::new();
            for closed in [&closed_quote, &long] {
                let slot = closed.exec_slot();
                let reference = Moe2AwardReference::for_slot(Hash64::default(), [0; 32], slot);
                // Exercise the native history reader independently of admission:
                // these signed QF1 quotes do not create mining reservations.
                for selected_parent in [anchor, assignment] {
                    let (archived, price) =
                        node.vp().read_private_moe2_reserved_terms(selected_parent, Moe2AwardSource::archived(reference)).unwrap();
                    assert_eq!(archived, *slot);
                    assert_eq!(price, body_close.price_anchor(&history, selected_parent, slot).unwrap());
                    let (point, selected_state) = recovered_vp.palw_observer_state_at_cached_v1(selected_parent).unwrap();
                    assert_eq!(point, selected_parent);
                    let before = selected_state.state_root();
                    let (stored_slot, stored_price) =
                        recovered_vp.read_private_moe2_reserved_terms(selected_parent, Moe2AwardSource::archived(reference)).unwrap();
                    assert_eq!((stored_slot, stored_price), (archived, price));
                    let price_state = recovered_vp.restore_private_moe2_price_state(&selected_state, stored_price).unwrap();
                    assert_eq!(price_state.last_point(), original_state.last_point());
                    assert_eq!(price_state.state_root(), original_state.state_root());
                    assert_eq!(selected_state.state_root(), before);
                    assert!(matches!(
                        node.vp().restore_private_moe2_price_state(&close_parent_state, price),
                        Err(RuleError::LocalNativeStateContextUnavailable(StoreUnreadable))
                    ));
                }
                assert!(matches!(
                    node.vp().read_private_moe2_reserved_terms(close_parent, Moe2AwardSource::archived(reference)),
                    Err(RuleError::PrivateMoe2AwardMalformed(_))
                ));
                let entry = entries.iter().find(|entry| entry.slot == slot.slot).unwrap();
                let context = entry.terms.registration_preimage(parent, &rounds, entry.owner, 16).unwrap();
                let tx = |payload| {
                    kaspa_consensus_core::tx::Transaction::new(
                        crate::constants::TX_VERSION,
                        vec![],
                        vec![],
                        0,
                        SUBNETWORK_ID_PALW_LIFECYCLE,
                        0,
                        payload,
                    )
                };
                let carried = tx(reference.encode_with_registration(&context).unwrap());
                let source = Moe2AwardSource::from_transactions([&carried]).unwrap();
                assert_eq!(source.open_registration(slot.close_daa).unwrap(), Some((parent, *slot)));
                assert_eq!(source.open_registration(slot.close_daa + 1), Err(Moe2AwardReferenceError::Context));
                assert!(matches!(
                    recovered_vp.read_private_moe2_reserved_terms(close_parent, source),
                    Err(RuleError::PrivateMoe2AwardMalformed(_))
                ));
                assert_eq!(
                    Moe2AwardSource::from_transactions([&carried, &tx(reference.encode().to_vec())]),
                    Err(Moe2AwardReferenceError::Multiple),
                );
                let mut wrong_context = context;
                let last = wrong_context.last_mut().unwrap();
                *last ^= 1;
                let wrong = tx(reference.encode_with_registration(&wrong_context).unwrap());
                assert!(matches!(
                    recovered_vp.read_private_moe2_reserved_terms(assignment, Moe2AwardSource::from_transactions([&wrong]).unwrap()),
                    Err(RuleError::PrivateMoe2AwardMalformed(_))
                ));
                carried_awards.push((carried, *slot));
                for changed in [
                    Moe2AwardReference { reservation: Hash64::default(), ..reference },
                    Moe2AwardReference { slot: u64::MAX, ..reference },
                ] {
                    assert!(matches!(
                        node.vp().read_private_moe2_reserved_terms(anchor, Moe2AwardSource::archived(changed)),
                        Err(RuleError::LocalNativeStateContextUnavailable(StoreUnreadable))
                    ));
                }
            }
            // Remove the close body only in this disposable reopened copy.
            let mut prune = rocksdb::WriteBatch::default();
            recovered_vp.block_transactions_store.delete_batch(&mut prune, anchor).unwrap();
            recovered_vp.db.write(prune).unwrap();
            for (carrier, slot) in &carried_awards {
                let source = Moe2AwardSource::from_transactions([carrier]).unwrap();
                assert!(matches!(
                    recovered_vp.read_private_moe2_reserved_terms(assignment, Moe2AwardSource::archived(source.reference)),
                    Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))
                ));
                let (resolved, price) = recovered_vp.read_private_moe2_reserved_terms(assignment, source).unwrap();
                assert_eq!(resolved, *slot);
                assert_eq!(price, body_close.price_anchor(&history, assignment, slot).unwrap());
                let (_, selected_state) = recovered_vp.palw_observer_state_at_cached_v1(assignment).unwrap();
                assert_eq!(
                    recovered_vp.restore_private_moe2_price_state(&selected_state, price).unwrap().state_root(),
                    original_state.state_root()
                );
            }
            peer_log!("MOE2 preimage recovered pruned close pid={} slots={}", std::process::id(), carried_awards.len());
            peer_log!(
                "MOE2 recovered price state pid={} close={} anchor={} root={}",
                std::process::id(),
                anchor,
                original_state.last_point().unwrap().block,
                original_state.state_root()
            );
            peer_log!(
                "TB1 EXEC candidate pid={} close={} parent={} allocations={}",
                std::process::id(),
                pending.block(),
                close_parent,
                pending.quoted_slots().len(),
            );
            assert!(verify_candidate(close_parent, [0; 64]).err().unwrap().to_string().contains("does not commit"));
            assert!(verify_candidate(anchor, marker).err().unwrap().to_string().contains("close parent state"));
            assert!(pending.into_mining_reservation().unwrap_err().to_string().contains("local QF1 inference"));
            assert!(body_close.price_anchor(&history, anchor, closed_quote.exec_slot()).is_ok());
            assert!(body_close.price_anchor(&history, anchor, long.exec_slot()).is_ok());
            assert!(body_close.price_anchor(&history, parent, closed_quote.exec_slot()).is_err());
            let swapped = kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot {
                quote: long.terms(),
                ..*closed_quote.exec_slot()
            };
            assert!(body_close.price_anchor(&history, anchor, &swapped).is_err());
            assert!(read(&close_parent_state, &rounds, 4, 16).err().unwrap().to_string().contains("preparation state"));
            assert!(read(original_state, &other_rounds, 4, 16).err().unwrap().to_string().contains("differs from its preparation"));
            assert!(read(original_state, &rounds, 2, 16).err().unwrap().to_string().contains("Limit"));
            assert!(read(original_state, &rounds, 4, 0).err().unwrap().to_string().contains("registration history or policy"));
            assert!(body_close.into_mining_reservation().unwrap_err().to_string().contains("local QF1 inference"));
            let reserve = |state, delta: &mut kaspa_consensus_core::palw_state_v2::PalwStateDeltaV2| {
                candidate_batch.reserve_closed_moe2_budget(&history, &node.config.params, &closure, &q, state, original_state, delta)
            };
            let wrong_parent = reserve(original_state, &mut delta).unwrap_err();
            assert!(wrong_parent.to_string().contains("close parent state"));
            assert_eq!(borsh::to_vec(&delta).unwrap(), original_delta);
            let mut wrong_position = delta.clone();
            wrong_position.point.blue_score += 1;
            let wrong_position = reserve(&close_parent_state, &mut wrong_position).unwrap_err();
            assert!(wrong_position.to_string().contains("differs from close position"));
            let error = reserve(&close_parent_state, &mut delta).unwrap_err();
            assert!(error.to_string().contains("local QF1 inference cannot reserve a mining reward"));
            assert_eq!(borsh::to_vec(&delta).unwrap(), original_delta);
            let post = apply_delta_v2(&close_parent_state, &delta, params).unwrap();
            assert_eq!(post.state_root(), published);
            for closed in [&closed_quote, &long] {
                let slot = closed.exec_slot();
                assert_eq!(slot.close, anchor);
                assert!(post.bond_budget().unwrap().claim_row(&slot.reservation_key()).is_none());
            }
        }
        let long_source = full[&10].consent;
        assert_ne!(long_source, full[&9].consent);
        assert_eq!(long_source, Hash64::from_bytes(entries[2].funding_ref));
        assert_eq!(full[&10].minimum_liability_sompi, full[&9].minimum_liability_sompi);
        let funding = node.chain.tip_state().1;
        let assignment_row = funding.bond_budget().unwrap().assignment_row(&quote.funding_bond).unwrap();
        assert_eq!(
            assignment_row.pending.as_deref(),
            Some(&[(quote.model, u64::try_from(2 * full[&9].minimum_liability_sompi).unwrap())][..])
        );
        assert!(node.chain.daa_of(assignment) < round.release_from_daa);
        let value = full[&9];
        assert_eq!(value.consent, Hash64::from_bytes(entries[1].funding_ref));
        assert_eq!(value.reward_sompi, quote.limits.max_reward);
        let policy = &node.bundle.state.bond_budget().unwrap().policy;
        let export = |held| kaspa_consensus_core::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(policy, held);
        assert!(
            export(value.minimum_liability_sompi - 1) < value.reward_sompi
                && export(value.minimum_liability_sompi) >= value.reward_sompi
        );
        assert_eq!(value.collateral_sompi, close_parent_state.bond(&quote.funding_bond).unwrap().collateral);
        assert_ne!(value.consent, value.reservation_key);
        assert_eq!(value.reservation_key, closed_quote.exec_slot().reservation_key());
        assert_eq!(full[&10].reservation_key, long.exec_slot().reservation_key());
        assert!(close_parent_state.bond_budget().unwrap().claim_row(&value.reservation_key).is_none());
        assert!(quote.deadline < panel.release_from_daa);
        peer_log!(
            "MOE2 budget preview pid={} close={} parent_root={} slot=9 consent={} reservation={} collateral={} export_permille={} liability={} reward={} epoch={} panel_release={} bootstrap={} no_debit=true",
            std::process::id(),
            anchor,
            close_parent_state.state_root(),
            value.consent,
            value.reservation_key,
            value.collateral_sompi,
            policy.export_cap_permille,
            value.minimum_liability_sompi,
            value.reward_sompi,
            value.allocation_epoch,
            panel.release_from_daa,
            close_parent_state.bond_budget().unwrap().allocation_bootstrapping_v1()
        );
        let reward = quote.limits.max_reward;
        let split = closed_quote.preview(&node.config.params, original_state, reward).unwrap();
        let market = split.market.unwrap();
        assert_eq!((market.split.purchase, market.split.liquidity, market.split.workers), (reward * 3 / 10, reward / 5, reward / 2));
        assert_eq!((split.miner, split.panel_pool, market.retired_units), (reward * 4 / 10, reward / 10, 1));
        let (_, close_state) = node.chain.tip_state();
        assert!(closed_quote.preview(&node.config.params, &close_state, reward).is_err());
        assert!(closed_quote.preview(&node.config.params, original_state, reward + 1).is_err());
        assert_eq!(original_state.model_market(&quote.model), close_state.model_market(&quote.model));
        assert_eq!(
            original_state.bond_budget().unwrap().bond_row(&quote.funding_bond),
            close_state.bond_budget().unwrap().bond_row(&quote.funding_bond)
        );
        let before_market = original_state.model_market(&quote.model).unwrap();
        peer_log!(
            "MOE2 curve pid={} virtual={} reserve={} inventory={} purchased={} locked={}",
            std::process::id(),
            before_market.virtual_sompi,
            before_market.msk_reserve,
            before_market.position_units,
            market.purchased_units,
            market.liquidity_units
        );
        peer_log!(
            "MOE2 anchor preview pid={} parent_root={} buy={} lp={} burn={} miner={} panel={} original_bond_and_market_unchanged=true",
            std::process::id(),
            original_state.state_root(),
            market.split.purchase,
            market.split.liquidity,
            market.retired_units,
            split.miner,
            split.panel_pool
        );
        peer_log!(
            "MOE2 closed quote pid={} class={} preparation={} close={} quote_anchor={} deadline={} max_reward={} min_out={} consent={} no_debit=true",
            std::process::id(),
            quote.model,
            parent,
            anchor,
            quote.quote_anchor,
            quote.deadline,
            quote.limits.max_reward,
            quote.limits.min_out,
            Hash64::from_bytes(entries[1].funding_ref)
        );
        assert!(node.chain.tip_state().1.bond_budget().unwrap().claim_row(&Hash64::from_bytes(entries[1].funding_ref)).is_none());
        let err = inputs.observe(api, anchor, &closure, &q).err().expect("publication must wait for certified history");
        assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
        let values = dealers.map(|d| (d, field(10 + d + slot + 1)));
        let row = Tb1HolderRelease {
            context: Tb1ReleaseContext { round_ref, qual_root: q.root(), freeze_id },
            holder_slot: slot,
            shares: &values,
        };
        Tb1ExposureJournal::provision(dir.path(), round_ref, &public[slot], slot as u32).unwrap();
        let mut journal = Tb1ExposureJournal::resume(dir.path(), round_ref, &public[slot], slot as u32).unwrap();
        let signing = journal.reserve_signing_message(api, freeze, &q, &row, 2048).unwrap_err();
        assert_eq!(signing.kind(), std::io::ErrorKind::WouldBlock);
        let observation = (model_block, parent, anchor, before.generation);
        peer_log!(
            "TB1 pending registered freeze pid={} slot={} registration={} preparation={} close={} generation={} daa={} from={} deadline={} publication={:?} signing={:?}",
            std::process::id(),
            slot,
            observation.0,
            parent,
            anchor,
            before.generation,
            daa,
            round.release_from_daa,
            round.deadline_exclusive_daa,
            err.kind(),
            signing.kind()
        );
        let mut parent_socket = child_dir.as_ref().map(|_| UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap()));
        let mut peers = Vec::new();
        if let Some(s) = &mut parent_socket {
            send(s, &observation);
        } else {
            peers.extend((1..3).map(|i| child_reader(dir.path(), i, true, true)));
            for (_, s) in &mut peers {
                assert_eq!(receive::<(Hash64, Hash64, Hash64, Hash64)>(s), observation);
            }
        }
        model_audit::registered_cut(
            &mut node,
            &mut parent_socket,
            &mut peers,
            dir.path(),
            child_dir.as_deref(),
            slot,
            roster,
            &keys,
            instance.as_ref().unwrap().identity(),
            round,
            &q,
        )
        .await;
        offers::observe(&node, original_state, &closed_quote, &long, assignment, panel.release_from_daa, long_source);
        if std::env::var_os("MISAKA_PRIVATE_MOE2_SEASON").is_some() {
            offers::season(&mut node, &mut parent_socket, &mut peers, original_state, &long, full[&10]).await;
        }
        for (child, _) in &mut peers {
            assert!(child.wait().unwrap().success());
        }
        return;
    }
    let (prefix, work, tip) = if let Some(dir) = &child_dir {
        let raw: [RpcRawBlock; 6] = serde_json::from_reader(File::open(dir.join("blocks.json")).unwrap()).unwrap();
        let [close, e1, e7, e2, work, tip] = raw.map(|r| Block::try_from(r).unwrap());
        let prefix = vec![close, e1, e7, e2];
        for block in &prefix {
            stable_panel::arrive(&mut node, block.clone(), "recorded close prefix").await;
        }
        let close = &prefix[0];
        plant_frontier(&node, close.header.blue_score, close.hash());
        stable_panel::arrive(&mut node, work.clone(), "recorded work").await;
        place_maturing_fact(&node, &work, 10, 0);
        node.vp().pruning_point_store.write().set(close.hash(), 1).unwrap();
        stable_panel::arrive(&mut node, tip.clone(), "recorded settlement tip").await;
        (prefix, work, tip)
    } else {
        // A close carrying an attempt opens a claim and cannot finalize before its lifecycle closes.
        let mut miner = new_miner_data();
        miner.extra_data = freeze_id.to_vec();
        let close = stable_panel::heartbeat(&mut node, miner);
        let close = node.take(close, "committed TB1 close").await;
        let mut prefix = vec![close];
        for card in [0, 7, 1] {
            prefix.push(stable_panel::next(&mut node, card).await);
        }
        let close = &prefix[0];
        plant_frontier(&node, close.header.blue_score, close.hash());
        let work = stable_panel::next(&mut node, 2).await;
        place_maturing_fact(&node, &work, 10, 0);
        node.vp().pruning_point_store.write().set(close.hash(), 1).unwrap();
        let tip = stable_panel::next(&mut node, 3).await;
        (prefix, work, tip)
    };
    let anchor = prefix[0].hash();
    let before = snapshot_of(&node).unwrap();
    assert_eq!(before.generation, tip.hash());
    assert_eq!(before.finalized, Some(anchor), "{}", serde_json::to_string(&readiness_of(&node)).unwrap());
    if stable {
        let start = tip.header.daa_score;
        if let Some(path) = &child_dir {
            let blocks: Vec<RpcRawBlock> =
                serde_json::from_reader(File::open(path.join("exec-release-window.json")).unwrap()).unwrap();
            for raw in blocks {
                stable_panel::arrive(&mut node, Block::try_from(raw).unwrap(), "wait for EXEC DAA").await;
            }
        } else {
            let mut blocks = vec![];
            while node.chain.daa_of(node.chain.sink()) < round.release_from_daa {
                assert!(blocks.len() < 120, "EXEC DAA did not progress from {start}");
                blocks.push(RpcRawBlock::from(&stable_panel::next(&mut node, 0).await));
            }
            serde_json::to_writer(File::create_new(dir.path().join("exec-release-window.json")).unwrap(), &blocks).unwrap();
        }
        peer_log!(
            "TB1 EXEC window pid={} first_daa={} release_daa={} observed_daa={}",
            std::process::id(),
            start,
            round.release_from_daa,
            node.chain.daa_of(node.chain.sink())
        );
    }
    let context = Tb1ReleaseContext { round_ref, qual_root: q.root(), freeze_id };
    let api = node.api().as_ref();
    let recover_intake = stable
        && qf1.is_some()
        && std::env::var_os("MISAKA_PRIVATE_QF1_NO_DISPUTE").is_some()
        && std::env::var_os("MISAKA_PRIVATE_QF1_CHECKPOINT_REPLAY").is_some()
        && std::env::var_os("MISAKA_PRIVATE_COLD_PANEL_WRITE").is_none();
    if recover_intake {
        node.api().checkpoint_database(&dir.path().join("before-exec-release"));
    }
    let jobs = inputs.observe(api, anchor, &closure, &q).unwrap();
    let gate = jobs.publication_gate();
    let observed_settlement = api.get_native_settlement_snapshot().unwrap().unwrap();
    let freeze = gate.holder_freeze();
    let mut other_chain = round.chain_id;
    other_chain[0] ^= 1;
    assert!(!api.palw_coinbase_commits_to(other_chain, anchor, &freeze_id).unwrap());
    for changed in [
        Tb1MiningClosure { consumer_set_root: [65; 64], ..closure },
        Tb1MiningClosure { policy_root: [65; 64], ..closure },
        Tb1MiningClosure { round: Tb1MiningRound { purpose: Tb1MiningPurpose::Panel, ..round }, ..closure },
        Tb1MiningClosure { round: Tb1MiningRound { deadline_exclusive_daa: round.deadline_exclusive_daa + 1, ..round }, ..closure },
    ] {
        assert!(Tb1HolderFreeze::resolve(api, anchor, &changed, &q).is_err());
    }
    assert!(Tb1HolderFreeze::resolve(api, tip.hash(), &closure, &q).is_err());
    let shares = |slot: usize| dealers.map(|d| (d, field(10 + d + slot + 1)));
    let values = shares(slot);
    Tb1ExposureJournal::provision(dir.path(), round_ref, &public[slot], slot as u32).unwrap();
    let mut journal = Tb1ExposureJournal::resume(dir.path(), round_ref, &public[slot], slot as u32).unwrap();
    let packet = journal.sign_release_packet(api, freeze, &q, &values, LIMITS.message_bytes, &keys[slot], [71; 32]).unwrap();
    peer_log!(
        "TB1 native acceptance pid {}, slot {slot}, anchor {anchor}, sink {}, qualification {}",
        std::process::id(),
        before.generation,
        Hash64::from_bytes(q.root())
    );
    let mut peers = Vec::new();
    let mut parent_socket = None;
    let (records, batch, certificate) = if child_dir.is_some() {
        let mut socket = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap());
        send(&mut socket, &packet);
        let publication: Publication = receive(&mut socket);
        let batch = Block::try_from(publication.batch).unwrap();
        let certificate = Block::try_from(publication.certificate).unwrap();
        stable_panel::arrive(&mut node, batch.clone(), "native signed batch").await;
        parent_socket = Some(socket);
        (publication.rows, batch, certificate)
    } else {
        let raw: Vec<_> = prefix.iter().chain([&work, &tip]).map(RpcRawBlock::from).collect();
        serde_json::to_writer(File::create_new(dir.path().join("blocks.json")).unwrap(), &raw).unwrap();
        peers.extend((1..3).map(|s| child_reader(dir.path(), s, stable, false)));
        let mut packets = vec![packet];
        packets.extend(peers.iter_mut().map(|(_, s)| receive::<Vec<u8>>(s)));
        let carrier = freeze.prepare_holder_batch(&packets, &q, LIMITS).unwrap();
        let records: Vec<_> = packets.iter().map(|packet| ReleaseRecord::from_packet(packet, freeze, &q)).collect();
        let decoded: Vec<_> = records.iter().map(ReleaseRecord::decode).collect();
        let rows = views(&decoded, context);
        let miner = MinerData::new(card_payout_spk(4), carrier.commitment.to_vec());
        let template = if stable {
            stable_panel::evidence_template(&mut node, miner, carrier.payload)
        } else {
            stable_panel::carrier(&mut node, 4, miner)
        };
        let batch = node.take(template, "TB1 signed batch").await;
        let marker = if stable {
            gate.propose_published(node.api().as_ref(), batch.hash(), &q, LIMITS).unwrap()
        } else {
            gate.propose(node.api().as_ref(), batch.hash(), &rows, &q, LIMITS).unwrap()
        };
        assert!(gate.read_seed(node.api().as_ref(), batch.hash(), batch.hash(), &rows, &q, LIMITS).is_err());
        let miner = MinerData::new(card_payout_spk(5), marker.to_vec());
        let template = stable_panel::carrier(&mut node, 5, miner);
        let certificate = template.to_immutable();
        let publication = Publication { batch: (&batch).into(), certificate: (&certificate).into(), rows: records };
        for (_, socket) in &mut peers {
            send(socket, &publication);
        }
        (publication.rows, batch, certificate)
    };
    let decoded: Vec<_> = records.iter().map(ReleaseRecord::decode).collect();
    let mut rows = views(&decoded, context);
    assert_eq!(node.chain.sink(), batch.hash());
    let batch_settlement = node.api().get_native_settlement_snapshot().unwrap().unwrap();
    let candidate_seed = if stable {
        let history = CandidateHistory { api: node.api().as_ref(), candidate: Some(certificate.hash()) };
        let branch = kaspa_consensus_core::palw_tb1::publication::BranchPublicationGate::observe(
            &history,
            anchor,
            &closure,
            &q,
            &observed_settlement,
        )
        .unwrap();
        Some(
            branch
                .verify_published_candidate(&history, batch.hash(), &batch_settlement, batch.hash(), &certificate, &q, LIMITS)
                .unwrap()
                .seed(),
        )
    } else {
        None
    };
    stable_panel::arrive(&mut node, certificate.clone(), "native TB1 certificate").await;
    assert_eq!(node.chain.sink(), certificate.hash());
    let api = node.api().as_ref();
    let seed = gate.read_seed(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS).unwrap();
    if stable {
        use kaspa_consensus_core::palw_tb1::release_batch_carrier::{ReleaseBatchCarrierError, decode_release_batch};
        assert_eq!(gate.read_published_seed(api, batch.hash(), certificate.hash(), &q, LIMITS).unwrap(), seed);
        assert_eq!(candidate_seed, Some(seed));
        let mut payload = release_batch_payload(&rows, LIMITS).unwrap();
        assert!(matches!(decode_release_batch(&payload, rows.len() - 1, LIMITS.message_bytes), Err(ReleaseBatchCarrierError::Limit)));
        assert!(matches!(decode_release_batch(&payload, LIMITS.records, 1), Err(ReleaseBatchCarrierError::Limit)));
        payload.push(0);
        assert!(matches!(
            decode_release_batch(&payload, LIMITS.records, LIMITS.message_bytes),
            Err(ReleaseBatchCarrierError::Encoding)
        ));
        payload.truncate(payload.len() - 2);
        assert!(matches!(
            decode_release_batch(&payload, LIMITS.records, LIMITS.message_bytes),
            Err(ReleaseBatchCarrierError::Encoding)
        ));
    }
    assert!(gate.read_seed(api, batch.hash(), certificate.hash(), &rows[..2], &q, LIMITS).is_err());
    rows.swap(0, 1);
    assert!(gate.read_seed(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS).is_err());
    rows.swap(0, 1);
    peer_log!(
        "TB1 publication pid {} batch {} certificate {} seed {}",
        std::process::id(),
        batch.hash(),
        certificate.hash(),
        faster_hex::hex_string(seed.as_bytes())
    );
    let request = if stable {
        jobs.derive_published(api, 7, batch.hash(), certificate.hash(), &q, LIMITS).unwrap()
    } else {
        jobs.derive(api, 7, batch.hash(), certificate.hash(), &rows, &q, LIMITS).unwrap()
    };
    assert_eq!(request.registration_key(), &key);
    assert_eq!(request.tokens().len(), 38);
    assert_eq!(&request.tokens()[35..], terms.job_tokens);
    assert!(jobs.derive(api, 8, batch.hash(), certificate.hash(), &rows, &q, LIMITS).is_err());
    let mut retained_qf1 = None;
    if let Some(terms) = &qf1_terms {
        let r = if stable {
            jobs.derive_published(api, 9, batch.hash(), certificate.hash(), &q, LIMITS).unwrap()
        } else {
            jobs.derive(api, 9, batch.hash(), certificate.hash(), &rows, &q, LIMITS).unwrap()
        };
        let settlement = api.get_native_settlement_snapshot().unwrap().unwrap();
        let history = CandidateHistory { api, candidate: None };
        let restore_gate = |snapshot: &NativeSettlementSnapshotV1| {
            kaspa_consensus_core::palw_tb1::publication::BranchPublicationGate::observe(&history, anchor, &closure, &q, snapshot)
        };
        let restored = restore_gate(&observed_settlement).unwrap();
        assert_eq!(
            restored
                .read_seed_at_parent(&history, certificate.hash(), &settlement, batch.hash(), certificate.hash(), &rows, &q, LIMITS)
                .unwrap(),
            seed
        );
        if stable {
            assert_eq!(
                restored
                    .read_published_seed_at_parent(
                        &history,
                        certificate.hash(),
                        &settlement,
                        batch.hash(),
                        certificate.hash(),
                        &q,
                        LIMITS
                    )
                    .unwrap(),
                seed
            );
        }
        assert!(
            restore_gate(&settlement)
                .unwrap()
                .read_seed_at_parent(&history, certificate.hash(), &settlement, batch.hash(), certificate.hash(), &rows, &q, LIMITS)
                .is_err()
        );
        let read_at = |parent, snapshot: &NativeSettlementSnapshotV1| {
            jobs.derive_recorded_at_parent(&history, parent, snapshot, 9, batch.hash(), certificate.hash(), &rows, &q, LIMITS)
        };
        let branch_input = read_at(certificate.hash(), &settlement).unwrap();
        assert_eq!(branch_input.derived().attempt(), r.attempt());
        assert_eq!(branch_input.derived().registration_key(), r.registration_key());
        assert_eq!(branch_input.derived().tokens(), r.tokens());
        assert!(read_at(batch.hash(), &settlement).is_err());
        for finalized in [None, Some(genesis)] {
            let invalid = NativeSettlementSnapshotV1 { finalized, ..settlement.clone() };
            assert!(read_at(certificate.hash(), &invalid).is_err());
        }
        assert_eq!(r.registration_key(), &terms.registration_key(parent, &rounds, &owner.verification_key, 16).unwrap());
        assert_ne!(r.attempt(), request.attempt());
        // One write keeps the record intact when all three processes report at once.
        let line =
            format!("QF1 input pid={} attempt={} tokens={:?}\n", std::process::id(), faster_hex::hex_string(r.attempt()), r.tokens());
        std::io::stderr().lock().write_all(line.as_bytes()).unwrap();
        if let Some(path) = std::env::var_os("MISAKA_PRIVATE_QF1_EMBEDDING") {
            embedding::check_input(Path::new(&path), r.tokens());
        }
        let bound = instance.as_ref().unwrap();
        let (artifact, norm) = exercise.as_ref().unwrap();
        let substituted = prediction::bind_scale(artifact, *norm, b"other scale");
        assert!(matches!(r.replay_qf1_local(api, &substituted), Err(e) if e.contains("owner-signed registration")));
        let work = r.qf1_computational_work_key(api, bound).unwrap();
        assert!(r.qf1_computational_work_key(api, &substituted).is_err());
        assert!(request.qf1_computational_work_key(api, bound).is_err());
        if full.is_none() {
            assert_ne!(bound.identity().descriptor, substituted.identity().descriptor);
            let limit = r.terms().decode_tokens;
            assert_eq!(substituted.computational_work_key(r.tokens(), limit).unwrap(), work);
            assert_ne!(bound.computational_work_key(r.tokens(), limit + 1).unwrap(), work);
            let mut different = r.tokens().to_vec();
            different[0] = 0;
            assert_ne!(bound.computational_work_key(&different, limit).unwrap(), work);
        }
        peer_log!("QF1 numerical work key pid={} key={work}", std::process::id());
        assert!(request.replay_qf1_local(api, bound).is_err());
        let (replay, opened) = if let Some(s) = parent_socket.as_mut() {
            let declared = receive::<u32>(s);
            let opened = if slot == 1 {
                64
            } else {
                bound.trace_leaf_count(r.tokens().len().try_into().unwrap(), declared, terms.max_leaves).unwrap() - 1
            };
            (r.replay_qf1_original(api, bound, declared, Some(opened)).unwrap(), opened)
        } else {
            let replay = r.produce_qf1_original(api, bound, Some(0)).unwrap();
            let t = replay.trace().answer.tokens.len() as u32;
            for (_, s) in &mut peers {
                send(s, &t);
            }
            peer_log!("QF1 one-pass producer pid={} attempt={} length={}", std::process::id(), faster_hex::hex_string(r.attempt()), t);
            (replay, 0)
        };
        let answer = &replay.trace().answer;
        if full.is_none() {
            prediction::check(r.tokens(), terms.decode_tokens, answer);
            assert_eq!(answer.tokens, [7, 151643]);
        }
        let (body, sig, stop_material, end_material, payload) = if let Some(s) = parent_socket.as_mut() {
            let (body, bytes, stop, end) =
                receive::<(misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody, Vec<u8>, Vec<u8>, Vec<u8>)>(s);
            (body, ml_dsa_87::MLDSA87Signature::new(bytes.as_slice().try_into().unwrap()), stop, end, Vec::new())
        } else {
            let mut body = replay.body();
            if inconsistent_readout_fixture() {
                use kaspa_consensus_core::palw_qf1::{TreeKind, TreeRoot, ticket};
                // Negative control: the signed readout commits zero while the
                // published terminal records still contain the real execution.
                assert_ne!(replay.trace().answer.z, [0; 64]);
                let mut roots = replay.trace().roots;
                roots[2] = TreeRoot::build(*r.attempt(), TreeKind::Readout, std::iter::once([0u8; 64].as_slice()), 1).unwrap();
                body.roots[2] = Hash64::from_bytes(roots[2].digest);
                body.ticket = ticket(roots.each_ref()).unwrap();
            }
            let id = body.signing_id(&r);
            let sig = ml_dsa_87::sign(
                &owner.signing_key,
                id.as_byte_slice(),
                misaka_palw_remote::tb1_exposure::exec_input::LOCAL_ORIGINAL_DOMAIN,
                [94; 32],
            )
            .unwrap();
            let stop = replay.stop_witness().unwrap().encode();
            let end = replay.end_disclosure().unwrap();
            let payload = if inconsistent_readout_fixture() {
                body.publication_payload(&sig)
            } else {
                let conflict = kaspa_database::utils::get_kaspa_tempdir();
                let dest = conflict.path().join(format!("{id}.end"));
                std::fs::write(&dest, b"older conflicting file").unwrap();
                assert_eq!(
                    replay.retained_publication(api, &sig, conflict.path()).unwrap_err().kind(),
                    std::io::ErrorKind::InvalidData
                );
                assert_eq!(std::fs::read(dest).unwrap(), b"older conflicting file");
                let payload = replay.retained_publication(api, &sig, dir.path()).unwrap();
                assert_eq!(std::fs::read(dir.path().join(format!("{id}.end"))).unwrap(), end);
                payload
            };
            for (_, s) in &mut peers {
                send(s, &(&body, sig.as_slice().to_vec(), &stop, &end));
            }
            (body, sig, stop, end, payload)
        };
        assert!(r.verify_qf1_stop_disclosure(api, &body, &sig, &[]).is_err());
        assert!(r.verify_qf1_end_disclosure(api, &body, &sig, &[]).is_err());
        let (end_original, end_disposition) = r.retain_qf1_end_disclosure(api, &body, &sig, &end_material, dir.path()).unwrap();
        let (original, disposition) = r.verify_qf1_stop_disclosure(api, &body, &sig, &stop_material).unwrap();
        // Preserve what the owner committed before comparing it to this peer's inference.
        assert_eq!(original, end_original);
        assert_eq!(std::fs::read(dir.path().join(format!("{original}.end"))).unwrap(), end_material);
        {
            let mut file = File::create_new(dir.path().join(format!("{original}.stop"))).unwrap();
            file.write_all(&stop_material).unwrap();
            file.sync_all().unwrap();
        }
        File::open(dir.path()).unwrap().sync_all().unwrap();
        peer_log!("QF1 retained Stop pid={} original={} bytes={}", std::process::id(), original, stop_material.len());
        peer_log!("QF1 retained End pid={} original={} bytes={}", std::process::id(), original, end_material.len());
        use misaka_palw_remote::tb1_exposure::exec_input::stop_case::StopOutcome;
        assert_eq!(disposition, StopOutcome::ChallengeNotEstablished);
        if inconsistent_readout_fixture() {
            assert_eq!(end_disposition, StopOutcome::ComputationRefuted);
            assert!(replay.verify(api, &body, &sig).unwrap_err().to_string().contains("different replayed"));
        } else {
            assert_eq!(end_disposition, StopOutcome::ChallengeNotEstablished);
            replay.verify(api, &body, &sig).unwrap();
        }
        let mut changed = body.clone();
        changed.roots[3] = Hash64::from_u64_word(1);
        assert!(replay.verify(api, &changed, &sig).is_err());
        assert!(r.verify_qf1_body(api, &changed, &sig).is_err());
        assert!(replay.verify(api, &body, &owner_sig).is_err());
        assert!(r.read_qf1_original(api, certificate.hash(), &body, &sig).is_err());
        let trace = replay.trace();
        let opening = trace.opening.as_ref().unwrap();
        assert!(trace.roots[3].verify_opening(opened, &opening.record, &opening.siblings));
        assert!(!trace.roots[3].verify_opening(opened, b"wrong", &opening.siblings));
        let mut signed_ticket = [0u8; 33];
        signed_ticket[1..].copy_from_slice(&body.ticket);
        let observed = serde_json::json!({ "pid":std::process::id(),"original":original,"roots":body.roots,
            "counts":body.counts,"ticket":faster_hex::hex_string(&body.ticket),
            "target":faster_hex::hex_string(&terms.target),"ticket_meets_target":signed_ticket < terms.target});
        let witness = serde_json::json!({"pid":std::process::id(),"index":opened,"record":faster_hex::hex_string(&opening.record),
            "siblings":opening.siblings.iter().map(|h|Hash64::from_bytes(*h)).collect::<Vec<_>>()});
        for line in [format!("QF1 original {observed}\n"), format!("QF1 disclosure {witness}\n")] {
            std::io::stderr().lock().write_all(line.as_bytes()).unwrap();
        }
        let report = (answer.tokens.clone(), answer.processed_positions, Hash64::from_bytes(answer.z));
        let line = format!(
            "QF1 fixture pid={} class={} descriptor={} positions={} tokens={:?} stop={:?} z={}\n",
            std::process::id(),
            bound.identity().class,
            bound.identity().descriptor,
            report.1,
            report.0,
            answer.stop,
            report.2
        );
        std::io::stderr().lock().write_all(line.as_bytes()).unwrap();
        if let Some(socket) = parent_socket.as_mut() {
            send(socket, &report);
            send(socket, &r.tokens());
        }
        for (_, socket) in &mut peers {
            assert_eq!(receive::<(Vec<u32>, u32, Hash64)>(socket), report);
            assert_eq!(receive::<Vec<u32>>(socket), r.tokens());
        }
        retained_qf1 = Some((r, body, sig, original, payload));
    }
    let ids = request.tokens().to_vec();
    peer_log!(
        "TB1 EXEC input pid {} slot 7 attempt {} tokens {:?}",
        std::process::id(),
        faster_hex::hex_string(request.attempt()),
        ids
    );
    if let Some(socket) = parent_socket.as_mut() {
        socket.write_all(seed.as_bytes()).unwrap();
    }
    if stable {
        for (_, socket) in &mut peers {
            let mut bytes = [0; 32];
            socket.read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, seed.as_bytes());
        }
    }
    let execution = std::env::var_os("MISAKA_PRIVATE_TB1_TIR_ARTIFACT").map(|path| exec_input::infer(api, Path::new(&path), &request));
    if let Some(run) = &execution {
        peer_log!("TB1 TIR inference pid {} {}", std::process::id(), serde_json::to_string(run).unwrap());
    }
    let original_receipt = if let Some((r, body, sig, id, payload)) = &retained_qf1 {
        let certificate_settlement = api.get_native_settlement_snapshot().unwrap().unwrap();
        let block = if !stable {
            local_carrier(&mut node, &mut parent_socket, &mut peers, 6, id.as_bytes(), "local Original receipt").await
        } else {
            local_evidence_carrier(
                &mut node,
                &mut parent_socket,
                &mut peers,
                6,
                id.as_bytes(),
                payload.clone(),
                "QF1 Original publication",
            )
            .await
        };
        assert_eq!(r.read_qf1_original(node.api().as_ref(), block.hash(), body, sig).unwrap(), *id);
        let api = node.api().as_ref();
        let history = CandidateHistory { api, candidate: None };
        let receipt_settlement = api.get_native_settlement_snapshot().unwrap().unwrap();
        let recorded_input = |parent, settlement: &NativeSettlementSnapshotV1| {
            jobs.derive_recorded_at_parent(&history, parent, settlement, 9, batch.hash(), certificate.hash(), &rows, &q, LIMITS)
                .unwrap()
        };
        let bound_instance = instance.as_ref().unwrap();
        let recorded = recorded_input(block.hash(), &receipt_settlement);
        assert_eq!(recorded.parent(), block.hash());
        let execution = recorded.read_qf1_execution(&history, block.hash(), body, sig, bound_instance).unwrap();
        assert_eq!((execution.original(), execution.original_block()), (*id, block.hash()));
        assert_eq!((execution.parent(), execution.ticket()), (block.hash(), &body.ticket));
        assert_eq!(execution.work(), r.qf1_computational_work_key(api, bound_instance).unwrap());
        let mut ticket = [0u8; 33];
        ticket[1..].copy_from_slice(&body.ticket);
        assert_eq!(execution.ticket_meets_target(), ticket < r.terms().target);
        assert_eq!(execution.attempt(), r.attempt());
        if stable {
            use kaspa_consensus_core::palw_tb1::qf1_original_carrier::{Qf1OriginalCarrier, Qf1OriginalCarrierError};
            let carrier = Qf1OriginalCarrier::from_block(&block).unwrap();
            assert_eq!(carrier.signature.as_slice(), sig.as_slice());
            let mut payload = carrier.encode();
            let transaction = block.transactions.iter().find(|tx| tx.payload == payload).unwrap();
            let mut duplicate = block.transactions.to_vec();
            duplicate.push(transaction.clone());
            assert!(matches!(
                Qf1OriginalCarrier::from_block(&Block::new((*block.header).clone(), duplicate)),
                Err(Qf1OriginalCarrierError::Multiple)
            ));
            payload.push(0);
            assert!(matches!(Qf1OriginalCarrier::decode(&payload), Err(Qf1OriginalCarrierError::Encoding)));
            payload.truncate(payload.len() - 2);
            assert!(matches!(Qf1OriginalCarrier::decode(&payload), Err(Qf1OriginalCarrierError::Encoding)));
            let checkpoint = dir.path().join("published-original");
            node.api().checkpoint_database(&checkpoint);
            let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
            let cold_history = CandidateHistory { api: cold.as_ref(), candidate: None };
            let stored_input = jobs
                .derive_published_at_parent(
                    &cold_history,
                    block.hash(),
                    &receipt_settlement,
                    9,
                    batch.hash(),
                    certificate.hash(),
                    &q,
                    LIMITS,
                )
                .unwrap();
            assert_eq!(stored_input.derived().tokens(), r.tokens());
            assert_eq!(stored_input.derived().attempt(), r.attempt());
            let published = stored_input.read_qf1_execution_from_block(&cold_history, block.hash(), *id, bound_instance).unwrap();
            assert_eq!((published.original(), published.original_block()), (execution.original(), execution.original_block()));
            assert_eq!(
                (published.work(), published.attempt(), published.ticket()),
                (execution.work(), execution.attempt(), execution.ticket())
            );
            assert_eq!(published.ticket_meets_target(), execution.ticket_meets_target());
            assert!(recorded.read_qf1_execution_from_block(&cold_history, block.hash(), Hash64::default(), bound_instance).is_err());
            assert!(recorded.read_qf1_execution_from_block(&cold_history, certificate.hash(), *id, bound_instance).is_err());
            assert!(
                recorded_input(certificate.hash(), &certificate_settlement)
                    .read_qf1_execution_from_block(&cold_history, block.hash(), *id, bound_instance)
                    .is_err()
            );
            assert!(
                jobs.derive_published_at_parent(
                    &cold_history,
                    certificate.hash(),
                    &certificate_settlement,
                    9,
                    certificate.hash(),
                    certificate.hash(),
                    &q,
                    LIMITS,
                )
                .is_err()
            );
            assert!(
                jobs.derive_published_at_parent(
                    &cold_history,
                    batch.hash(),
                    &batch_settlement,
                    9,
                    batch.hash(),
                    certificate.hash(),
                    &q,
                    LIMITS,
                )
                .is_err()
            );
            peer_log!(
                "TB1 retained EXEC batch pid={} publication={} certificate={} seed={}",
                std::process::id(),
                batch.hash(),
                certificate.hash(),
                faster_hex::hex_string(seed.as_bytes())
            );
            peer_log!(
                "QF1 published Original pid={} block={} original={} work={}",
                std::process::id(),
                block.hash(),
                id,
                published.work()
            );
        }
        assert!(recorded.read_qf1_execution(&history, block.hash(), body, &owner_sig, bound_instance).is_err());
        let (artifact, norm) = exercise.as_ref().unwrap();
        let wrong_model = prediction::bind_scale(artifact, *norm, b"branch read substitute");
        assert!(recorded.read_qf1_execution(&history, block.hash(), body, sig, &wrong_model).is_err());
        assert!(
            recorded_input(certificate.hash(), &certificate_settlement)
                .read_qf1_execution(&history, block.hash(), body, sig, bound_instance)
                .is_err()
        );
        peer_log!("QF1 branch execution pid={} original={} work={}", std::process::id(), id, execution.work());
        peer_log!("QF1 receipt pid={} block={} original={}", std::process::id(), block.hash(), id);
        use misaka_palw_remote::tb1_exposure::exec_input::panel_cut::{
            LocalPanelInputs, LocalSubmission, PublishedLocalSubmission, RecordedLocalSubmission,
        };
        let actors = stable.then(|| stable_panel::Actors::enroll(&mut parent_socket, &mut peers));
        let candidates = actors.as_ref().map_or_else(
            || vec![(Hash64::from_u64_word(1), 1), (Hash64::from_u64_word(2), 2), (Hash64::from_u64_word(3), 4)],
            |a| a.candidates(),
        );
        let draw_policy = actors.as_ref().map_or(Hash64::from_u64_word(72), |a| a.policy.id());
        let reservation = Hash64::from_u64_word(71);
        let submission = || LocalSubmission { input: r, block: block.hash(), body, signature: sig, material_reservation: reservation };
        let pool = |policy| LocalPanelInputs { draw_policy: policy, candidates: &candidates, max_candidates: 3 };
        let api = node.api().as_ref();
        let cut = jobs
            .local_panel_cut(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS, &[submission()], pool(draw_policy))
            .unwrap();
        let cut = if stable {
            let publication = PublishedLocalSubmission { slot: 9, block: block.hash(), material_reservation: reservation };
            let from_block = jobs
                .panel_cut_from_published_blocks(api, batch.hash(), certificate.hash(), &q, LIMITS, &[publication], pool(draw_policy))
                .unwrap();
            assert_eq!(from_block.consumer_set_root(), cut.consumer_set_root());
            let missing = PublishedLocalSubmission { block: certificate.hash(), ..publication };
            assert!(
                jobs.published_panel_cut(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS, &[missing], pool(draw_policy))
                    .is_err()
            );
            from_block
        } else {
            cut
        };
        let other = jobs
            .local_panel_cut(
                api,
                batch.hash(),
                certificate.hash(),
                &rows,
                &q,
                LIMITS,
                &[submission()],
                pool(Hash64::from_u64_word(73)),
            )
            .unwrap();
        let empty = jobs.local_panel_cut(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS, &[], pool(draw_policy)).unwrap();
        assert!(
            jobs.local_panel_cut(
                api,
                batch.hash(),
                certificate.hash(),
                &rows,
                &q,
                LIMITS,
                &[submission(), submission()],
                pool(draw_policy)
            )
            .is_err()
        );
        if stable {
            while node.api().get_header(node.chain.sink()).unwrap().blue_score + 1 < panel.close_blue_score {
                local_carrier(&mut node, &mut parent_socket, &mut peers, 0, [80; 64], "PANEL cutoff heartbeat").await;
            }
        }
        let close_parent = node.chain.sink();
        let marker = cut.commitment(close_parent);
        assert_ne!(marker, other.commitment(close_parent));
        assert_ne!(marker, empty.commitment(close_parent));
        let closed = local_carrier(&mut node, &mut parent_socket, &mut peers, 7, marker, "local PANEL close").await;
        let api = node.api().as_ref();
        cut.resolve(api, closed.hash(), &panel_q).unwrap();
        assert!(cut.resolve(api, closed.hash(), &q).is_err());
        assert!(other.resolve(api, closed.hash(), &panel_q).is_err());
        assert!(empty.resolve(api, closed.hash(), &panel_q).is_err());
        assert!(cut.observe(api, closed.hash(), &panel_q).is_err());
        peer_log!(
            "QF1 panel close pid={} receipt={} close={} blue={} marker={} release=pending",
            std::process::id(),
            block.hash(),
            closed.hash(),
            closed.header.blue_score,
            Hash64::from_bytes(marker)
        );
        if let (Some(setup), Some(actors)) = (setup.as_ref(), actors.as_ref()) {
            stable_panel::release(
                &mut node,
                &mut parent_socket,
                &mut peers,
                dir.path(),
                slot,
                &keys[slot],
                &panel_q,
                &panel_id,
                &panel_ready,
                &cut,
                close_parent,
                block.hash(),
                &closed,
                panel.release_from_daa,
                setup,
                seed.as_bytes(),
                &rows,
                actors,
                r,
                |api| jobs.derive_recorded(api, 9, batch.hash(), certificate.hash(), &rows, &q, LIMITS).unwrap(),
                |api, parent, settlement| {
                    jobs.derive_published_at_parent(api, parent, settlement, 9, batch.hash(), certificate.hash(), &q, LIMITS).unwrap()
                },
                instance.as_ref().unwrap(),
                exercise.as_ref().filter(|_| full.is_none()).map(|(artifact, norm)| (artifact, *norm)),
                body,
                sig,
                *id,
            )
            .await;
            if recover_intake {
                let observed = stable_panel::reopen_checkpoint(&node.config, &dir.path().join("before-exec-release"));
                let observed_api = observed.as_ref();
                let retained = ExecInputBatch::from_signed(observed_api, parent, &rounds, &entries, 4, 16).unwrap();
                let recovered_exec = retained.observe(observed_api, anchor, &closure, &q).unwrap();
                drop(observed);
                let expired = stable_panel::reopen_checkpoint(&node.config, &dir.path().join("at-original-deadline"));
                let api = expired.as_ref();
                let recorded =
                    RecordedLocalSubmission { slot: 9, block: block.hash(), body, signature: sig, material_reservation: reservation };
                assert!(r.check_live(api).is_err());
                assert!(r.read_qf1_original(api, block.hash(), body, sig).is_err());
                assert!(
                    jobs.local_panel_cut(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS, &[submission()], pool(draw_policy))
                        .is_err()
                );
                let rebuild = |rows_at_cut: &[RecordedLocalSubmission<'_>]| {
                    recovered_exec.recorded_panel_cut(
                        api,
                        batch.hash(),
                        certificate.hash(),
                        &rows,
                        &q,
                        LIMITS,
                        rows_at_cut,
                        pool(draw_policy),
                    )
                };
                let restored = rebuild(&[recorded]).unwrap();
                assert_eq!(restored.consumer_set_root(), cut.consumer_set_root());
                assert!(api.palw_coinbase_commits_to(round.chain_id, closed.hash(), &restored.commitment(close_parent)).unwrap());
                assert!(rebuild(&[RecordedLocalSubmission { slot: 7, ..recorded }]).is_err());
                assert!(rebuild(&[RecordedLocalSubmission { block: api.get_sink(), ..recorded }]).is_err());
                let mut changed = body.clone();
                changed.ticket[0] ^= 1;
                assert!(rebuild(&[RecordedLocalSubmission { body: &changed, ..recorded }]).is_err());
                peer_log!(
                    "QF1 reconstructed PANEL cut after deadline pid={} original={} close={}",
                    std::process::id(),
                    id,
                    closed.hash()
                );
            }
            if let Some(root) = std::env::var_os("MISAKA_PRIVATE_COLD_PANEL_WRITE") {
                let entry = entries
                    .iter()
                    .find(|e| e.terms.registration_key(parent, &rounds, e.owner, 16).unwrap() == *r.registration_key())
                    .unwrap();
                let intake = stable_panel::ColdPanelIntake {
                    exec_inputs: Hash64::from_bytes(closure.consumer_set_root),
                    exec_close: anchor,
                    exec_certificate: certificate.hash(),
                    exec_seed: *seed.as_bytes(),
                    candidates,
                    rows: vec![stable_panel::IntakeRow {
                        slot: entry.slot,
                        registration: Hash64::from_bytes(*r.registration_key()),
                        original: *id,
                        block: block.hash(),
                        funding: Hash64::from_bytes(entry.funding_ref),
                        material: reservation,
                        deadline: entry.terms.deadline_exclusive_daa,
                    }],
                };
                let path = std::path::PathBuf::from(root).join(slot.to_string()).join("intake.json");
                std::fs::write(path, serde_json::to_vec(&intake).unwrap()).unwrap();
            }
        }
        Some((block, closed, cut))
    } else {
        None
    };
    if let Some(path) = child_dir {
        serde_json::to_writer(File::create_new(path.join(format!("result-{slot}.json"))).unwrap(), &(ids, execution)).unwrap();
        return;
    }
    for (idx, (child, socket)) in peers.iter_mut().enumerate() {
        if !stable {
            let mut received = [0; 32];
            socket.read_exact(&mut received).unwrap();
            assert_eq!(&received, seed.as_bytes());
        }
        assert!(child.wait().unwrap().success());
        let peer: (Vec<u32>, Option<exec_input::Inference>) =
            serde_json::from_reader(File::open(dir.path().join(format!("result-{}.json", idx + 1))).unwrap()).unwrap();
        assert_eq!(peer.0, ids);
        assert_eq!(peer.1, execution);
    }
    if stable {
        assert!(original_receipt.is_some());
        return;
    }
    let later = match original_receipt {
        Some((ref block, _, _)) => block.clone(),
        None => extend(&mut node, &[6]).await.remove(0),
    };
    let api = node.api().as_ref();
    assert_eq!(gate.read_seed(api, batch.hash(), certificate.hash(), &rows, &q, LIMITS).unwrap(), seed);
    assert!(gate.read_seed(api, batch.hash(), later.hash(), &rows, &q, LIMITS).is_err());
    let mut history = vec![preparation];
    history.extend_from_slice(&prefix);
    let mut rival = follower(&parts, 0x12_d500_0000, &history).await;
    plant_frontier(&rival, prefix[0].header.blue_score, anchor);
    let fork_cards: &[usize] = if original_receipt.is_some() { &[4, 5, 6, 0, 1, 2, 3] } else { &[4, 5, 6, 0, 1, 2] };
    let alternative = extend(&mut rival, fork_cards).await;
    for block in &alternative {
        stable_panel::arrive(&mut node, block.clone(), "heavier branch").await;
    }
    let after = snapshot_of(&node).unwrap();
    assert_eq!(after.generation, alternative.last().unwrap().hash());
    assert!(node.api().is_chain_ancestor_of(anchor, after.generation).unwrap());
    assert_eq!(after.finalized, None);
    assert!(request.check_live(node.api().as_ref()).is_err());
    if let Some((_, closed, cut)) = &original_receipt {
        assert!(cut.resolve(node.api().as_ref(), closed.hash(), &panel_q).is_err());
    }
    if let Some((r, body, sig, _, _)) = &retained_qf1 {
        assert!(r.read_qf1_original(node.api().as_ref(), later.hash(), body, sig).is_err());
        assert!(
            matches!(r.replay_qf1_local(node.api().as_ref(), instance.as_ref().unwrap()), Err(e) if e.contains("live certificate"))
        );
    }
    assert!(gate.read_seed(node.api().as_ref(), batch.hash(), certificate.hash(), &rows, &q, LIMITS).is_err());
    assert_eq!(readiness_of(&node).finalized.withdrawn_from, Some(anchor));
    assert!(journal.observe_branch(node.api().as_ref()).unwrap_err().to_string().contains("halted"));
    drop(journal);
    assert!(
        matches!(Tb1ExposureJournal::resume(dir.path(),context.round_ref,&public[0],0),Err(err) if err.to_string().contains("halted"))
    );
    peer_log!(
        "TB1 native custody: anchor {anchor}, prior sink {}, replacement {}, stop {:?}",
        before.generation,
        after.generation,
        after.stop
    );
}
