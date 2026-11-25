use super::*;
use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{
    AdmissionEnrollment, AdmissionRoster, AdmissionSignature, ModelClass, OpenProposal, Proposal, Vote, read_published_qf1_work_vote,
};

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
    let authority = include(node, digest, None).await;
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
    let wrong = Proposal { kernel_contract: Hash64::default(), ..proposal };
    let wrong_anchor = include(node, wrong.commitment(authority, digest), Some(wrong.evidence_payload().unwrap())).await;
    assert!(OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &enrollment, &wrong, wrong_anchor, model, wire).is_err());
    let anchor = include(node, proposal.commitment(authority, digest), Some(proposal.evidence_payload().unwrap())).await;
    let evidence_only = OpenProposal::read(node.api().as_ref(), &roster, &enrollment, &proposal, anchor).unwrap();
    let opened = OpenProposal::read_registered_qf1(node.api().as_ref(), &roster, &enrollment, &proposal, anchor, model, wire).unwrap();
    let sigs = keys[..3]
        .iter()
        .enumerate()
        .map(|(i, key)| opened.sign_vote(node.api().as_ref(), dir.path(), i as u32, key, Vote::Yes, [66; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows = sigs.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let (marker, payload) = opened.quorum_publication(Vote::Yes, &rows).unwrap();
    let bytes = payload.len();
    let mut incomplete = payload.clone();
    incomplete.pop();
    let incomplete_block = include(node, marker, Some(incomplete)).await;
    let accepted = include(node, marker, Some(payload)).await;
    assert!(opened.read_qf1_work_quorum(node.api().as_ref(), &work, accepted, Vote::Yes, &rows).is_err());
    let (_, at_quorum) = node.chain.tip_state();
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
    // The readback gets the roster trust anchor, but no proposal or signature rows.
    let checkpoint = dir.path().join("mad2-vote-checkpoint");
    node.api().checkpoint_database(&checkpoint);
    let cold = stable_panel::reopen_checkpoint(&node.config, &checkpoint);
    let vp = cold.virtual_processor();
    let (cold_tip, cold_state) = vp.palw_v2_reader_state(&node.bundle.state).unwrap().unwrap();
    assert_eq!(cold_tip, accepted);
    assert_eq!(cold_state.state_root(), at_quorum.state_root());
    let cold_work = vp.resolve_private_moe2_award_work(&cold_state, source, work_wire).unwrap();
    let read_cold = || read_published_qf1_work_vote(cold.as_ref(), &roster, &enrollment, &cold_work, accepted);
    let vote = read_cold().unwrap();
    assert_eq!(vote, verified);
    let mut batch = rocksdb::WriteBatch::default();
    vp.block_transactions_store.delete_batch(&mut batch, anchor).unwrap();
    vp.db.write(batch).unwrap();
    assert!(read_cold().is_err());
    peer_log!("MAD2 public vote bytes={bytes} proposal_bytes={}", proposal.evidence_payload().unwrap().len());
    peer_log!("MAD2 registered QF1 quorum block={accepted} descriptor={} kernel={kernel} work={}", model.descriptor, current.key());
}
