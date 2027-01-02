//! Selected-state regression after the native HF and ballot checks.
//! The small, weight-free QF1 program exercises registration and market state only.
use super::*;
use crate::{
    palw_qf1::{CONTEXT, ROLES, ReadoutBinding, VOCAB, WIDTH},
    palw_tb1::mad2_admission::{identity, registration},
    palw_tir_attempt_v1::{palw_tir_attempt_canonical_v1, palw_tir_canonical_context_v1},
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PALW_TIR_LAYOUT_VERSION_V1, PalwTirClassV1, PalwTirLayoutV1},
    palw_tir_step_v1::PalwTirStepSpaceV1,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_tir::{DType, Ref, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};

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
    program.logits_scheme_id = crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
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
fn hf_yes_installs_the_original_model_and_market_exactly_once() {
    let p = params().with_tir_from_daa(Some(0));
    let (mut parent, _) = apply(&PalwChainStateV2::genesis(), &p, &ctx(1, 0, 0), &register_class_and_bond(), None);
    install_admission_route(&mut parent);
    let opening = ctx(10, 10, 10);
    let point = ctx(11, 11, 11);
    let mut proposal = admission_proposal();
    let (class, norm) = candidate_class();
    let root = proposal.artifact_root;
    let model = class.class_id(&root);
    proposal.model = model;
    proposal.readout.final_norm = norm;
    let space = PalwTirStepSpaceV1::new(&class).unwrap();
    proposal.descriptor = ReadoutBinding::from_step_space(&space, norm).unwrap().instance_descriptor(
        proposal.readout.manifest,
        model,
        &proposal.readout.scales,
    );
    let job = palw_tir_canonical_context_v1(&class, model, palw_tir_attempt_canonical_v1(&class).unwrap()).unwrap();
    let mut object = crate::palw_tir_admission_v1::palw_tir_post_genesis_registration_v1(
        class,
        job,
        root,
        0,
        u128::MAX / 2,
        5,
        0,
        identity::discriminator(),
        vec![],
        u64::MAX,
    )
    .unwrap();
    let source = identity::Source { uri: "https://huggingface.co/owner/model".into(), revision: "a".repeat(40) };
    let signer = ml_dsa_87::generate_key_pair([42; 32]);
    let key = signer.verification_key.as_slice();
    let terms = identity::commitment(&proposal, &source);
    let message = identity::message(h64(1), terms, key, &object).unwrap();
    let signature = ml_dsa_87::sign(&signer.signing_key, message.as_byte_slice(), identity::CONTEXT, [9; 32]).unwrap();
    let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. } = &mut object else { unreachable!() };
    admission.signature = identity::encode(&source, terms, key, signature.as_slice()).unwrap();
    proposal.registration_ref = registration::registration_ref(&object).unwrap();
    let extras = PalwTransitionExtrasV1 {
        current_protocol_cut: Some(10),
        bondless_model_registration: true,
        private_common_admission: true,
        common_admission_kernel: Some(proposal.kernel_contract),
        ..Default::default()
    };
    let build = || TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    assert!(objects::apply_object(&mut build(), &point, &object).is_err());
    let mut pending = build();
    common_admission::record_opening(&mut pending, &opening, &proposal).unwrap();
    common_admission::stage_hf(&mut pending, &opening, &proposal, None, borsh::to_vec(&object).unwrap()).unwrap();
    assert!(pending.state.class(&model).is_none() && pending.state.moe3_market(model).is_none());
    let vote = AdmissionDecision { anchor: opening.block, proposal, yes: true, marker: [31; 64] };
    let branch = || TransitionBuilder::new(&pending.state, &p, false, false, false, false, &extras);
    let mut late = branch();
    assert!(common_admission::record_decision(&mut late, &ctx(20, 20, 20), &vote).is_err());
    let mut no = branch();
    common_admission::record_decision(&mut no, &point, &AdmissionDecision { yes: false, ..vote }).unwrap();
    assert!(no.state.class(&model).is_none() && no.state.moe3_market(model).is_none());
    let mut yes = branch();
    common_admission::record_decision(&mut yes, &point, &vote).unwrap();
    assert!(yes.state.class(&model).unwrap().registrant_bond.is_none());
    assert_eq!(yes.state.bonds, parent.bonds);
    assert_eq!(yes.state.hf_proposal_origin(model), Some((key.to_vec(), source)));
    assert_eq!(yes.state.moe3_market(model), Some(crate::palw_model_market_v1::moe3::MarketAmounts::at_registration()));
    assert!(yes.state.model_mining_authorized_at_cut(model, 11, Some(10)));
    assert!(common_admission::record_decision(&mut yes, &ctx(12, 12, 12), &vote).is_err());
    assert!(pending.state.class(&model).is_none() && pending.state.moe3_market(model).is_none());
}
