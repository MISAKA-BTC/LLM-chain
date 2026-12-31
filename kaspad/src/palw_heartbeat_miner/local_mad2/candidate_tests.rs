//! Local envelope coverage only. The native template checks actual signatures,
//! selected UTXOs, bond and technical admission before issuing a marker.
use super::*;
use kaspa_consensus_core::{
    config::params::palw_t12_shipped_params,
    constants::TX_VERSION,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_qf1::{CONTEXT, ROLES, ReadoutBinding, ReadoutMetadata, VOCAB, WIDTH},
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2, PalwPwuRuleV2},
    palw_tir_attempt_v1::{palw_tir_attempt_canonical_v1, palw_tir_canonical_context_v1},
    palw_tir_class_v1::{
        PALW_TIR_CLASS_VERSION_V1, PALW_TIR_LAYOUT_VERSION_V1, PalwTirAdmissionCarriageV1, PalwTirClassV1, PalwTirLayoutV1,
    },
    palw_tir_step_v1::PalwTirStepSpaceV1,
    tx::{TransactionInput, TransactionOutpoint},
};
use misaka_palw_tir::{DType, Ref, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};

// Same geometry as the native tb1_qf1_prediction_fixture, without allocating weights.
fn candidate_class() -> (PalwTirClassV1, u16) {
    let mut p = ProgramBuilder::new(VOCAB, HISTORY_BOUND_V1_SMALL);
    let table = p.param("token_increment", DType::I16, &[VOCAB], false);
    let signs = p.param("logit_sign", DType::I8, &[VOCAB], false);
    let lanes = p.konst(DType::I8, &[WIDTH as u32], &(0..WIDTH).map(|i| (i % 7) as i128 - 3).collect::<Vec<_>>());
    let acc = p.fixed_state("prefix_sum", DType::I16, &[], -32767, 32767, false);
    let one = p.scalar(DType::I16, 1);
    let five = p.scalar(DType::I16, 5);
    let mut pre = p.block("prefill", vec![]);
    let delta = pre.gather(table, Ref::Input(0), 0, 0);
    let sum = pre.add(Ref::State(acc), delta, DType::I32);
    let state = pre.state_write(acc, sum);
    let x = pre.add(state, lanes, DType::I32);
    let x = pre.clamp(x, -32767, 32767, DType::I16);
    let carry = vec![pre.ty(x)];
    let pre_id = pre.finish(&[x]);
    let mut body = p.block("layer", carry.clone());
    let s = body.add(Ref::CarryIn(0), one, DType::I32);
    let residual = body.clamp(s, -32767, 32767, DType::I16);
    let layer = body.finish(&[residual]);
    let mut post = p.block("prediction", carry);
    let s = post.add(Ref::CarryIn(0), five, DType::I32);
    let n = post.clamp(s, -32767, 32767, DType::I16);
    let Ref::Node(norm) = post.commit(n) else { unreachable!() };
    let sign = post.reduce_max(n, 0);
    let scores = post.mul(sign, signs, DType::I32);
    let Ref::Node(head) = post.commit(scores) else { unreachable!() };
    post.topk(scores, 0, 1);
    let post_id = post.finish(&[]);
    let mut program = p.finish(pre_id, vec![layer; ROLES - 1], post_id, head);
    program.logits_scheme_id = kaspa_consensus_core::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
    let layout = PalwTirLayoutV1 {
        version: PALW_TIR_LAYOUT_VERSION_V1,
        max_context: CONTEXT,
        checkpoint_interval: 2,
        h_tile: 2,
        commit_tiles: program.blocks.iter().flat_map(|b| &b.nodes).filter(|n| n.commit).map(|_| 64).collect(),
        state_tiles: vec![4],
    };
    (
        PalwTirClassV1 {
            version: PALW_TIR_CLASS_VERSION_V1,
            program: program.encode(),
            layout,
            tokenizer_id: Hash64::from_u64_word(1),
        },
        norm,
    )
}

#[test]
fn paired_tir_packet_binds_registration_and_excludes_mixed_disclosures() {
    let params = palw_t12_shipped_params();
    let daa = params.palw_full_protocol_v1_fence().unwrap().daa_score() + 10;
    let h = Hash64::from_u64_word;
    let (class, final_norm) = candidate_class();
    let model = class.class_id(&h(2));
    let readout = ReadoutMetadata { manifest: h(3), final_norm, scales: [h(4); ROLES] };
    let space = PalwTirStepSpaceV1::new(&class).unwrap();
    let binding = ReadoutBinding::from_step_space(&space, final_norm).unwrap();
    // A valid disclosure alone cannot authorize the incompatible paid decoder.
    assert!(kaspa_consensus_core::palw_qf1::decoder_spec::DecoderSpec::check_final_carry(&space).unwrap_err().contains("I32"));
    let canonical = palw_tir_canonical_context_v1(&class, model, palw_tir_attempt_canonical_v1(&class).unwrap()).unwrap();
    let mut object = PalwConsensusObjectV2::ClassRegisteredTirV1 {
        class_id: model,
        artifact_root: h(2),
        slash_value_per_pwu: 1,
        pwu_rule: PalwPwuRuleV2::DerivedV1 { pwu_per_inference: 1 },
        initial_target: 1,
        share_permille: 0,
        activation_daa: daa + 60,
        admission: Box::new(PalwTirAdmissionCarriageV1 {
            class,
            canonical,
            registrant_bond: PalwBondKeyV2(TransactionOutpoint::new(h(5), 0)),
            signature: vec![1; MLDSA87_SIGNATURE_LEN],
        }),
    };
    let proposal = AdmissionProposal {
        proposal_id: h(6),
        model,
        artifact_root: h(2),
        registration_ref: registration::registration_ref(&object).unwrap(),
        descriptor: binding.instance_descriptor(readout.manifest, model, &readout.scales),
        readout,
        kernel_contract: registration::active_kernel(&params, daa).unwrap(),
        measurement_ref: None,
        policy: h(7),
        policy_version: 1,
        generation: 1,
        deadline_exclusive: daa + 50,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("candidate.json");
    let carrier = |index, payload| {
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(TransactionOutpoint::new(h(8), index), vec![1], 0, 1)],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        )
    };
    let packet = |p: AdmissionProposal, disclosure: Transaction| {
        let first = carrier(0, p.evidence_payload().unwrap());
        serde_json::json!({
            "genesis": params.genesis.hash, "source_parent": h(9), "pinned_block": h(10), "fresh_commitment": h(11),
            "transactions":[kaspa_rpc_core::RpcTransaction::from(&first),kaspa_rpc_core::RpcTransaction::from(&disclosure)]
        })
    };
    let load = |value: serde_json::Value, score| {
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        LocalMad2::read(&path, &params, score)
    };
    let read = |p, disclosure, score| load(packet(p, disclosure), score);
    let disclosure = carrier(1, registration::candidate_payload(&object).unwrap());
    let local = read(proposal, disclosure.clone(), daa).unwrap().unwrap();
    assert_eq!(local.reviewed_parent, h(9));
    assert!(local.matches_admission(h(10), daa, Some(h(11).as_bytes()), &local.transactions));
    assert!(!local.matches_admission(h(9), daa, Some(h(11).as_bytes()), &local.transactions));
    assert!(!local.matches_admission(h(10), daa, None, &local.transactions));
    let hex = carrier(2, HEX64_TAG.to_vec());
    assert!(local.combined_selection(std::slice::from_ref(&hex)).is_none());
    let mut mixed_body = local.transactions.clone();
    mixed_body.push(hex.clone());
    assert!(!local.matches_admission(h(10), daa, Some(h(11).as_bytes()), &mixed_body));
    assert!(read(proposal, hex.clone(), daa).is_err());
    let mut mixed = packet(proposal, disclosure.clone());
    mixed["transactions"].as_array_mut().unwrap().push(serde_json::json!(kaspa_rpc_core::RpcTransaction::from(&hex)));
    assert!(load(mixed, daa).is_err());
    for (field, bad) in [("genesis", h(1)), ("source_parent", h(10)), ("fresh_commitment", Hash64::default())] {
        let mut changed = packet(proposal, disclosure.clone());
        changed[field] = serde_json::json!(bad);
        assert!(load(changed, daa).is_err());
    }
    let mut missing = packet(proposal, disclosure.clone());
    missing.as_object_mut().unwrap().remove("fresh_commitment");
    assert!(load(missing, daa).is_err());
    assert!(read(proposal, disclosure.clone(), proposal.deadline_exclusive).is_err());
    assert!(read(AdmissionProposal { descriptor: h(12), ..proposal }, disclosure.clone(), daa).is_err());
    assert!(read(AdmissionProposal { registration_ref: h(12), ..proposal }, disclosure.clone(), daa).is_err());
    let mut unsigned = disclosure.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    assert!(read(proposal, unsigned, daa).is_err());
    let mut trailing = disclosure.payload.clone();
    trailing.extend_from_slice(HEX64_TAG);
    assert!(read(proposal, carrier(1, trailing), daa).is_err());
    let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. } = &mut object else { unreachable!() };
    admission.signature.clear();
    let unsigned = AdmissionProposal { registration_ref: registration::registration_ref(&object).unwrap(), ..proposal };
    assert!(read(unsigned, carrier(1, registration::candidate_payload(&object).unwrap()), daa).is_err());
}
