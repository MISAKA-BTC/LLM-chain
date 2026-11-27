//! P[head, history] · V[history, kv_head, width] in the ordinary Fast64 MatMul.
#![cfg(all(feature = "metal", target_os = "macos"))]
use misaka_palw_tir::{DType, Prim};
use misaka_palw_tir_exec::{
    Buf, Slice,
    fused::metal::{
        metal_available, metal_buffer_stats, metal_value_dispatches, set_metal_backend, set_metal_buffer_budget,
        set_metal_scores_enabled,
    },
    kernels::{Opd, Scratch, matmul::matmul},
    layout::Layout,
    plan::{Acc, NodePlan},
};

struct ValueCase {
    history: usize,
    p: Vec<i32>,
    v: Vec<i16>,
    node: NodePlan,
}

impl ValueCase {
    fn new(history: usize) -> Self {
        // Mixed signs and values beyond Q24 put the 64-bit product and the
        // combination of independent partial sums under stress.
        let p = (0..5 + 32 * history).map(|i| if i % 3 == 0 { i32::MIN + i as i32 } else { i32::MAX - i as i32 }).collect();
        let v = (0..7 + history * 8 * 128).map(|i| (i as u16).wrapping_mul(129) as i16).collect();
        Self { history, p, v, node: NodePlan::for_kernel(Prim::MatMul, DType::I64, Acc::Fast64) }
    }
    fn run(&self, broadcast: bool, scratch: &mut Scratch, out: &mut Buf) {
        let a = Opd { data: Slice::I32(&self.p), layout: Layout::contiguous_at(&[if broadcast { 1 } else { 8 }, 4, self.history], 5) };
        let b = Opd { data: Slice::I16(&self.v), layout: Layout::contiguous_at(&[self.history, 8, 128], 7).transposed(&[1, 0, 2]) };
        matmul(&self.node, &a, &b, &[8, 4, 128], out, scratch).unwrap();
    }
}

#[test]
fn tiled_grouped_values_match_all_8192_positions() {
    if !metal_available() {
        return;
    }
    let case = ValueCase::new(8192);
    let mut scratch = Scratch::default();
    let mut cpu = Buf::default();
    let mut gpu = Buf::default();
    set_metal_backend(false).unwrap();
    case.run(false, &mut scratch, &mut cpu);
    set_metal_backend(true).unwrap();
    case.run(false, &mut scratch, &mut gpu);
    assert_eq!(metal_value_dispatches(), 0);
    set_metal_scores_enabled(true);
    let cap = 256 << 10;
    set_metal_buffer_budget(cap).unwrap();
    // The first pass includes the self-test. Count transfers on the warm pass.
    case.run(false, &mut scratch, &mut gpu);
    let before = metal_buffer_stats();
    let commands = metal_value_dispatches();
    case.run(false, &mut scratch, &mut gpu);
    let commands = metal_value_dispatches() - commands;
    assert!(commands > 1);
    assert!(gpu.slice().to_i128s() == cpu.slice().to_i128s());
    let after = metal_buffer_stats();
    assert!(
        after.peak_allocated_bytes > 0 && after.peak_allocated_bytes <= after.peak_reserved_bytes && after.peak_reserved_bytes <= cap
    );
    assert_eq!(after.host_to_shared_copy_bytes - before.host_to_shared_copy_bytes, (8192 * (32 * 4 + 8 * 128 * 2)) as u64);
    assert_eq!(after.shared_to_host_copy_bytes - before.shared_to_host_copy_bytes, (commands * 32 * 128 * 8) as u64);
    println!(
        "positions=8192 outputs=4096 commands={commands} peak_reserved={} peak_allocated={}",
        after.peak_reserved_bytes, after.peak_allocated_bytes
    );
    // The shape broadcasts P across KV heads. Use the ordinary stride-aware route.
    set_metal_backend(false).unwrap();
    case.run(true, &mut scratch, &mut cpu);
    set_metal_backend(true).unwrap();
    let before = metal_value_dispatches();
    case.run(true, &mut scratch, &mut gpu);
    assert!(gpu.slice().to_i128s() == cpu.slice().to_i128s());
    assert_eq!(metal_value_dispatches(), before);
    interrupt_and_shrink_before_next_value_tile();
    case.run(false, &mut scratch, &mut gpu);
    set_metal_backend(false).unwrap();
    case.run(false, &mut scratch, &mut cpu);
    assert!(gpu.slice().to_i128s() == cpu.slice().to_i128s());
}

// Called inside the single device test because the process heap cap only shrinks.
fn interrupt_and_shrink_before_next_value_tile() {
    use misaka_palw_tir::{Ref, TensorType, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
    use misaka_palw_tir_exec::{NoSink, NodeValue, ParamData, StepSink, TirExecutor, TirParams, TirPlan};
    let mut program = ProgramBuilder::new(4096, HISTORY_BOUND_V1_SMALL);
    let p = program.param("p", DType::I32, &[8, 4, 1024], false);
    let v = program.param("v", DType::I16, &[1024, 8, 128], false);
    let mut pre = program.block("pre", vec![]);
    let q = pre.reshape_fixed(p, &[8, 4, 1024]);
    let pre = pre.finish(&[q]);
    let mut post = program.block("post", vec![TensorType::fixed(DType::I32, &[8, 4, 1024])]);
    let transposed = post.transpose(v, &[1, 0, 2]);
    let sum = post.matmul(Ref::CarryIn(0), transposed, DType::I64);
    let flat = post.reshape_fixed(sum, &[4096]);
    let logits = post.clamp(flat, i32::MIN as i64, i32::MAX as i64, DType::I32);
    let Ref::Node(index) = post.commit(logits) else { unreachable!() };
    let post = post.finish(&[]);
    let plan = TirPlan::compile(&program.finish(pre, vec![], post, index)).unwrap();
    let mut params = TirParams::new(&plan);
    // A lost first tile or a double-counted partial sum is visible in the logits.
    for (j, buf) in [Buf::I32(vec![1; 32 * 1024]), Buf::I16(vec![3; 1024 * 8 * 128])].into_iter().enumerate() {
        params.insert(&plan, j as u16, None, ParamData::from_buf(buf).unwrap()).unwrap();
    }
    struct AfterFirst {
        before: usize,
        shrink: bool,
    }
    impl StepSink for AfterFirst {
        fn check_execution(&self) -> misaka_palw_tir::TirResult<()> {
            if metal_value_dispatches() > self.before {
                if !self.shrink {
                    return Err(misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, "cancelled at value tile"));
                }
                set_metal_buffer_budget(1).unwrap();
            }
            Ok(())
        }
        fn node(&mut self, _: &NodeValue<'_>) {}
    }
    let mut exec = TirExecutor::new(&plan, &params).unwrap();
    let before = metal_value_dispatches();
    let err = exec.step(0, &mut AfterFirst { before, shrink: false }).unwrap_err();
    assert_eq!(err.msg, "cancelled at value tile");
    assert_eq!(exec.pos(), 0);
    assert_eq!(metal_value_dispatches(), before + 1);
    let before = metal_value_dispatches();
    exec.step(0, &mut AfterFirst { before, shrink: true }).unwrap();
    assert_eq!(exec.pos(), 1);
    assert_eq!(metal_value_dispatches(), before + 1);
    assert_eq!(exec.logits().1.to_i128s(), vec![3072; 4096]);
    exec.step(0, &mut NoSink).unwrap();
    assert_eq!(exec.logits().1.to_i128s(), vec![3072; 4096]);
}

#[test]
#[ignore = "device timing; run with an optimized executor and --ignored --nocapture"]
fn time_qf1_value_matmul() {
    assert!(metal_available());
    set_metal_buffer_budget(4 << 20).unwrap();
    set_metal_scores_enabled(true);
    for history in [8, 128, 1024, 8192] {
        let case = ValueCase::new(history);
        let mut scratch = Scratch::default();
        let mut out = Buf::default();
        let mut expected = None;
        let mut times = [Vec::new(), Vec::new()];
        for iter in 0..10 {
            for i in 0..2 {
                let backend = (iter + i) % 2;
                set_metal_backend(backend == 1).unwrap();
                let before = metal_value_dispatches();
                let start = std::time::Instant::now();
                case.run(false, &mut scratch, &mut out);
                let ns = start.elapsed().as_nanos();
                assert_eq!(metal_value_dispatches() > before, backend == 1);
                let Buf::I64(values) = &out else { panic!("expected i64 values") };
                assert!(values == expected.get_or_insert_with(|| values.clone()));
                if iter != 0 {
                    times[backend].push(ns);
                }
            }
        }
        for t in &mut times {
            t.sort_unstable();
        }
        println!(
            "history={history} rayon_threads={} cpu_median_ns={} metal_median_ns={}",
            rayon::current_num_threads(),
            times[0][4],
            times[1][4]
        );
    }
    set_metal_backend(false).unwrap();
}
