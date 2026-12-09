//! Arithmetic and native-binding regression preparation for RFC-0013 §10.
use super::*;
use misaka_palw_tir::{DType, Ref, TensorType, TirProgramV1, builder::ProgramBuilder};

fn h(n:u64)->Hash64 { Hash64::from_u64_word(n) }

fn program()->TirProgramV1 {
    let mut p=ProgramBuilder::new(4,1<<18);
    let embed=p.param("embed",DType::I8,&[4,4],false);
    let mut pre=p.block("pre",vec![]);
    let row=pre.gather(embed,Ref::Input(0),0,0);
    let pre=pre.finish(&[row]);
    let mut post=p.block("post",vec![TensorType::fixed(DType::I8,&[4])]);
    let value=post.cast(Ref::CarryIn(0),DType::I32);
    post.commit(value);
    let Ref::Node(logits)=value else{unreachable!()};
    let post=post.finish(&[]);
    let mut p=p.finish(pre,vec![],post,logits);
    p.logits_scheme_id=crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
    misaka_palw_tir::validate::validate(&p).unwrap();
    p
}
fn policy(program:&TirProgramV1)->CanonicalMeterPolicyV1 {
    CanonicalMeterPolicyV1 {version:VERSION,primitive_set:Hash64::from_bytes(program.prim_set_id),
        table:CanonicalCostTableV1{version:VERSION,matmul_mac:1,elementwise:1,transcendental:1,weight_dtype_priced:true},
        reference:CanonicalJobGeometryV1{input_tokens:2,generated_tokens:2},reference_contract:h(1),work_unit:10,
        max_program_bytes:256*1024,max_logical_nodes:128,max_positions:32,max_route_facts:32,max_route_values:64,
        max_facts_bytes:4096,max_ccu:1_000_000}
}
fn facts()->CanonicalExecutionFactsV1 {
    CanonicalExecutionFactsV1{version:VERSION,input_tokens:2,generated_tokens:2,stop:CanonicalStopV1::Limit,
        last_token:1,reused_prefix:None,routes:Vec::new()}
}
fn model(program:&TirProgramV1,policy:&CanonicalMeterPolicyV1)->ModelWorkProfileV1 {
    ModelWorkProfileV1 {version:VERSION,network:h(2),model:h(3),artifact:h(4),tokenizer:h(5),
        descriptor:h(6),kernel_contract:h(7),graph:crate::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(&program.encode()),
        meter:policy.id(),reference_job:policy.reference_job_id(),
        maximum:CanonicalJobGeometryV1{input_tokens:4,generated_tokens:4},
        w_ref:20,w_max:44,work_unit:policy.work_unit,
        target_rule:crate::palw_minimal_economics_v1::target_rule_id(),
        reward_rule:crate::palw_minimal_economics_v1::reward_rule_id()}
}
pub(super) fn test_work()->(CanonicalJobSourceV1,VerifiedCanonicalJobWorkV1) {
    let program=program();let policy=policy(&program);
    let model=model(&program,&policy);
    let meter=model.check_program(&policy,&program.encode()).unwrap();
    let facts=facts();let ccu=facts.check_meter(&meter).unwrap().ccu().unwrap();
    let source=CanonicalJobSourceV1{network:model.network,profile:h(8),registration_id:h(9),claim:h(10),
        work_key:h(11),original_block:h(12),execution_contract:h(13),model:model.model,four_roots:[h(14);4]};
    source.validate().unwrap();
    let binding=WorkAccountingBindingV1{model_version:h(15),meter:policy.id(),work_profile:model.id(),
        facts:facts.id(),ccu,job_max:model.w_max};
    (source,VerifiedCanonicalJobWorkV1{source,binding})
}

#[test]
fn qf1_decision_positions_do_not_execute_the_last_output_again() {
    let program=program();let policy=policy(&program);
    let meter=CheckedTirMeterV1::compile(&program.encode(),policy).unwrap();
    // Each body position gathers 4 elements; each generated decision casts 4.
    for (input,generated,expected) in [(1,1,8),(2,1,12),(2,2,20),(4,4,44)] {
        assert_eq!(meter.work(CanonicalJobGeometryV1{input_tokens:input,generated_tokens:generated})
            .unwrap().ccu().unwrap(),expected);
    }
    assert!(meter.work(CanonicalJobGeometryV1{input_tokens:0,generated_tokens:1}).is_err());
    assert!(meter.work(CanonicalJobGeometryV1{input_tokens:32,generated_tokens:2}).is_err());
}
#[test]
fn bft_cannot_admit_under_or_overstated_reference_or_maximum_ccu() {
    let program=program();let policy=policy(&program);let valid=model(&program,&policy);
    valid.check_program(&policy,&program.encode()).unwrap();
    for delta in [-1i128,1] {
        let mut wrong=valid;wrong.w_ref=(wrong.w_ref as i128+delta)as u128;
        assert!(wrong.check_program(&policy,&program.encode()).is_err());
        let mut wrong=valid;wrong.w_max=(wrong.w_max as i128+delta)as u128;
        assert!(wrong.check_program(&policy,&program.encode()).is_err());
    }
    let mut wrong=valid;wrong.meter=h(91);
    assert!(wrong.check_program(&policy,&program.encode()).is_err());
    let mut wrong=valid;wrong.graph=h(92);
    assert!(wrong.check_program(&policy,&program.encode()).is_err());
}
#[test]
fn facts_are_committed_separately_from_an_equal_total() {
    let program=program();let meter=CheckedTirMeterV1::compile(&program.encode(),policy(&program)).unwrap();
    let valid=facts();let mut other=valid.clone();other.last_token=2;
    assert_eq!(valid.check_meter(&meter).unwrap().ccu().unwrap(),other.check_meter(&meter).unwrap().ccu().unwrap());
    assert_ne!(valid.id(),other.id());
    let (source,work)=test_work();let mut another=source;another.claim=h(99);
    assert_ne!(work.source_scope(),another.id());
}
#[test]
fn unrecognized_prefix_and_fake_expert_work_are_rejected() {
    let program=program();let meter=CheckedTirMeterV1::compile(&program.encode(),policy(&program)).unwrap();
    let mut prefix=facts();
    prefix.reused_prefix=Some(PrefixOriginV1{claim:h(1),work_key:h(2),execution_contract:h(3),state_root:h(4),through_position:1});
    assert!(prefix.check_meter(&meter).is_err());
    let mut extra=facts();
    extra.routes.push(CanonicalRouteFactV1{position:0,occurrence:0,node:0,indices:vec![0]});
    assert!(extra.check_meter(&meter).is_err());
}
#[test]
fn graph_and_meter_resource_caps_are_checked_before_accounting() {
    let program=program();let mut policy=policy(&program);
    policy.max_logical_nodes=1;
    assert!(CheckedTirMeterV1::compile(&program.encode(),policy).is_err());
    let mut policy=self::policy(&program);policy.max_program_bytes=1;
    assert!(CheckedTirMeterV1::compile(&program.encode(),policy).is_err());
}


#[test]
fn canonical_meter_preserves_tir_topk_commit_requirement_for_objective_refutation() {
    let mut b=ProgramBuilder::new(4,1<<18);
    let scores=b.param("scores",DType::I32,&[4],false);
    let mut pre=b.block("route",vec![]);
    let ids=pre.topk(scores,0,2);
    let value=pre.cast(ids,DType::I32);
    let pre=pre.finish(&[value]);
    let mut post=b.block("post",vec![TensorType::fixed(DType::I32,&[2])]);
    let logits=post.cast(Ref::CarryIn(0),DType::I32);post.commit(logits);
    let Ref::Node(logits)=logits else{unreachable!()};
    let post=post.finish(&[]);
    let mut program=b.finish(pre,vec![],post,logits);
    program.logits_scheme_id=crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
    let p=policy(&program);
    CheckedTirMeterV1::compile(&program.encode(),p).unwrap();
    // Every TopK is already a mandatory commitment in PALW-TIR-11.
    // The CCU opening must retain that validation, including hand-made graphs.
    program.blocks[0].nodes[0].commit=false;
    assert!(misaka_palw_tir::validate::validate(&program).is_err());
    assert!(CheckedTirMeterV1::compile(&program.encode(),p).is_err());
}
