//! Execute the Q24 exponential as a normal committed TIR node on a bounded Metal heap.
#![cfg(all(feature = "metal", target_os = "macos"))]
use misaka_palw_tir::{DType, Ref, TensorType, arith, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
use misaka_palw_tir_exec::{
    Buf, NoSink, NodeValue, ParamData, StepSink, TirExecutor, TirParams, TirPlan,
    fused::metal::{
        metal_available, metal_buffer_stats, metal_exp_dispatches, set_metal_backend, set_metal_buffer_budget,
        set_metal_scores_enabled,
    },
};

#[test]
fn exponential_preserves_q24_boundaries_and_interrupts_between_tiles() {
    if !metal_available() {
        return;
    }
    const N: u32 = 32 * 8192;
    const LN2: i32 = 11629080;
    let mut x = vec![i32::MIN, i32::MAX, -1, 0, 1];
    for z in 0..=31 {
        for delta in [-1, 0, 1] {
            x.push(-z * LN2 + delta);
        }
    }
    let mut seed = 0xdeadbeefu32;
    while x.len() < N as usize {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        x.push(-((seed % (31 * LN2 as u32 + 1)) as i32));
    }
    let expected: Vec<i128> = x.iter().map(|&v| arith::int_exp(i128::from(v))).collect();
    let mut p = ProgramBuilder::new(N, HISTORY_BOUND_V1_SMALL);
    let input = p.param("q24", DType::I32, &[N], false);
    let mut pre = p.block("pre", vec![]);
    let src = pre.reshape_fixed(input, &[N]);
    let pre = pre.finish(&[src]);
    let mut post = p.block("post", vec![TensorType::fixed(DType::I32, &[N])]);
    let value = post.int_exp(Ref::CarryIn(0));
    let Ref::Node(index) = post.commit(value) else { unreachable!() };
    let post = post.finish(&[]);
    let plan = TirPlan::compile(&p.finish(pre, vec![], post, index)).unwrap();
    let mut params = TirParams::new(&plan);
    params.insert(&plan, 0, None, ParamData::from_buf(Buf::I32(x)).unwrap()).unwrap();
    let mut exec = TirExecutor::new(&plan, &params).unwrap();
    set_metal_backend(true).unwrap();
    exec.step(0, &mut NoSink).unwrap();
    assert!(exec.logits().1.to_i128s() == expected);
    assert_eq!(metal_exp_dispatches(), 0);
    set_metal_scores_enabled(true);
    set_metal_buffer_budget(256 << 10).unwrap();
    struct CancelAfter(usize);
    impl StepSink for CancelAfter {
        fn check_execution(&self) -> misaka_palw_tir::TirResult<()> {
            if metal_exp_dispatches() > self.0 {
                return Err(misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, "cancel after exponent tile"));
            }
            Ok(())
        }
        fn node(&mut self, _: &NodeValue<'_>) {}
    }
    assert_eq!(exec.step(0, &mut CancelAfter(0)).unwrap_err().msg, "cancel after exponent tile");
    assert_eq!(exec.pos(), 1);
    assert_eq!(metal_exp_dispatches(), 1);
    let before = metal_buffer_stats();
    exec.step(0, &mut NoSink).unwrap();
    assert!(exec.logits().1.to_i128s() == expected);
    let after = metal_buffer_stats();
    assert_eq!(after.host_to_shared_copy_bytes - before.host_to_shared_copy_bytes, u64::from(N) * 4);
    assert_eq!(after.shared_to_host_copy_bytes - before.shared_to_host_copy_bytes, u64::from(N) * 4);
    assert!(
        after.peak_allocated_bytes > 0
            && after.peak_allocated_bytes <= after.peak_reserved_bytes
            && after.peak_reserved_bytes <= 256 << 10
    );
    compare_qf1_softmax();
    let commands = metal_exp_dispatches();
    assert!(commands > 2);
    set_metal_buffer_budget(1).unwrap();
    exec.step(0, &mut NoSink).unwrap();
    assert!(exec.logits().1.to_i128s() == expected);
    assert_eq!(metal_exp_dispatches(), commands);
    set_metal_backend(false).unwrap();
}

fn compare_qf1_softmax() {
    const ROWS: u32 = 32;
    const HISTORY: u32 = 8192;
    const N: u32 = ROWS * HISTORY;
    let shape = [ROWS, HISTORY];
    let mut p = ProgramBuilder::new(N, HISTORY_BOUND_V1_SMALL);
    let input = p.param("scores", DType::I32, &shape, false);
    let mut pre = p.block("pre", vec![]);
    let src = pre.reshape_fixed(input, &shape);
    let pre = pre.finish(&[src]);
    let mut post = p.block("post", vec![TensorType::fixed(DType::I32, &shape)]);
    let weights = post.softmax_shifted(Ref::CarryIn(0), 0);
    let flat = post.reshape_fixed(weights, &[N]);
    let Ref::Node(index) = post.commit(flat) else { unreachable!() };
    let post = post.finish(&[]);
    let plan = TirPlan::compile(&p.finish(pre, vec![], post, index)).unwrap();
    let scores = (0..N)
        .map(|i| match i / HISTORY {
            0 => i32::MIN,
            1 if i % HISTORY == 0 => i32::MAX,
            1 => i32::MIN,
            _ => (i.wrapping_mul(2654435761) >> 2) as i32,
        })
        .collect();
    let mut params = TirParams::new(&plan);
    params.insert(&plan, 0, None, ParamData::from_buf(Buf::I32(scores)).unwrap()).unwrap();
    let mut exec = TirExecutor::new(&plan, &params).unwrap();
    set_metal_backend(false).unwrap();
    exec.step(0, &mut NoSink).unwrap();
    let reference = exec.logits().1.to_i128s();
    let before = metal_exp_dispatches();
    set_metal_backend(true).unwrap();
    exec.step(0, &mut NoSink).unwrap();
    assert!(exec.logits().1.to_i128s() == reference);
    let tiles = metal_exp_dispatches() - before;
    assert!(tiles > 0);
    eprintln!("QF1 softmax matched {N} CPU lanes with {tiles} Metal IntExp commands");
}
