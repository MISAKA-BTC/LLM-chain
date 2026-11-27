//! A small stateful PALWTIR1 for checking the QF1 schedule and observer.
//! Its arithmetic and logits have an independent closed-form oracle. These
//! test tensors are unrelated to Qwen weights, RMSNorm, or mining approval.
use super::QF1_TEST_TOKENIZER;
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{self, ROLES, Readout, ReadoutMetadata, Stop, VOCAB, WIDTH},
    palw_step_refute::tiled_logits_scheme_id_v1,
    palw_tir_class_v1::{PALW_TIR_LAYOUT_VERSION_V1, PalwTirLayoutV1},
};
use misaka_palw_tir::{DType, Ref, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
use misaka_palw_tir_exec::node::{
    TirArtifactV1,
    qf1::{LocalAnswer, LocalInstance},
};
use std::path::Path;

fn increment(t: u32) -> i16 {
    if t == 7 { -10000 } else { (1 + t % 7) as i16 }
}

pub(super) fn artifact(path: &Path) -> (TirArtifactV1, u16) {
    prediction_artifact(path, false)
}

fn prediction_artifact(path: &Path, project_logits: bool) -> (TirArtifactV1, u16) {
    build_prediction_artifact(path, project_logits, false)
}

fn build_prediction_artifact(path: &Path, project_logits: bool, history: bool) -> (TirArtifactV1, u16) {
    let mut p = ProgramBuilder::new(VOCAB, HISTORY_BOUND_V1_SMALL);
    let table = p.param("token_increment", DType::I16, &[VOCAB], false);
    let signs = p.param("logit_sign", DType::I8, &[VOCAB], false);
    let projection = project_logits.then(|| p.param("selection_rows", DType::I8, &[8, WIDTH as u32], false));
    let lanes = p.konst(DType::I8, &[WIDTH as u32], &(0..WIDTH).map(|i| (i % 7) as i128 - 3).collect::<Vec<_>>());
    let acc = p.fixed_state("prefix_sum", DType::I16, &[], -32767, 32767, false);
    let kv = history.then(|| p.hist_state("fixture_kv", DType::I16, &[4], 2, true));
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
    if let Some(kv) = kv {
        let row = body.slice(residual, 0, 0, 4);
        let h = body.hist_append(kv, row);
        body.commit(h);
    }
    let layer = body.finish(&[residual]);
    let mut post = p.block("prediction", carry);
    let s = post.add(Ref::CarryIn(0), five, DType::I32);
    let n = post.clamp(s, -32767, 32767, DType::I16);
    let Ref::Node(norm) = post.commit(n) else { unreachable!() };
    // Eight one-hot rows select the first eight lanes, which include the
    // maximum of this fixture's period-seven lane offsets.
    let sign = if let Some(weights) = projection {
        let x = post.reshape_fixed(n, &[WIDTH as u32, 1]);
        let rows = post.matmul(weights, x, DType::I64);
        let rows = post.clamp(rows, -32767, 32767, DType::I16);
        let rows = post.reshape_fixed(rows, &[8]);
        post.reduce_max(rows, 0)
    } else {
        post.reduce_max(n, 0)
    };
    let scores = post.mul(sign, signs, DType::I32);
    let Ref::Node(head) = post.commit(scores) else { unreachable!() };
    post.topk(scores, 0, 1);
    let post_id = post.finish(&[]);
    let mut prog = p.finish(pre_id, vec![layer; ROLES - 1], post_id, head);
    prog.logits_scheme_id = tiled_logits_scheme_id_v1().as_bytes();
    let layout = PalwTirLayoutV1 {
        version: PALW_TIR_LAYOUT_VERSION_V1,
        max_context: palw_qf1::CONTEXT,
        checkpoint_interval: 2,
        h_tile: 2,
        commit_tiles: prog.blocks.iter().flat_map(|b| &b.nodes).filter(|n| n.commit).map(|_| 64).collect(),
        state_tiles: vec![4; prog.states.len()],
    };
    let tokenizer: Hash64 = QF1_TEST_TOKENIZER.parse().unwrap();
    misaka_palw_tir_artifact::write_container_v1(
        path,
        &prog,
        borsh::to_vec(&layout).unwrap(),
        tokenizer.as_bytes(),
        "stateful synthetic schedule fixture".into(),
        &mut |param, _| {
            Ok(match param {
                0 => (0..VOCAB).flat_map(|id| increment(id).to_le_bytes()).collect(),
                1 => (0..VOCAB)
                    .map(|id| match id {
                        7 | 11 => 1,
                        151643 | 151645 => 255,
                        _ => 0,
                    })
                    .collect(),
                2 if project_logits => (0..8 * WIDTH).map(|i| u8::from(i / WIDTH == i % WIDTH)).collect(),
                _ => unreachable!(),
            })
        },
    )
    .unwrap();
    (TirArtifactV1::open(path).unwrap(), norm)
}

pub(super) fn bind(a: &TirArtifactV1, norm: u16) -> LocalInstance<'_> {
    bind_scale(a, norm, b"unit scale")
}

pub(super) fn bind_scale<'a>(a: &'a TirArtifactV1, norm: u16, units: &[u8]) -> LocalInstance<'a> {
    let metadata = readout_metadata(norm, units);
    LocalInstance::bind(a, metadata.manifest, metadata.final_norm, &metadata.scales).unwrap()
}

pub(super) fn readout_metadata(norm: u16, units: &[u8]) -> ReadoutMetadata {
    let manifest = kaspa_hashes::blake2b_512_keyed(
        b"qf1-schedule-test",
        b"prefix-sum with lane offset (i%7)-3 / layer: +1 / final: +5 / signed logit table",
    );
    let scale = kaspa_hashes::blake2b_512_keyed(b"qf1-schedule-test", units);
    ReadoutMetadata { manifest, final_norm: norm, scales: [scale; ROLES] }
}

pub(super) fn check(prompt: &[u32], limit: u32, actual: &LocalAnswer) {
    let mut state = 0i32;
    let update = |a: i32, id| (a + i32::from(increment(id))).clamp(-32767, 32767);
    for &id in prompt {
        state = update(state, id);
    }
    let mut answer = Vec::new();
    let mut readout = Readout::default();
    let stop = loop {
        let rows: [Vec<i16>; ROLES] = std::array::from_fn(|role| {
            let k = if role == ROLES - 1 { 41 } else { role as i32 + 1 };
            (0..WIDTH)
                .map(|i| {
                    let input = (state + (i % 7) as i32 - 3).clamp(-32767, 32767);
                    (input + k).clamp(-32767, 32767) as i16
                })
                .collect()
        });
        readout.step(&std::array::from_fn(|r| rows[r].as_slice())).unwrap();
        let id = match rows[ROLES - 1].iter().copied().max().unwrap().cmp(&0) {
            std::cmp::Ordering::Less => 151643,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 7,
        };
        answer.push(id);
        if id == 151643 {
            break Stop::Eos;
        }
        if answer.len() == limit as usize {
            break Stop::Limit;
        }
        state = update(state, id);
    };
    assert_eq!(actual.tokens, answer);
    assert_eq!(actual.stop, stop);
    assert_eq!(actual.processed_positions as usize, prompt.len() + answer.len() - 1);
    assert_eq!(actual.z, readout.finish(prompt.len() as u32, &answer, limit).unwrap().0);
}

#[test]
fn qf1_stateful_prediction_boundaries() {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (a, norm) = artifact(&dir.path().join("fixture.palwtir"));
    let instance = bind(&a, norm);
    for (prompt, limit) in [(&[9u32][..], 1), (&[7][..], 3), (&[9, 2][..], 2)] {
        let run = instance.replay(prompt, limit, 400000, Hash64::from_u64_word(1), [1; 32]).unwrap();
        check(prompt, limit, &run);
    }
    assert!(instance.replay(&[9], 1, 1, Hash64::from_u64_word(1), [1; 32]).is_err());
    let h = Hash64::from_u64_word(7);
    assert!(LocalInstance::bind(&a, h, norm + 1, &[h; ROLES]).is_err());
    let path = dir.path().join("fixture.palwtir");
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_len(file.metadata().unwrap().len() + 1).unwrap();
    assert!(instance.replay(&[9], 1, 400000, h, [1; 32]).is_err());
    assert!(LocalInstance::bind(&a, h, norm, &[h; ROLES]).is_err());
}

#[test]
fn qf1_original_requires_actual_stop_and_complete_trace_budget() {
    use misaka_palw_tir_exec::node::qf1::TraceRequest;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (a, norm) = artifact(&dir.path().join("budget.palwtir"));
    let instance = bind(&a, norm);
    let id = Hash64::from_u64_word(1);
    let run =
        |t, cap, open| instance.replay_trace(&[9], 3, cap, id, [2; 32], TraceRequest { context_digest: id, answer_len: t, open });
    for t in [0, 1, 3, 4] {
        assert!(run(t, 400000, None).is_err());
    }
    assert!(run(2, 100, None).is_err());
    assert!(run(2, 400000, Some(u64::MAX)).is_err());
    let trace = run(2, 400000, Some(0)).unwrap();
    let o = trace.opening.unwrap();
    assert!(trace.roots[3].verify_opening(0, &o.record, &o.siblings));
    assert_eq!(o.record[0], 0);
    assert_eq!(&o.record[5..69], id.as_byte_slice());
}

#[test]
fn qf1_producer_spool_matches_replay_after_eos_and_limit() {
    use misaka_palw_tir_exec::node::qf1::TraceRequest;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (artifact, norm) = artifact(&dir.path().join("producer.palwtir"));
    let job = Hash64::from_u64_word(7);
    let seed = [9; 32];
    let tiny = bind(&artifact, norm).with_trace_spool_bytes(512).unwrap();
    assert!(tiny.produce_trace(&[7], 3, 400000, job, seed, job, None).err().unwrap().contains("body spool reservation"));
    let instance = bind(&artifact, norm);
    for (prompt, limit) in [(&[7][..], 3), (&[9][..], 3), (&[9, 2][..], 1)] {
        let space = kaspa_consensus_core::palw_tir_step_v1::PalwTirStepSpaceV1::new(&artifact.class().unwrap()).unwrap();
        let bytes = misaka_palw_tir_exec::node::qf1::body_spool_bytes(&space, prompt.len() as u32, limit).unwrap() as usize;
        let short = bind(&artifact, norm).with_trace_spool_bytes(bytes - 1).unwrap();
        assert!(short.produce_trace(prompt, limit, 400000, job, seed, job, None).err().unwrap().contains("body spool reservation"));
        let exact = bind(&artifact, norm).with_trace_spool_bytes(bytes).unwrap();
        let produced = exact.produce_trace(prompt, limit, 400000, job, seed, job, Some(1)).unwrap();
        let answer = instance.replay(prompt, limit, 400000, job, seed).unwrap();
        check(prompt, limit, &answer);
        let request = TraceRequest { context_digest: job, answer_len: answer.tokens.len() as u32, open: Some(1) };
        let replay = instance.replay_trace(prompt, limit, 400000, job, seed, request).unwrap();
        assert_eq!(produced.answer.tokens, answer.tokens);
        assert_eq!(produced.answer.z, answer.z);
        assert_eq!(produced.answer.stop, answer.stop);
        assert_eq!(produced.roots, replay.roots);
        assert_eq!(produced.ticket, replay.ticket);
        for opening in
            [produced.opening.as_ref().unwrap(), &produced.stop_opening, &produced.end_openings[0], &produced.end_openings[1]]
        {
            assert!(replay.roots[3].verify_opening(opening.index, &opening.record, &opening.siblings));
        }
    }
}

#[test]
fn qf1_streamed_projection_matches_mapped_original_at_weight_floor() {
    use misaka_palw_tir_exec::node::TirResidencyPolicyV1::{Bytes, StreamedBytes};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let path = dir.path().join("streamed.palwtir");
    let (mapped, norm) = prediction_artifact(&path, true);
    let held = TirArtifactV1::open_with_residency(&path, Bytes(u64::MAX)).unwrap();
    let floor = held.residency_stats().unwrap().floor_bytes - 8 * WIDTH as u64 + WIDTH as u64;
    assert!(TirArtifactV1::open_with_residency(&path, StreamedBytes(floor - 1)).is_err());
    let streamed = TirArtifactV1::open_with_residency(&path, StreamedBytes(floor)).unwrap();
    let a = bind(&mapped, norm);
    let b = bind(&streamed, norm);
    assert_eq!(a.identity(), b.identity());
    let before = streamed.residency_stats().unwrap();
    assert_eq!(before.projection_bytes, 8 * WIDTH as u64);
    assert_eq!(before.projection_tile_bytes, WIDTH as u64);
    assert_eq!(before.floor_bytes, floor);
    let job = Hash64::from_u64_word(7);
    let run = |instance: &LocalInstance<'_>| instance.produce_trace(&[9], 3, 400000, job, [9; 32], job, Some(1)).unwrap();
    let expected = run(&a);
    let actual = run(&b);
    assert_eq!(actual.answer.tokens, expected.answer.tokens);
    assert_eq!(actual.answer.z, expected.answer.z);
    assert_eq!(actual.roots, expected.roots);
    assert_eq!(actual.ticket, expected.ticket);
    let stats = streamed.residency_stats().unwrap();
    assert_eq!(stats.whole_reads, 0);
    assert_eq!(stats.bytes_read - before.bytes_read, before.projection_bytes * actual.answer.tokens.len() as u64);
    // Appending to this fixture changes its generation without invalidating existing mappings.
    use std::io::Write;
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[0]).unwrap();
    assert!(b.produce_trace(&[9], 3, 400000, job, [9; 32], job, Some(1)).is_err());
}

#[test]
#[ignore = "requires the Metal feature and a unified-memory Metal adapter"]
fn qf1_metal_projection_reproduces_original() {
    use misaka_palw_tir_exec::fused::metal::{metal_counts, set_metal_backend};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let path = dir.path().join("metal.palwtir");
    let (artifact, norm) = prediction_artifact(&path, true);
    let container = misaka_palw_tir_artifact::PalwTirContainerV1::open(&path).unwrap();
    let quote = misaka_palw_tir_exec::node::TirWeightStoreV1::streamed_weight_quote(&container, u64::MAX, Default::default()).unwrap();
    let streamed =
        TirArtifactV1::open_with_residency(&path, misaka_palw_tir_exec::node::TirResidencyPolicyV1::StreamedBytes(quote.floor_bytes))
            .unwrap();
    let tiled = bind(&streamed, norm);
    let instance = bind(&artifact, norm);
    let job = Hash64::from_u64_word(19);
    for (prompt, limit) in [(&[9][..], 3), (&[9, 2][..], 1)] {
        let run = || instance.produce_trace(prompt, limit, 400000, job, [13; 32], job, Some(1)).unwrap();
        set_metal_backend(false).unwrap();
        let cpu = run();
        check(prompt, limit, &cpu.answer);
        set_metal_backend(true).unwrap();
        let before = metal_counts().0;
        let gpu = run();
        assert!(metal_counts().0 - before >= gpu.answer.tokens.len());
        use misaka_palw_tir_exec::fused::metal::{DEFAULT_MIN_ELEMS, set_metal_min_elems};
        set_metal_min_elems(0);
        let before = metal_counts().0;
        let tiled_gpu = tiled.produce_trace(prompt, limit, 400000, job, [13; 32], job, Some(1)).unwrap();
        set_metal_min_elems(DEFAULT_MIN_ELEMS);
        set_metal_backend(false).unwrap();
        assert!(metal_counts().0 - before >= 8 * gpu.answer.tokens.len());
        assert_eq!(tiled_gpu.roots, cpu.roots);
        assert_eq!(tiled_gpu.ticket, cpu.ticket);
        assert_eq!(gpu.answer.tokens, cpu.answer.tokens);
        assert_eq!(gpu.answer.z, cpu.answer.z);
        assert_eq!(gpu.answer.stop, cpu.answer.stop);
        assert_eq!(gpu.roots, cpu.roots);
        assert_eq!(gpu.ticket, cpu.ticket);
        let opening = gpu.opening.unwrap();
        assert!(cpu.roots[3].verify_opening(opening.index, &opening.record, &opening.siblings));
    }
}

#[test]
fn qf1_spilled_windows_match_private_history_across_eviction() {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (artifact, norm) = build_prediction_artifact(&dir.path().join("kv.palwtir"), false, true);
    let mut exec = misaka_palw_tir_exec::TirExecutor::new(artifact.plan(), artifact.params()).unwrap();
    exec.step_opt(9, &mut misaka_palw_tir_exec::NoSink, false).unwrap();
    let state = exec.export_state();
    let mut corrupt = state.clone();
    corrupt.hist.values_mut().next().unwrap()[0].data.pop();
    assert!(exec.import_state(&corrupt).is_err());
    assert_eq!(exec.export_state(), state);
    exec.import_state(&state).unwrap();
    assert_eq!(exec.export_state(), state);
    let trial = |host, disk| bind(&artifact, norm).with_kv_spill(host, disk).unwrap();
    let job = Hash64::from_u64_word(5);
    let run = |instance: &LocalInstance<'_>| instance.produce_trace(&[9, 2, 3, 4], 1, 1_000_000, job, [7; 32], job, Some(17));
    let expected = run(&bind(&artifact, norm)).unwrap();
    // Four positions, 36 independent layers, eight bytes per row and 32 per checksum.
    let host = 4 * 36 * 32 + 2 * 8;
    let disk = 4 * 36 * 8;
    for (h, d) in [(host - 1, disk), (host, disk - 1)] {
        assert!(run(&trial(h, d)).err().unwrap().contains("KV host payload"));
    }
    let actual = run(&trial(host, disk)).unwrap();
    let io = actual.kv_spill.unwrap();
    assert_eq!(io.verified_rows, 3 * 36);
    assert_eq!((io.read_bytes, io.written_bytes), (3 * 36 * 8, disk));
    assert_eq!(actual.answer.tokens, expected.answer.tokens);
    assert_eq!(actual.answer.z, expected.answer.z);
    assert_eq!(actual.roots, expected.roots);
    assert_eq!(actual.ticket, expected.ticket);
}

#[test]
fn qf1_retained_trace_reopens_arbitrary_paths_after_producer_exit() {
    use kaspa_consensus_core::palw_qf1::{TreeKind, TreeRoot};
    use misaka_palw_tir_exec::node::qf1::{RetainedOriginal, RetainedTrace};
    use std::io::Write;
    if let Some(path) = std::env::var_os("MISAKA_TEST_TRACE_DIR") {
        let digest: Hash64 = std::env::var("MISAKA_TEST_TRACE_ROOT").unwrap().parse().unwrap();
        let count: u64 = std::env::var("MISAKA_TEST_TRACE_COUNT").unwrap().parse().unwrap();
        let root = TreeRoot::from_claimed_digest([4; 32], TreeKind::Trace, count, digest.as_bytes()).unwrap();
        let reader = RetainedTrace::open(std::path::Path::new(&path), root).unwrap();
        assert_eq!(reader.opening(count / 3).unwrap().index, count / 3);
        let ticket = std::env::var("MISAKA_TEST_ORIGINAL_TICKET").unwrap().parse::<kaspa_hashes::Hash>().unwrap();
        let original = RetainedOriginal::open(std::path::Path::new(&path), root, ticket.as_bytes()).unwrap();
        assert_eq!(original.opening(TreeKind::Input, 0).unwrap().record, 7u32.to_le_bytes());
        assert_eq!(original.opening(TreeKind::Readout, 0).unwrap().record.len(), 64);
        use kaspa_consensus_core::palw_qf1::terminal::{Qf1TerminalContext, TerminalOutcome};
        let roots = original.roots();
        let digests = roots.map(|r| Hash64::from_bytes(r.digest));
        let court = Qf1TerminalContext { attempt: [4; 32], counts: roots.map(|r| r.count()), roots: &digests, decode_limit: 3 };
        let [answer, stop] = original.stop_openings().unwrap();
        let outcome = court
            .judge_stop(
                u32::from_le_bytes(answer.record.try_into().unwrap()),
                &stop.record.try_into().unwrap(),
                &answer.siblings.into_iter().map(Hash64::from_bytes).collect::<Vec<_>>(),
                &stop.siblings.into_iter().map(Hash64::from_bytes).collect::<Vec<_>>(),
            )
            .unwrap();
        assert_eq!(outcome, TerminalOutcome::ChallengeNotEstablished);
        let mut wire = Vec::new();
        for o in original.end_openings().unwrap() {
            wire.extend_from_slice(&o.record);
            wire.extend(o.siblings.into_iter().flatten());
        }
        assert_eq!(court.judge_end(&wire).unwrap(), TerminalOutcome::ChallengeNotEstablished);
        wire[0] ^= 1;
        assert!(court.judge_end(&wire).is_err());
        return;
    }
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (artifact, norm) = artifact(&dir.path().join("trace.palwtir"));
    let job = Hash64::from_u64_word(13);
    let run = |instance: &LocalInstance<'_>| instance.produce_trace(&[7], 3, 400000, job, [4; 32], job, None);
    let bad = bind(&artifact, norm).with_retained_trace(dir.path(), 64).unwrap();
    assert!(run(&bad).err().unwrap().contains("retained TRACE requires"));
    let expected = run(&bind(&artifact, norm)).unwrap();
    let (path, root) = {
        let durable = bind(&artifact, norm).with_retained_trace(dir.path(), 128 << 20).unwrap();
        let actual = run(&durable).unwrap();
        assert_eq!(actual.roots, expected.roots);
        assert_eq!(actual.ticket, expected.ticket);
        (actual.retained_generation.unwrap(), actual.roots[3])
    };
    // This process loads only the sealed files and the externally supplied root.
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().expect("test name")])
        .env("MISAKA_TEST_TRACE_DIR", &path)
        .env("MISAKA_TEST_TRACE_COUNT", root.count().to_string())
        .env("MISAKA_TEST_ORIGINAL_TICKET", kaspa_hashes::Hash::from_bytes(expected.ticket).to_string())
        .env("MISAKA_TEST_TRACE_ROOT", Hash64::from_bytes(root.digest).to_string())
        .status()
        .unwrap();
    assert!(status.success());
    let reader = RetainedTrace::open(&path, root).unwrap();
    for index in [0, 1, root.count() / 2, root.count() - 2, root.count() - 1] {
        let o = reader.opening(index).unwrap();
        assert!(root.verify_opening(index, &o.record, &o.siblings));
    }
    assert!(reader.opening(root.count()).is_err());
    assert!(RetainedTrace::open(&path, expected.roots[0]).is_err());
    let original = RetainedOriginal::open(&path, root, expected.ticket).unwrap();
    for (kind, root) in [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter().zip(expected.roots) {
        let index = root.count() - 1;
        let opening = original.opening(kind, index).unwrap();
        assert!(root.verify_opening(index, &opening.record, &opening.siblings));
        assert!(original.opening(kind, root.count()).is_err());
    }
    assert!(RetainedOriginal::open(&path, root, [0; 32]).is_err());
    std::fs::OpenOptions::new().write(true).open(path.join("values")).unwrap().write_all(&0u32.to_le_bytes()).unwrap();
    assert!(original.opening(TreeKind::Input, 0).is_err());
    assert!(original.opening(TreeKind::Answer, 0).is_ok());
    std::fs::OpenOptions::new().write(true).open(path.join("records")).unwrap().write_all(&[255]).unwrap();
    assert!(reader.opening(0).is_err());
    assert!(reader.opening(1).is_ok());
    std::fs::remove_file(path.join("manifest")).unwrap();
    assert!(RetainedTrace::open(&path, root).is_err());
}

/// Reopen the packed full model through the node. The archived independent reference used
/// the same 111 tokens before the registration range and court commitment changes.
#[test]
#[ignore = "requires the verified private 8B PALWTIR1 artifact"]
fn private_qf1_8b_archived_readout() {
    let path = std::env::var_os("MISAKA_PRIVATE_QF1_FULL").expect("full QF1 PALWTIR1 path");
    let a = TirArtifactV1::open(Path::new(&path)).unwrap();
    let local = misaka_palw_sdk::qf1_local::bind(&a).unwrap();
    let prompt: Vec<u32> = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../docs/evidence/palw/mas1-qf1-native-2026-11-21/full-replay-input.json"
    )))
    .unwrap();
    let reference: serde_json::Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../docs/evidence/palw/mas1-qf1-native-2026-11-21/full-replay-check.json"
    )))
    .unwrap();
    let answer = local.replay(&prompt, 3, 32_000_000, Hash64::from_u64_word(1), [0; 32]).unwrap();
    assert_eq!(serde_json::json!(answer.tokens), reference["output_ids"]);
    assert_eq!(serde_json::json!(answer.processed_positions), reference["positions"]);
    assert_eq!(format!("{:?}", answer.stop), reference["stop"].as_str().unwrap());
    let z = Hash64::from_bytes(answer.z);
    assert_eq!(z.to_string(), reference["readout_z"].as_str().unwrap());
    eprintln!(
        "QF1 held replay class={} inventory={} tokens={:?} stop={:?} positions={} z={}",
        local.identity().class,
        local.identity().inventory,
        answer.tokens,
        answer.stop,
        answer.processed_positions,
        z
    );
}
