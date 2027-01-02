//! Arithmetic and native-binding regression preparation for RFC-0013 §10.
use super::*;
use misaka_palw_tir::{DType, Ref, TensorType, TirProgramV1, builder::ProgramBuilder};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn program() -> TirProgramV1 {
    let mut p = ProgramBuilder::new(4, 1 << 18);
    let embed = p.param("embed", DType::I8, &[4, 4], false);
    let mut pre = p.block("pre", vec![]);
    let row = pre.gather(embed, Ref::Input(0), 0, 0);
    let pre = pre.finish(&[row]);
    let mut post = p.block("post", vec![TensorType::fixed(DType::I8, &[4])]);
    let value = post.cast(Ref::CarryIn(0), DType::I32);
    post.commit(value);
    let Ref::Node(logits) = value else { unreachable!() };
    let post = post.finish(&[]);
    let mut p = p.finish(pre, vec![], post, logits);
    p.logits_scheme_id = crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
    misaka_palw_tir::validate::validate(&p).unwrap();
    p
}
fn policy(program: &TirProgramV1) -> CanonicalMeterPolicyV1 {
    CanonicalMeterPolicyV1 {
        version: VERSION,
        primitive_set: Hash64::from_bytes(program.prim_set_id),
        table: CanonicalCostTableV1 { version: VERSION, matmul_mac: 1, elementwise: 1, transcendental: 1, weight_dtype_priced: true },
        reference: CanonicalJobGeometryV1 { input_tokens: 2, generated_tokens: 2 },
        reference_contract: h(1),
        work_unit: 10,
        max_program_bytes: 256 * 1024,
        max_logical_nodes: 128,
        max_positions: 32,
        max_route_facts: 32,
        max_route_values: 64,
        max_facts_bytes: 4096,
        max_ccu: 1_000_000,
    }
}
fn facts() -> CanonicalExecutionFactsV1 {
    CanonicalExecutionFactsV1 {
        version: VERSION,
        input_tokens: 2,
        generated_tokens: 2,
        stop: CanonicalStopV1::Limit,
        last_token: 1,
        reused_prefix: None,
        routes: Vec::new(),
    }
}
fn model(program: &TirProgramV1, policy: &CanonicalMeterPolicyV1) -> ModelWorkProfileV1 {
    ModelWorkProfileV1 {
        version: VERSION,
        network: h(2),
        model: h(3),
        artifact: h(4),
        tokenizer: h(5),
        descriptor: h(6),
        kernel_contract: h(7),
        graph: crate::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(&program.encode()),
        meter: policy.id(),
        reference_job: policy.reference_job_id(),
        maximum: CanonicalJobGeometryV1 { input_tokens: 4, generated_tokens: 4 },
        w_ref: 20,
        w_max: 44,
        work_unit: policy.work_unit,
        target_rule: crate::palw_minimal_economics_v1::target_rule_id(),
        reward_rule: crate::palw_minimal_economics_v1::reward_rule_id(),
    }
}
pub(super) fn test_work() -> (CanonicalJobSourceV1, VerifiedCanonicalJobWorkV1) {
    let program = program();
    let policy = policy(&program);
    let model = model(&program, &policy);
    let meter = model.check_program(&policy, &program.encode()).unwrap();
    let facts = facts();
    let ccu = facts.check_meter(&meter).unwrap().ccu().unwrap();
    let source = CanonicalJobSourceV1 {
        network: model.network,
        profile: h(8),
        registration_id: h(9),
        claim: h(10),
        work_key: h(11),
        original_block: h(12),
        execution_contract: h(13),
        model: model.model,
        four_roots: [h(14); 4],
    };
    source.validate().unwrap();
    let binding = WorkAccountingBindingV1 {
        model_version: h(15),
        meter: policy.id(),
        work_profile: model.id(),
        facts: facts.id(),
        ccu,
        job_max: model.w_max,
    };
    (source, VerifiedCanonicalJobWorkV1 { source, binding })
}

#[test]
fn qf1_decision_positions_do_not_execute_the_last_output_again() {
    let program = program();
    let policy = policy(&program);
    let meter = CheckedTirMeterV1::compile(&program.encode(), policy).unwrap();
    // Each body position gathers 4 elements; each generated decision casts 4.
    for (input, generated, expected) in [(1, 1, 8), (2, 1, 12), (2, 2, 20), (4, 4, 44)] {
        assert_eq!(
            meter.work(CanonicalJobGeometryV1 { input_tokens: input, generated_tokens: generated }).unwrap().ccu().unwrap(),
            expected
        );
    }
    assert!(meter.work(CanonicalJobGeometryV1 { input_tokens: 0, generated_tokens: 1 }).is_err());
    assert!(meter.work(CanonicalJobGeometryV1 { input_tokens: 32, generated_tokens: 2 }).is_err());
}
#[test]
fn bft_cannot_admit_under_or_overstated_reference_or_maximum_ccu() {
    let program = program();
    let policy = policy(&program);
    let valid = model(&program, &policy);
    valid.check_program(&policy, &program.encode()).unwrap();
    for delta in [-1i128, 1] {
        let mut wrong = valid;
        wrong.w_ref = (wrong.w_ref as i128 + delta) as u128;
        assert!(wrong.check_program(&policy, &program.encode()).is_err());
        let mut wrong = valid;
        wrong.w_max = (wrong.w_max as i128 + delta) as u128;
        assert!(wrong.check_program(&policy, &program.encode()).is_err());
    }
    let mut wrong = valid;
    wrong.meter = h(91);
    assert!(wrong.check_program(&policy, &program.encode()).is_err());
    let mut wrong = valid;
    wrong.graph = h(92);
    assert!(wrong.check_program(&policy, &program.encode()).is_err());
}
#[test]
fn facts_are_committed_separately_from_an_equal_total() {
    let program = program();
    let meter = CheckedTirMeterV1::compile(&program.encode(), policy(&program)).unwrap();
    let valid = facts();
    let mut other = valid.clone();
    other.last_token = 2;
    assert_eq!(valid.check_meter(&meter).unwrap().ccu().unwrap(), other.check_meter(&meter).unwrap().ccu().unwrap());
    assert_ne!(valid.id(), other.id());
    let (source, work) = test_work();
    let mut another = source;
    another.claim = h(99);
    assert_ne!(work.source_scope(), another.id());
}
#[test]
fn unrecognized_prefix_and_fake_expert_work_are_rejected() {
    let program = program();
    let meter = CheckedTirMeterV1::compile(&program.encode(), policy(&program)).unwrap();
    let mut prefix = facts();
    prefix.reused_prefix =
        Some(PrefixOriginV1 { claim: h(1), work_key: h(2), execution_contract: h(3), state_root: h(4), through_position: 1 });
    assert!(prefix.check_meter(&meter).is_err());
    let mut extra = facts();
    extra.routes.push(CanonicalRouteFactV1 { position: 0, occurrence: 0, node: 0, indices: vec![0] });
    assert!(extra.check_meter(&meter).is_err());
}
#[test]
fn graph_and_meter_resource_caps_are_checked_before_accounting() {
    let program = program();
    let mut policy = policy(&program);
    policy.max_logical_nodes = 1;
    assert!(CheckedTirMeterV1::compile(&program.encode(), policy).is_err());
    let mut policy = self::policy(&program);
    policy.max_program_bytes = 1;
    assert!(CheckedTirMeterV1::compile(&program.encode(), policy).is_err());
}

#[test]
fn canonical_meter_preserves_tir_topk_commit_requirement_for_objective_refutation() {
    let mut b = ProgramBuilder::new(4, 1 << 18);
    let scores = b.param("scores", DType::I32, &[4], false);
    let mut pre = b.block("route", vec![]);
    let ids = pre.topk(scores, 0, 2);
    let value = pre.cast(ids, DType::I32);
    let pre = pre.finish(&[value]);
    let mut post = b.block("post", vec![TensorType::fixed(DType::I32, &[2])]);
    let logits = post.cast(Ref::CarryIn(0), DType::I32);
    post.commit(logits);
    let Ref::Node(logits) = logits else { unreachable!() };
    let post = post.finish(&[]);
    let mut program = b.finish(pre, vec![], post, logits);
    program.logits_scheme_id = crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes();
    let p = policy(&program);
    CheckedTirMeterV1::compile(&program.encode(), p).unwrap();
    // Every TopK is already a mandatory commitment in PALW-TIR-11.
    // The CCU opening must retain that validation, including hand-made graphs.
    program.blocks[0].nodes[0].commit = false;
    assert!(misaka_palw_tir::validate::validate(&program).is_err());
    assert!(CheckedTirMeterV1::compile(&program.encode(), p).is_err());
}

#[test]
fn streaming_ccu_digest_preserves_original_canonical_bytes() {
    let facts = facts();
    let domain = b"MISAKA/CanonicalCCU/execution-facts/v1";
    let expected =
        Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(&facts).unwrap()).finalize().into());
    assert_eq!(facts.id(), expected);
    let mut sized = facts.clone();
    sized.routes.push(CanonicalRouteFactV1 { position: 0, occurrence: 0, node: 0, indices: (0..32).collect() });
    let mut bounded = policy(&program());
    bounded.max_facts_bytes = u32::try_from(borsh::object_length(&sized).unwrap()).unwrap();
    bounded.validate().unwrap();
    sized.check_bounds(&bounded).unwrap();
    bounded.max_facts_bytes -= 1;
    assert!(sized.check_bounds(&bounded).is_err());
}

mod additional_regressions {
    use super::*;
    use misaka_palw_tir::{
        DType, TensorType, TirProgramV1,
        prim::Prim,
        program::{Block, HISTORY_BOUND_V1_SMALL, Node, Ref, Schedule, TIR_PROGRAM_VERSION_V1},
    };
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn small_program() -> TirProgramV1 {
        let program = TirProgramV1 {
            version: TIR_PROGRAM_VERSION_V1,
            prim_set_id: misaka_palw_tir::prim::PRIM_SET_ID_V1,
            token_bound: 16,
            history_bound: HISTORY_BOUND_V1_SMALL,
            params: vec![],
            consts: vec![],
            states: vec![],
            blocks: vec![
                Block {
                    name: "pre".into(),
                    carry_in: vec![],
                    nodes: vec![
                        Node { prim: Prim::Cast, inputs: vec![Ref::Input(0)], out: TensorType::scalar(DType::I32), commit: false },
                        Node {
                            prim: Prim::Broadcast,
                            inputs: vec![Ref::Node(0)],
                            out: TensorType::fixed(DType::I32, &[16]),
                            commit: true,
                        },
                    ],
                    carry_out: vec![1],
                },
                Block {
                    name: "post".into(),
                    carry_in: vec![TensorType::fixed(DType::I32, &[16])],
                    nodes: vec![Node {
                        prim: Prim::Reshape,
                        inputs: vec![Ref::CarryIn(0)],
                        out: TensorType::fixed(DType::I32, &[16]),
                        commit: true,
                    }],
                    carry_out: vec![],
                },
            ],
            schedule: Schedule { pre: 0, layers: vec![], post: 1 },
            logits: 0,
            logits_scheme_id: crate::palw_step_refute::tiled_logits_scheme_id_v1().as_bytes(),
        };
        // RFC-0013 §10.4 retains the native TIR normal form before metering.
        misaka_palw_tir::validate::validate(&program).unwrap();
        program
    }
    pub(super) fn test_policy() -> CanonicalMeterPolicyV1 {
        CanonicalMeterPolicyV1 {
            version: VERSION,
            primitive_set: Hash64::from_bytes(misaka_palw_tir::prim::PRIM_SET_ID_V1),
            table: CanonicalCostTableV1 {
                version: VERSION,
                matmul_mac: 1,
                elementwise: 1,
                transcendental: 4,
                weight_dtype_priced: true,
            },
            reference: CanonicalJobGeometryV1 { input_tokens: 3, generated_tokens: 2 },
            reference_contract: h(72),
            work_unit: 100,
            max_program_bytes: 65536,
            max_logical_nodes: 8192,
            max_positions: 4096,
            max_route_facts: 8192,
            max_route_values: 65536,
            max_facts_bytes: 524288,
            max_ccu: 1_000_000_000_000,
        }
    }
    fn facts() -> CanonicalExecutionFactsV1 {
        CanonicalExecutionFactsV1 {
            version: VERSION,
            input_tokens: 3,
            generated_tokens: 2,
            stop: CanonicalStopV1::Limit,
            last_token: 7,
            reused_prefix: None,
            routes: vec![],
        }
    }
    #[test]
    fn qf1_positions_and_post_stage_are_exact() {
        let meter = CheckedTirMeterV1::compile(&small_program().encode(), test_policy()).unwrap();
        for (p, d, w) in [(1, 1, 33), (4, 1, 84), (3, 2, 100), (3, 3, 133)] {
            assert_eq!(meter.work(CanonicalJobGeometryV1 { input_tokens: p, generated_tokens: d }).unwrap().ccu().unwrap(), w);
        }
        assert!(meter.work(CanonicalJobGeometryV1 { input_tokens: 0, generated_tokens: 1 }).is_err());
        assert!(meter.work(CanonicalJobGeometryV1 { input_tokens: 1, generated_tokens: 0 }).is_err());
        assert!(meter.work(CanonicalJobGeometryV1 { input_tokens: 4096, generated_tokens: 2 }).is_err());
    }

    #[test]
    fn extra_committed_padding_does_not_increase_ccu() {
        let original = small_program();
        let mut padded = original.clone();
        padded.blocks[0].nodes.push(Node {
            prim: Prim::Add,
            inputs: vec![Ref::Node(0), Ref::Node(0)],
            out: TensorType::scalar(DType::I32),
            commit: true,
        });
        let policy = test_policy();
        let a = CheckedTirMeterV1::compile(&original.encode(), policy).unwrap().work(policy.reference).unwrap();
        let b = CheckedTirMeterV1::compile(&padded.encode(), policy).unwrap().work(policy.reference).unwrap();
        assert_eq!(a, b);
    }
    #[test]
    fn unknown_primitive_set_and_unmetered_select_fail_closed() {
        let mut p = small_program();
        let policy = test_policy();
        let mut mismatched_policy = policy;
        mismatched_policy.primitive_set = h(99);
        assert_eq!(CheckedTirMeterV1::compile(&p.encode(), mismatched_policy).err().unwrap().kind(), io::ErrorKind::Unsupported);
        // An unknown graph primitive set fails canonical TIR decoding first.
        p.prim_set_id = h(99).as_bytes();
        assert_eq!(CheckedTirMeterV1::compile(&p.encode(), policy).err().unwrap().kind(), io::ErrorKind::InvalidData);
        p = small_program();
        p.blocks[0].nodes.insert(
            1,
            Node {
                prim: Prim::Compare { cmp: misaka_palw_tir::prim::Cmp::Eq },
                inputs: vec![Ref::Node(0), Ref::Node(0)],
                out: TensorType::scalar(DType::I8),
                commit: false,
            },
        );
        p.blocks[0].nodes.insert(
            2,
            Node {
                prim: Prim::Select,
                inputs: vec![Ref::Node(1), Ref::Node(0), Ref::Node(0)],
                out: TensorType::scalar(DType::I32),
                commit: false,
            },
        );
        p.blocks[0].nodes[3].inputs = vec![Ref::Node(2)];
        p.blocks[0].carry_out = vec![3];
        assert_eq!(CheckedTirMeterV1::compile(&p.encode(), policy).err().unwrap().kind(), io::ErrorKind::Unsupported);
    }
    #[test]
    fn facts_are_not_a_free_scalar_or_cache_claim() {
        let meter = CheckedTirMeterV1::compile(&small_program().encode(), test_policy()).unwrap();
        let mut f = facts();
        assert_eq!(f.check_meter(&meter).unwrap().ccu().unwrap(), 100);
        let original = f.id();
        f.last_token += 1;
        assert_ne!(f.id(), original);
        f.reused_prefix =
            Some(PrefixOriginV1 { claim: h(22), work_key: h(23), execution_contract: h(24), state_root: h(25), through_position: 1 });
        assert_eq!(f.check_meter(&meter).unwrap_err().kind(), io::ErrorKind::Unsupported);
        f.reused_prefix = None;
        f.routes.push(CanonicalRouteFactV1 { position: 0, occurrence: 0, node: 0, indices: vec![0] });
        assert!(f.check_meter(&meter).is_err());
        let v = CanonicalWorkVectorV1 { arithmetic: [u128::MAX, 1, 0, 0, 0, 0, 0], ..Default::default() };
        assert!(v.ccu().is_err());
    }

    pub(super) fn model_fixture() -> (ModelWorkProfileV1, CanonicalMeterPolicyV1, Vec<u8>) {
        let policy = test_policy();
        let program = small_program().encode();
        let maximum = CanonicalJobGeometryV1 { input_tokens: 4, generated_tokens: 3 };
        let meter = CheckedTirMeterV1::compile(&program, policy).unwrap();
        let model = ModelWorkProfileV1 {
            version: VERSION,
            network: h(1),
            model: h(8),
            artifact: h(31),
            tokenizer: h(32),
            descriptor: h(33),
            kernel_contract: h(34),
            graph: crate::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(&program),
            meter: policy.id(),
            reference_job: policy.reference_job_id(),
            maximum,
            w_ref: meter.work(policy.reference).unwrap().ccu().unwrap(),
            w_max: meter.work(maximum).unwrap().ccu().unwrap(),
            work_unit: policy.work_unit,
            target_rule: crate::palw_minimal_economics_v1::target_rule_id(),
            reward_rule: crate::palw_minimal_economics_v1::reward_rule_id(),
        };
        model.check_program(&policy, &program).unwrap();
        (model, policy, program)
    }
    #[test]
    fn topk_facts_cover_exact_live_positions_and_keep_non_scalar_identity() {
        let mut p = small_program();
        p.blocks[1].nodes = vec![
            Node {
                prim: Prim::TopK { axis: 0, k: 2 },
                inputs: vec![Ref::CarryIn(0)],
                out: TensorType::fixed(DType::Idx, &[2]),
                commit: true,
            },
            Node { prim: Prim::Cast, inputs: vec![Ref::Node(0)], out: TensorType::fixed(DType::I32, &[2]), commit: false },
            Node { prim: Prim::Reshape, inputs: vec![Ref::Node(1)], out: TensorType::fixed(DType::I32, &[1, 2]), commit: false },
            Node { prim: Prim::Broadcast, inputs: vec![Ref::Node(2)], out: TensorType::fixed(DType::I32, &[8, 2]), commit: false },
            Node { prim: Prim::Reshape, inputs: vec![Ref::Node(3)], out: TensorType::fixed(DType::I32, &[16]), commit: true },
        ];
        p.logits = 4;
        let meter = CheckedTirMeterV1::compile(&p.encode(), test_policy()).unwrap();
        let mut f = facts();
        f.routes = (2..4).map(|position| CanonicalRouteFactV1 { position, occurrence: 1, node: 0, indices: vec![1, 3] }).collect();
        let baseline = f.check_meter(&meter).unwrap();
        assert_eq!(baseline.ccu().unwrap(), 204);
        let identity = f.id();
        f.routes[0].indices = vec![2, 4];
        assert_eq!(f.check_meter(&meter).unwrap(), baseline);
        assert_ne!(f.id(), identity, "equal CCU must not erase false local routing facts");
        f.routes[0].indices = vec![2, 2];
        assert!(f.check_meter(&meter).is_err());
        f.routes[0].indices = vec![1, 3];
        f.routes[0].position = 1;
        assert!(f.check_meter(&meter).is_err());
        f.routes[0].position = 2;
        f.routes.pop();
        assert!(f.check_meter(&meter).is_err());
    }
    #[test]
    fn admitted_reference_and_maximum_are_node_derived_not_registrar_scalars() {
        let (model, policy, program) = model_fixture();
        for change in [1i128, -1] {
            let mut bad = model;
            bad.w_ref = (bad.w_ref as i128 + change) as u128;
            assert!(bad.check_program(&policy, &program).is_err());
            let mut bad = model;
            bad.w_max = (bad.w_max as i128 + change) as u128;
            assert!(bad.check_program(&policy, &program).is_err());
        }
        let mut changed = policy;
        changed.reference.generated_tokens += 1;
        assert!(model.check_program(&changed, &program).is_err());
        let mut changed = program;
        changed.push(0);
        assert!(model.check_program(&policy, &changed).is_err());
    }
}

pub(super) fn genesis_work_fixture() -> (ModelWorkProfileV1, CanonicalMeterPolicyV1, Vec<u8>) {
    let p = program();
    let meter = policy(&p);
    (model(&p, &meter), meter, p.encode())
}
