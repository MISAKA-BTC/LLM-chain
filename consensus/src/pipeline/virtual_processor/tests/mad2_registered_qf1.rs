use super::*;
use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{
    AdmissionEnrollment, AdmissionRoster, AdmissionSignature, ModelClass, OpenProposal, Proposal, Vote, read_latest_qf1_work_vote,
    read_native_qf1_work_vote, read_published_qf1_work_vote,
};

pub(super) fn enrollment() -> (kaspa_consensus_core::palw_tb1::bootstrap::Tb1BootstrapPlan, Vec<u8>) {
    use kaspa_consensus_core::palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        mad2_authority::{assignment_digest, assignment_terms, enrollment_payload},
    };
    let public = (0..4).map(|i| ml_dsa_65::generate_key_pair([170 + i; 32]).verification_key).collect::<Vec<_>>();
    let terms = assignment_terms(Hash64::from_u64_word(2), 1, 1, 1, &public).unwrap();
    let plan = Tb1BootstrapPlan {
        isolation: assignment_digest(&terms),
        holder_keys: [1, 2, 3, 4].map(|i| ml_dsa_65::generate_key_pair([i; 32]).verification_key.as_slice().try_into().unwrap()),
        exchange_blue: 1,
        complaint_blue: 3,
        reveal_blue: 4,
        consistent_blue: 6,
        ready_blue: 13,
        rounds: [[17, 25, 48], [64, 78, 120]],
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

pub(super) async fn exercise(
    node: &mut Rig,
    source: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource<'_>,
    work_wire: &[u8],
) {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (tip, state) = node.chain.tip_state();
    let work = node.vp().resolve_private_moe2_award_work(&state, source, work_wire).unwrap();
    let (parent, model, wire) = work.registered_readout();
    assert_eq!(parent, tip);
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
    let keys = (0..4).map(|i| ml_dsa_65::generate_key_pair([170 + i; 32])).collect::<Vec<_>>();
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
    assert_eq!(vote, verified);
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
    assert!(read_native_qf1_work_vote(cold.as_ref(), &chain_id, Hash64::default(), &cold_work, accepted).is_err());
    assert!(read_native_qf1_work_vote(cold.as_ref(), &chain_id, roster.genesis, &cold_work, incomplete_block).is_err());
    peer_log!(
        "MAD2 retained vote row={} opening_row={} restored_without_three_bodies=true",
        borsh::object_length(&vote_row).unwrap(),
        borsh::object_length(&proposal).unwrap()
    );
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
}
