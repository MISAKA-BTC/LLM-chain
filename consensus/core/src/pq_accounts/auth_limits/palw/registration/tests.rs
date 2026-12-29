use super::*;
use crate::{
    Hash64,
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    palw_tir_class_v1::PalwTirAdmissionCarriageV1,
    pq_accounts::auth_limits::{Scheme, native_static},
    tx::TransactionOutpoint,
};

fn bond(n: u64) -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(n), 0))
}
fn signature() -> Vec<u8> {
    vec![0; super::super::SIG]
}
fn tir() -> Object {
    let h = Hash64::from_u64_word;
    let class = PalwTirClassV1 {
        version: 1,
        program: vec![1, 2, 3],
        tokenizer_id: h(2),
        layout: PalwTirLayoutV1 {
            version: 1,
            max_context: 10,
            checkpoint_interval: 1,
            h_tile: 1,
            commit_tiles: vec![1],
            state_tiles: vec![],
        },
    };
    let canonical = PalwJobContextV2 {
        version: 2,
        network_id: vec![1],
        job_id: h(1),
        job_nullifier: h(2),
        assignment_id: h(3),
        execution_seed: [0; 32],
        model_profile_id: h(4),
        runtime_manifest_hash: h(5),
        runtime_class_id: h(6),
        shape_profile_id: h(7),
        trace_scheme_id: h(8),
        cu_ruleset_id: h(9),
        tokenizer_id: h(10),
        prompt_token_ids_hash: h(11),
        declared_prefill_tokens: 2,
        exact_decode_tokens: 1,
        max_context_tokens: 10,
    };
    Object::ClassRegisteredTirV1 {
        class_id: h(12),
        artifact_root: h(13),
        slash_value_per_pwu: 1,
        pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
        initial_target: 1,
        share_permille: 1,
        activation_daa: 100,
        admission: Box::new(PalwTirAdmissionCarriageV1 { class, canonical, registrant_bond: bond(4), signature: signature() }),
    }
}
fn wrap(object: Object, signer: PalwBondKeyV2) -> Object {
    Object::SignedRegistrationV1 {
        registration: Box::new(object),
        valid_from_daa: 20,
        valid_until_daa: 30,
        fork_digest: crate::Hash::default(),
        signer,
        signature: signature(),
    }
}
fn tx(bytes: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes)
}
fn carried(object: Object) -> Transaction {
    tx(borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap())
}

#[test]
fn candidate_registration_and_expiry_are_three_separate_contracts() {
    let proposal = tx(registration::candidate_payload(&tir()).unwrap());
    let bare = carried(tir());
    let timed = carried(wrap(tir(), bond(4)));
    for (source, cost, replay) in [(&proposal, 1, 0), (&bare, 1, 1), (&timed, 2, 1)] {
        assert_eq!(native_static(source).unwrap(), Scheme::MlDsa87.cost().times(cost).unwrap());
        for audit in [true, false] {
            let mut meter = Block::default();
            meter.reserve_native(source).unwrap();
            meter.reserve_registration_gate_v1(source, true, audit, true, true).unwrap();
            assert_eq!(meter.used().checks, cost + replay);
        }
    }
    let mut dormant = Block::default();
    dormant.reserve_registration_gate_v1(&timed, false, true, true, true).unwrap();
    dormant.reserve_registration_gate_v1(&bare, true, true, false, true).unwrap();
    assert_eq!(dormant.used().checks, 0);
    assert!(native_static(&carried(wrap(tir(), bond(5)))).is_err());
    assert!(native_static(&carried(wrap(wrap(tir(), bond(4)), bond(4)))).is_err());
    let mut truncated = proposal.payload;
    truncated.pop();
    assert!(native_static(&tx(truncated)).is_err());
}

#[test]
fn unsigned_model_disclosures_require_complete_native_frames() {
    let mut ccu = admission::TAG.to_vec();
    ccu.resize(8 + 2 + 2 * 64 + 2 + 9 * 64 + 8 + 3 * 16 + 2 * 64, 0);
    assert_eq!(native_static(&tx(ccu.clone())).unwrap(), Usage::default());
    ccu.push(0);
    assert!(native_static(&tx(ccu)).is_err());
    let layout = PalwTirLayoutV1 {
        version: 1,
        max_context: 128,
        checkpoint_interval: 1,
        h_tile: 1,
        commit_tiles: vec![1],
        state_tiles: vec![],
    };
    let base = DecoderSpec {
        program_digest: [0; 64],
        inventory_root: [0; 64],
        inventory_leaves: 1,
        tokenizer_id: [0; 64],
        max_new_tokens: 1,
        eos: None,
        block: 0,
        layer: 0,
        node: 0,
        slot: 0,
        width: 1,
    };
    let mut frame = vec![0; 64];
    for n in [0u32, 16, 1, 0] {
        frame.extend(n.to_le_bytes());
        for digit in 0..n {
            frame.extend(digit.to_le_bytes());
        }
    }
    let mut hex = registration::HEX64_TAG.to_vec();
    hex.extend(
        registration::hex64_program_disclosure(&borsh::to_vec(&layout).unwrap(), &borsh::to_vec(&base).unwrap(), &frame).unwrap(),
    );
    assert_eq!(native_static(&tx(hex.clone())).unwrap(), Usage::default());
    hex[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(native_static(&tx(hex)).is_err());
}
