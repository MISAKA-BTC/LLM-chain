//! Normal MatMul dispatch, including a short final tile and non-multiple-of-64 contraction.
#![cfg(all(feature = "metal", target_os = "macos"))]
use misaka_palw_tir::{DType, Ref, TensorType, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
use misaka_palw_tir_exec::{
    Buf, NoSink, ParamData, TirExecutor, TirParams, TirPlan,
    fused::metal::{metal_available, metal_buffer_stats, metal_counts, set_metal_backend, set_metal_buffer_budget},
};

fn projection(rows: u32, k: u32) -> (TirPlan, TirParams<'static>) {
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
    let x = vec![i16::MIN; k as usize];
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

#[test]
fn tiled_fast64_projection_matches_cpu() {
    if !metal_available() {
        eprintln!("no Metal adapter, skipping device comparison");
        return;
    }
    // Last safe lane-local i32 sum and first contraction needing i64.
    for k in [511 * 64, 511 * 64 + 1] {
        let (plan, params) = projection(6, k);
        set_metal_backend(false).unwrap();
        let cpu = execute(&plan, &params);
        set_metal_backend(true).unwrap();
        let before = metal_counts().0;
        assert_eq!(execute(&plan, &params), cpu);
        assert!(metal_counts().0 > before);
    }
    let k = 4095;
    let (plan, params) = projection(1025, k);
    let run = || execute(&plan, &params);
    set_metal_backend(false).unwrap();
    let cpu = run();
    assert_eq!(&cpu[..2], &[(i128::from(k) * -128 * -32768) >> 8, (i128::from(k) * 127 * -32768) >> 8]);
    set_metal_backend(true).unwrap();
    let before = metal_counts().0;
    let gpu = run();
    assert_eq!(metal_counts().0 - before, 2);
    assert_eq!(gpu, cpu);
    let budget = 256 << 10;
    set_metal_buffer_budget(budget).unwrap();
    let before = metal_counts().0;
    assert_eq!(run(), cpu);
    assert!(metal_counts().0 - before > 2);
    std::thread::scope(|threads| {
        let first = threads.spawn(&run);
        let second = threads.spawn(&run);
        assert_eq!(first.join().unwrap(), cpu);
        assert_eq!(second.join().unwrap(), cpu);
    });
    let measured = metal_buffer_stats();
    assert!(measured.peak_allocated_bytes > 0 && measured.peak_allocated_bytes <= measured.peak_reserved_bytes);
    assert!(measured.peak_reserved_bytes <= budget);
    set_metal_buffer_budget(1).unwrap();
    assert!(set_metal_buffer_budget(budget).is_err());
    let before = metal_counts().0;
    assert_eq!(run(), cpu);
    assert_eq!(metal_counts().0, before);
    assert!(metal_buffer_stats().refused > measured.refused);
    set_metal_backend(false).unwrap();
}
