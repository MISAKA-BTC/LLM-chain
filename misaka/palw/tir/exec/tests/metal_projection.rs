//! Normal MatMul dispatch, including a short final tile and non-multiple-of-64 contraction.
use misaka_palw_tir::{DType, Ref, TensorType, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
use misaka_palw_tir_exec::{
    Buf, NoSink, NodeValue, ParamData, StepSink, TirExecutor, TirParams, TirPlan,
    fused::metal::{
        metal_available, metal_buffer_stats, metal_counts, metal_fallback_input_bytes, set_metal_backend, set_metal_buffer_budget,
    },
};

fn projection(rows: u32, k: u32, lane: i16) -> (TirPlan, TirParams<'static>) {
    let mut p = ProgramBuilder::new(rows, HISTORY_BOUND_V1_SMALL);
    let x = p.param("activation", DType::I16, &[k], false);
    let w = p.param("weights", DType::I8, &[rows, k], false);
    let mut pre = p.block("pre", vec![]);
    let activation = pre.reshape_fixed(x, &[k]);
    let pre = pre.finish(&[activation]);
    let mut post = p.block("post", vec![TensorType::fixed(DType::I16, &[k])]);
    let col = post.reshape_fixed(Ref::CarryIn(0), &[k, 1]);
    let sums = post.matmul(w, col, DType::I64);
    let flat = post.reshape_fixed(sums, &[rows]);
    let scaled = post.shr(flat, 8, misaka_palw_tir::Rounding::Floor, DType::I64);
    let logits = post.clamp(scaled, i32::MIN as i64, i32::MAX as i64, DType::I32);
    let Ref::Node(index) = post.commit(logits) else { unreachable!() };
    let post = post.finish(&[]);
    let program = p.finish(pre, vec![], post, index);
    let plan = TirPlan::compile(&program).unwrap();
    let mut params = TirParams::new(&plan);
    let x = vec![lane; k as usize];
    let w = (0..rows)
        .flat_map(|r| {
            (0..k).map(move |i| match r % 3 {
                0 => i8::MIN,
                1 => i8::MAX,
                _ => ((i + r) % 251) as i8,
            })
        })
        .collect();
    for (i, buf) in [Buf::I16(x), Buf::I8(w)].into_iter().enumerate() {
        params.insert(&plan, i as u16, None, ParamData::from_buf(buf).unwrap()).unwrap();
    }
    (plan, params)
}

fn execute(plan: &TirPlan, params: &TirParams) -> Vec<i128> {
    let mut exec = TirExecutor::new(plan, params).unwrap();
    exec.step(0, &mut NoSink).unwrap();
    exec.logits().1.to_i128s()
}

struct StopWhen<F>(F);

impl<F: Fn() -> bool> StepSink for StopWhen<F> {
    fn check_execution(&self) -> misaka_palw_tir::TirResult<()> {
        if (self.0)() {
            return Err(misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, "test cancelled"));
        }
        Ok(())
    }
    fn node(&mut self, _: &NodeValue<'_>) {}
}

#[test]
fn tiled_fast64_projection_matches_cpu() {
    let k = 4095;
    let (plan, params) = projection(1025, k, i16::MIN);
    let run = || execute(&plan, &params);
    set_metal_backend(false).unwrap();
    let cpu = run();
    assert_eq!(&cpu[..2], &[(i128::from(k) * -128 * -32768) >> 8, (i128::from(k) * 127 * -32768) >> 8]);
    assert_eq!(cpu[1024], cpu[1]);
    let checks = std::cell::Cell::new(0);
    let mut interrupted = TirExecutor::new(&plan, &params).unwrap();
    let mut stop = StopWhen(|| {
        checks.set(checks.get() + 1);
        checks.get() == 3 // admission, first CPU batch, then cancellation before the tail row
    });
    assert_eq!(interrupted.step(0, &mut stop).unwrap_err().msg, "test cancelled");
    assert_eq!(interrupted.pos(), 0);
    interrupted.step(0, &mut NoSink).unwrap();
    assert_eq!(interrupted.logits().1.to_i128s(), cpu);
    if !metal_available() {
        eprintln!("no Metal adapter, skipping device comparison");
        return;
    }
    // Last safe lane-local i32 sum and first contraction needing i64.
    for k in [511 * 64, 511 * 64 + 1] {
        let (plan, params) = projection(6, k, i16::MIN);
        set_metal_backend(false).unwrap();
        let cpu = execute(&plan, &params);
        set_metal_backend(true).unwrap();
        let before = metal_counts().0;
        assert_eq!(execute(&plan, &params), cpu);
        assert!(metal_counts().0 > before);
    }
    set_metal_backend(true).unwrap();
    let before = metal_counts().0;
    let gpu = run();
    assert_eq!(metal_counts().0 - before, 2);
    assert_eq!(gpu, cpu);
    let budget = 256 << 10;
    set_metal_buffer_budget(budget).unwrap();
    let before = metal_counts().0;
    let mut interrupted = TirExecutor::new(&plan, &params).unwrap();
    assert_eq!(interrupted.step(0, &mut StopWhen(|| metal_counts().0 > before)).unwrap_err().msg, "test cancelled");
    assert_eq!(metal_counts().0 - before, 1);
    assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
    assert_eq!(interrupted.pos(), 0);
    interrupted.step(0, &mut NoSink).unwrap();
    assert_eq!(interrupted.logits().1.to_i128s(), cpu);
    let before = metal_counts().0;
    let prior = metal_buffer_stats();
    assert_eq!(run(), cpu);
    let commands = metal_counts().0 - before;
    assert!(commands > 2);
    let after = metal_buffer_stats();
    assert_eq!(after.heap_allocations - prior.heap_allocations, 1);
    assert_eq!(after.gemv_buffer_reuses - prior.gemv_buffer_reuses, (commands - 1) as u64);
    assert_eq!(after.retained_gemv_heap_bytes, 0);
    assert_eq!(after.host_to_shared_copy_bytes - prior.host_to_shared_copy_bytes, u64::from(k) * (1025 + 2));
    eprintln!("projection completed {commands} Metal tiles with one shared heap");

    // Interleave a different activation between two tiles of the first GEMV.
    let (other_plan, other_params) = projection(1025, k, 121);
    set_metal_backend(false).unwrap();
    let other_cpu = execute(&other_plan, &other_params);
    set_metal_backend(true).unwrap();
    let entered = std::cell::Cell::new(false);
    let mut outer = TirExecutor::new(&plan, &params).unwrap();
    outer
        .step(
            0,
            &mut StopWhen(|| {
                if metal_buffer_stats().retained_gemv_heap_bytes > 0 && !entered.replace(true) {
                    assert_eq!(execute(&other_plan, &other_params), other_cpu);
                }
                false
            }),
        )
        .unwrap();
    assert!(entered.get());
    assert_eq!(outer.logits().1.to_i128s(), cpu);
    assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
    std::thread::scope(|threads| {
        let first = threads.spawn(&run);
        let second = threads.spawn(|| execute(&other_plan, &other_params));
        assert_eq!(first.join().unwrap(), cpu);
        assert_eq!(second.join().unwrap(), other_cpu);
    });
    let measured = metal_buffer_stats();
    assert!(measured.peak_allocated_bytes > 0 && measured.peak_allocated_bytes <= measured.peak_reserved_bytes);
    assert!(measured.peak_reserved_bytes <= budget);
    let shrank = std::cell::Cell::new(false);
    let call_input_bytes = u64::from(k) * (1025 + 2);
    let fallback_before = metal_fallback_input_bytes();
    let mut shrinking = TirExecutor::new(&plan, &params).unwrap();
    let before = metal_counts().0;
    shrinking
        .step(
            0,
            &mut StopWhen(|| {
                if metal_buffer_stats().retained_gemv_heap_bytes > 0 && !shrank.replace(true) {
                    set_metal_buffer_budget(1).unwrap();
                    assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
                }
                false
            }),
        )
        .unwrap();
    assert!(shrank.get());
    assert_eq!(metal_fallback_input_bytes() - fallback_before, call_input_bytes);
    assert_eq!(metal_counts().0 - before, 1);
    assert_eq!(shrinking.logits().1.to_i128s(), cpu);
    assert!(set_metal_buffer_budget(budget).is_err());
    let before = metal_counts().0;
    assert_eq!(run(), cpu);
    assert_eq!(metal_counts().0, before);
    assert_eq!(metal_fallback_input_bytes() - fallback_before, 2 * call_input_bytes);
    assert!(metal_buffer_stats().refused > measured.refused);
    set_metal_backend(false).unwrap();
}
