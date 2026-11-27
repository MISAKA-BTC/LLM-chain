//! GQA score MatMul with canonical time-major keys, view offsets and bounded device tiles.
#![cfg(all(feature = "metal", target_os = "macos"))]
use misaka_palw_tir::{DType, Prim};
use misaka_palw_tir_exec::{
    Buf, Slice,
    fused::metal::{metal_available, metal_buffer_stats, metal_score_dispatches, set_metal_backend, set_metal_buffer_budget},
    kernels::{Opd, Scratch, matmul::matmul},
    layout::Layout,
    plan::{Acc, NodePlan},
};

#[test]
fn grouped_queries_share_keys_across_8192_positions() {
    if !metal_available() {
        return;
    }
    let (kv, group, width, history) = (8, 4, 128, 8192);
    let q: Vec<i16> = (0..5 + kv * group * width).map(|i| if i % 5 == 0 { i16::MAX } else { i16::MIN + (i % 8192) as i16 }).collect();
    let keys: Vec<i16> = (0..7 + history * kv * width).map(|i| (i as u16).wrapping_mul(129) as i16).collect();
    let a = Opd { data: Slice::I16(&q), layout: Layout::contiguous_at(&[kv, group, width], 5) };
    let b = Opd { data: Slice::I16(&keys), layout: Layout::contiguous_at(&[history, kv, width], 7).transposed(&[1, 2, 0]) };
    let node = NodePlan::for_kernel(Prim::MatMul, DType::I64, Acc::Fast64);
    let run = |queries: &Opd| {
        let mut out = Buf::default();
        matmul(&node, queries, &b, &[kv, group, history], &mut out, &mut Scratch::default()).unwrap();
        let Buf::I64(scores) = out else { panic!("expected i64 scores") };
        scores
    };
    set_metal_backend(false).unwrap();
    let cpu = run(&a);
    set_metal_backend(true).unwrap();
    assert!(run(&a) == cpu);
    assert_eq!(metal_score_dispatches(), 0);
    misaka_palw_tir_exec::fused::metal::set_metal_scores_enabled(true);
    let cap = 256 << 10;
    set_metal_buffer_budget(cap).unwrap();
    let before = metal_score_dispatches();
    assert_eq!(run(&a), cpu);
    let commands = metal_score_dispatches() - before;
    assert!(commands > 1);
    let stats = metal_buffer_stats();
    assert!(
        stats.peak_allocated_bytes > 0 && stats.peak_allocated_bytes <= stats.peak_reserved_bytes && stats.peak_reserved_bytes <= cap
    );
    // With the device self-test warm, transfers account for exactly one copy of the keys
    // and one copy of the much smaller query matrix per command.
    assert!(run(&a) == cpu);
    let warm = metal_buffer_stats();
    let input_bytes = (history * kv * width + commands * kv * group * width) * size_of::<i16>();
    assert_eq!(warm.host_to_shared_copy_bytes - stats.host_to_shared_copy_bytes, input_bytes as u64);
    assert_eq!(warm.shared_to_host_copy_bytes - stats.shared_to_host_copy_bytes, (cpu.len() * size_of::<i64>()) as u64);
    let shared_q = Opd { data: Slice::I16(&q), layout: Layout::contiguous_at(&[1, group, width], 5) };
    set_metal_backend(false).unwrap();
    let broadcast = run(&shared_q);
    set_metal_backend(true).unwrap();
    let before = metal_score_dispatches();
    assert!(run(&shared_q) == broadcast);
    assert_eq!(metal_score_dispatches(), before);
    println!(
        "positions={history} scores={} score_commands={commands} peak_reserved={} peak_allocated={}",
        cpu.len(),
        stats.peak_reserved_bytes,
        stats.peak_allocated_bytes
    );
    set_metal_buffer_budget(1).unwrap();
    let before = metal_score_dispatches();
    assert_eq!(run(&a), cpu);
    assert_eq!(metal_score_dispatches(), before);
    set_metal_backend(false).unwrap();
}

#[test]
#[ignore = "device timing; run with an optimized executor and --ignored --nocapture"]
fn time_qf1_score_matmul() {
    use std::time::Instant;
    assert!(metal_available());
    misaka_palw_tir_exec::fused::metal::set_metal_scores_enabled(true);
    set_metal_buffer_budget(4 << 20).unwrap();
    for history in [8, 128, 1024, 8192] {
        let q: Vec<i16> = (0..32 * 128).map(|i| (i as u16).wrapping_mul(59) as i16).collect();
        let keys: Vec<i16> = (0..history * 8 * 128).map(|i| (i as u16).wrapping_mul(129) as i16).collect();
        let a = Opd { data: Slice::I16(&q), layout: Layout::contiguous(&[8, 4, 128]) };
        let b = Opd { data: Slice::I16(&keys), layout: Layout::contiguous(&[history, 8, 128]).transposed(&[1, 2, 0]) };
        let node = NodePlan::for_kernel(Prim::MatMul, DType::I64, Acc::Fast64);
        let mut scratch = Scratch::default();
        let mut out = Buf::default();
        let mut times = [Vec::new(), Vec::new()];
        let mut expected = None;
        for iteration in 0..10 {
            for n in 0..2 {
                let backend = (iteration + n) % 2;
                set_metal_backend(backend == 1).unwrap();
                let commands = metal_score_dispatches();
                let start = Instant::now();
                matmul(&node, &a, &b, &[8, 4, history], &mut out, &mut scratch).unwrap();
                let ns = start.elapsed().as_nanos();
                assert_eq!(metal_score_dispatches() > commands, backend == 1);
                let Buf::I64(scores) = &out else { panic!("expected i64 scores") };
                assert!(scores == expected.get_or_insert_with(|| scores.clone()));
                if iteration > 0 {
                    times[backend].push(ns);
                }
            }
        }
        for samples in &mut times {
            samples.sort_unstable();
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
