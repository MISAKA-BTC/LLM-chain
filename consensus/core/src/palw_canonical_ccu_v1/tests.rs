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
    TirProgramV1 {
        version: TIR_PROGRAM_VERSION_V1,
        prim_set_id: h(71).as_bytes(),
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
    }
}
pub(super) fn test_policy() -> CanonicalMeterPolicyV1 {
    CanonicalMeterPolicyV1 {
        version: VERSION,
        primitive_set: h(71),
        table: CanonicalCostTableV1 { version: VERSION, matmul_mac: 1, elementwise: 1, transcendental: 4, weight_dtype_priced: true },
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
/// Test-only identities; arithmetic is from a real validated graph.
pub(super) fn test_work() -> (CanonicalJobSourceV1, VerifiedCanonicalJobWorkV1) {
    let p = small_program();
    let policy = test_policy();
    let meter = CheckedTirMeterV1::compile(&p.encode(), policy).unwrap();
    let facts = facts();
    let work = facts.check_meter(&meter).unwrap();
    assert_eq!(work.ccu().unwrap(), 100);
    let source = CanonicalJobSourceV1 {
        network: h(1),
        profile: h(2),
        registration_id: h(3),
        claim: h(4),
        work_key: h(5),
        original_block: h(6),
        execution_contract: h(7),
        model: h(8),
        four_roots: [h(9), h(10), h(11), h(12)],
    };
    let binding = WorkAccountingBindingV1 {
        model_version: h(13),
        meter: policy.id(),
        work_profile: h(14),
        facts: facts.id(),
        ccu: work.ccu().unwrap(),
        job_max: 200,
    };
    (source, VerifiedCanonicalJobWorkV1 { source, binding })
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
    p.prim_set_id = h(99).as_bytes();
    assert_eq!(CheckedTirMeterV1::compile(&p.encode(), policy).err().unwrap().kind(), io::ErrorKind::Unsupported);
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
