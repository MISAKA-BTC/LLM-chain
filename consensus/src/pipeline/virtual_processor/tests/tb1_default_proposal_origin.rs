//! Native origin rejection uses authenticated DAG ancestry before accepting a KEY06 proposal.
use super::*;
use kaspa_consensus_core::{
    Hash64,
    palw_mode_v2::PalwConsensusMode,
    palw_tb1::{
        common_keys::{BODY_LEN, SCHEDULE_PAYLOAD_LEN, SCHEDULE_TAG},
        common_role::handover::{ScheduleOpening, authorization::OPENING_BYTES},
        split_contract::default_schedule::{DefaultScheduleProposal, PROPOSAL_BYTES},
    },
};
use std::io::ErrorKind;

fn framed_proposal(source_parent: Hash64) -> Vec<u8> {
    // Signatures and schedule are intentionally invalid. The origin gate must
    // distinguish a wrong branch from unavailable history before they are used.
    let opening: ScheduleOpening = borsh::from_slice(&[0; OPENING_BYTES]).unwrap();
    let proposal = DefaultScheduleProposal { source_parent, rules_version: 1, opening };
    let bytes = borsh::to_vec(&proposal).unwrap();
    assert_eq!(bytes.len(), PROPOSAL_BYTES);
    let mut payload = vec![0; SCHEDULE_PAYLOAD_LEN];
    payload[..8].copy_from_slice(SCHEDULE_TAG);
    payload[8 + BODY_LEN..8 + BODY_LEN + PROPOSAL_BYTES].copy_from_slice(&bytes);
    payload
}

#[tokio::test]
async fn tb1_default_proposal_origin_rejects_descendant_and_preserves_missing_history() {
    let catalog = palw_v2_test_catalog();
    let bundle = palw_v2_test_bundle_funded_for(&catalog, 8);
    let config = ConfigBuilder::new(MAINNET_PARAMS)
        .skip_proof_of_work()
        .edit_consensus_params(|params| {
            params.palw_consensus_mode = PalwConsensusMode::ConsensusV2(bundle.clone());
            *params = params.clone().with_palw_v2_cadence();
        })
        .build();
    let mut ctx = TestContext::new(TestConsensus::new(&config));
    for _ in 0..2 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let admission_parent = ctx.consensus.get_sink();
    let vp = ctx.consensus.virtual_processor().clone();
    let state = vp.palw_template_parent_checked_v1(admission_parent).unwrap();
    assert_eq!(state.last_point().unwrap().block, admission_parent);
    let root = state.state_root();
    let daa = state.last_point().unwrap().daa_score;
    ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    let descendant = ctx.consensus.get_sink();
    assert_ne!(descendant, admission_parent);
    let network = Hash64::from_u64_word(91);

    let wrong_branch = vp.tb1_verify_key_binding_at(&framed_proposal(descendant), &state, network, daa).err().unwrap();
    assert_eq!(wrong_branch.kind(), ErrorKind::InvalidInput);
    assert!(wrong_branch.to_string().contains("outside the selected ancestry"));

    let missing =
        vp.tb1_verify_key_binding_at(&framed_proposal(Hash64::from_u64_word(9_999_001)), &state, network, daa).err().unwrap();
    assert_ne!(missing.kind(), ErrorKind::InvalidInput, "unavailable ancestry must remain a native history fault");

    let mut truncated = framed_proposal(admission_parent);
    truncated.pop();
    let framing = vp.tb1_verify_key_binding_at(&truncated, &state, network, daa).err().unwrap();
    assert_eq!(framing.kind(), ErrorKind::InvalidInput);
    assert_eq!(ctx.consensus.get_sink(), descendant);
    assert_eq!(state.state_root(), root);
    assert_eq!(vp.palw_template_parent_checked_v1(admission_parent).unwrap().state_root(), root);
}
