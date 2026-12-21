//! Exercise the actual selected-state readers independently of signature generation.
use super::*;
use crate::{
    palw_model_market_v1::moe3::MarketAmounts,
    palw_qf1::{ROLES, ReadoutMetadata},
    palw_state_v2::{PalwBlockContextV2, PalwClassStateV2, PalwClassStatusV2, PalwPwuRuleV2, qf1_terminal_court::TABLE},
    palw_tb1::{
        mad2_admission::{AdmissionDecision, AdmissionProposal},
        mad2_authority::AdmissionAuthorityReceipt,
        mad2_first,
    },
};

fn row<T: borsh::BorshSerialize>(state: &mut PalwChainStateV2, key: &[u8], value: T) {
    state.set_kernel_aux_row_for_tests(TABLE, key.to_vec(), Some(borsh::to_vec(&value).unwrap()));
}

#[test]
fn selected_genesis_and_registered_models_need_market_and_live_authority() {
    let h = Hash64::from_u64_word;
    let (params, stage) = mad2_first::fixture();
    let daa = stage.activation_daa;
    let profile = params.public_model_profile_at(daa).unwrap();
    let mut state = PalwChainStateV2::genesis();
    let point = PalwBlockContextV2 { block: h(1), daa_score: daa, blue_score: 1000, subsidy: 0 };
    state.set_last_point_for_tests(Some(point));
    let model = h(2);
    let artifact_root = h(3);
    state.set_class_for_tests(
        model,
        PalwClassStateV2 {
            artifact_root,
            slash_value_per_pwu: 1,
            pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
            status: PalwClassStatusV2::Active,
            registered_daa: daa - 5,
            registrant_bond: None,
            fused_attention: false,
        },
    );
    let key = |kind: u8, id: Hash64| [&[kind][..], id.as_byte_slice()].concat();
    row(&mut state, &key(b'z', model), artifact_root);
    row(&mut state, &key(b'n', model), MarketAmounts::at_registration());
    let read = |state: &PalwChainStateV2| Scope::from_selected(state, &params, model);
    assert!(read(&state).unwrap().is_none());

    let keys: Vec<_> = (1..=4u8).map(|seed| ml_dsa_87::generate_key_pair([seed; 32]).verification_key).collect();
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let marker = mad2_authority::roster_marker(network.as_bytes(), 1, 1, keys.iter().map(|k| k.as_slice()));
    let authority = AdmissionAuthorityReceipt { block: h(4), policy: profile.policy_id, version: 1, marker };
    let mut terms = mad2_authority::assignment_terms(authority.policy, 1, 1, 1, &keys).unwrap();
    let generation_key = [b"MAD2/generation/".as_slice(), authority.block.as_byte_slice()].concat();
    let opening_key = [b"MAD2/generation-keys/".as_slice(), authority.block.as_byte_slice()].concat();
    row(&mut state, b"mad2-authority", authority);
    row(&mut state, &generation_key, (1u64, h(5), h(6), daa + 100));
    terms.extend_from_slice(b"opaque native consent suffix");
    row(&mut state, &opening_key, &terms);
    let genesis = read(&state).unwrap().unwrap();
    assert_eq!((genesis.registration_ref, genesis.decision_block), (None, None));
    assert_eq!(genesis.keys_hex.len(), 4);
    assert_eq!(genesis.anchor, point.block);
    assert!(Scope::at_anchor(&state, &params, model, h(9), daa - 6).unwrap().is_none());
    assert!(Scope::at_anchor(&state, &params, model, point.block, daa - 1).unwrap().is_none());
    state.set_kernel_aux_row_for_tests(TABLE, key(b'n', model), None);
    assert!(read(&state).unwrap().is_none());
    row(&mut state, &key(b'n', model), MarketAmounts::at_registration());
    state.set_kernel_aux_row_for_tests(TABLE, key(b'z', model), None);
    assert!(read(&state).unwrap().is_none());

    let proposal = AdmissionProposal {
        proposal_id: h(7),
        model,
        artifact_root,
        registration_ref: h(8),
        readout: ReadoutMetadata { manifest: h(9), final_norm: 1, scales: [h(10); ROLES] },
        descriptor: h(11),
        kernel_contract: h(12),
        measurement_ref: None,
        policy: authority.policy,
        policy_version: 1,
        generation: 1,
        deadline_exclusive: daa,
    };
    let decision = AdmissionDecision { anchor: h(13), proposal, yes: true, marker: [1; 64] };
    let block = h(14);
    row(&mut state, &key(b'v', model), block);
    row(&mut state, &key(b'k', block), decision);
    let selected = read(&state).unwrap().unwrap();
    assert_eq!((selected.registration_ref, selected.decision_block), (Some(h(8)), Some(block)));
    row(&mut state, &key(b'k', block), AdmissionDecision { yes: false, ..decision });
    assert!(read(&state).unwrap().is_none());
    row(&mut state, &key(b'k', block), decision);

    terms[84] ^= 1;
    row(&mut state, &opening_key, &terms);
    assert!(read(&state).is_err());
    terms[84] ^= 1;
    row(&mut state, &opening_key, &terms);
    state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: h(15), daa_score: daa + 100, ..point }));
    assert!(read(&state).unwrap().is_none());
}
