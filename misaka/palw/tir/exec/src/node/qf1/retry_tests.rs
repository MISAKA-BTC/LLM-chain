use super::*;
use crate::fused::metal::{command_fault, metal_available, metal_enabled, set_metal_backend};

fn assert_same_generation(baseline: &std::path::Path, actual: &std::path::Path) {
    assert_eq!(actual.read_dir().unwrap().count(), baseline.read_dir().unwrap().count());
    for entry in baseline.read_dir().unwrap() {
        let entry = entry.unwrap();
        assert_eq!(std::fs::read(actual.join(entry.file_name())).unwrap(), std::fs::read(entry.path()).unwrap());
    }
}

#[test]
fn failed_prediction_replays_from_committed_kv_and_observer_state() {
    if !metal_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prediction.palwtir");
    let norm = prediction_fixture::write(&path, true, true, [8; 64]);
    let artifact = TirArtifactV1::open(&path).unwrap();
    let id = Hash64::from_u64_word(5);
    let input = [9, 2];
    let limit = 3;
    let caps = kv_spill_capacity(artifact.plan(), 4).unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let instance = LocalInstance::bind(&artifact, id, norm, &[id; ROLES])
        .unwrap()
        .with_kv_spill(caps.host_payload_bytes, caps.disk_bytes)
        .unwrap()
        .with_progress_observer(|state, _| events.lock().unwrap().push(*state))
        .with_retained_trace(dir.path(), 128 << 20)
        .unwrap();
    let produce = || instance.produce_trace(&input, limit, 400000, id, [3; 32], id, Some(1)).unwrap();
    set_metal_backend(false).unwrap();
    let cpu = produce();
    assert_eq!(cpu.answer.tokens.len(), 2);
    assert_eq!(cpu.answer.gpu_kernels, 0);
    set_metal_backend(true).unwrap();
    command_fault::FAIL_STARTUP.set(true);
    let startup_retry = produce();
    assert_eq!(startup_retry.answer.cpu_retry, Some(CpuRetry { position: 0, reason: crate::fused::metal::MetalFailure::Command }));
    assert!(startup_retry.answer.metal_kernel_checks.is_none());
    assert_eq!(startup_retry.roots, cpu.roots);
    assert_eq!(startup_retry.ticket, cpu.ticket);
    assert_same_generation(cpu.retained_generation.as_ref().unwrap(), startup_retry.retained_generation.as_ref().unwrap());
    for known in [false, true] {
        // The prefill position has no head. The first prediction succeeds,
        // then the second projection fails after all residuals and KV rows.
        events.lock().unwrap().clear();
        command_fault::AFTER.set(Some(1));
        let run = if known {
            instance
                .replay_trace(&input, limit, 400000, id, [3; 32], TraceRequest { context_digest: id, answer_len: 2, open: Some(1) })
                .unwrap()
        } else {
            produce()
        };
        assert!(run.answer.gpu_kernels > 0);
        assert_eq!(run.answer.cpu_retry, Some(CpuRetry { position: 2, reason: crate::fused::metal::MetalFailure::Command }));
        let events = events.lock().unwrap();
        let decisions = events.iter().filter(|p| p.phase == RunPhase::Decision).map(|p| p.position_committed).collect::<Vec<_>>();
        assert_eq!(decisions, [1, 2, 3]);
        let retries: Vec<_> = events.iter().filter(|p| p.phase == RunPhase::RetryCpu).collect();
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].position_committed, 2);
        assert_eq!(retries[0].output_tokens_committed, 1);
        assert_eq!(retries[0].cpu_retry, run.answer.cpu_retry);
        let ready = events.last().unwrap();
        assert_eq!(ready.phase, RunPhase::ResultReady);
        assert_eq!(ready.output_tokens_committed as usize, run.answer.tokens.len());
        assert_eq!(ready.cpu_retry, run.answer.cpu_retry);
        let before_retry = events.iter().find(|p| p.phase == RunPhase::Decision && p.position_committed == 2).unwrap();
        assert!(retries[0].kv_spill.unwrap().written_bytes > before_retry.kv_spill.unwrap().written_bytes);
        assert_eq!(ready.kv_spill.unwrap().written_bytes, run.kv_spill.unwrap().written_bytes);
        assert_eq!(ready.kv_spill.unwrap().read_pages, run.kv_spill.unwrap().read_pages);
        assert!(ready.root_sealed);
        assert_eq!(ready.material_durable, !known);
        assert!(metal_enabled());
        assert_eq!(run.answer.tokens, cpu.answer.tokens);
        assert_eq!(run.answer.z, cpu.answer.z);
        assert_eq!(run.roots, cpu.roots);
        assert_eq!(run.ticket, cpu.ticket);
        assert_eq!(run.opening.unwrap().record, cpu.opening.as_ref().unwrap().record);
        assert!(run.kv_spill.unwrap().written_bytes > cpu.kv_spill.unwrap().written_bytes);
        if let Some(dir) = run.retained_generation {
            assert_same_generation(cpu.retained_generation.as_ref().unwrap(), &dir);
            let control = RunControl::new(None);
            let material = RetainedOriginal::open_controlled(&dir, run.roots[3], cpu.ticket, control.clone()).unwrap();
            assert_eq!(material.end_openings().unwrap()[1].record, cpu.end_openings[1].record);
            for kind in [kaspa_consensus_core::palw_qf1::TreeKind::Input, kaspa_consensus_core::palw_qf1::TreeKind::Answer] {
                let indices = [1, 0, 1];
                let group = material.openings(kind, &indices).unwrap();
                assert_eq!(group.len(), indices.len());
                for (o, i) in group.iter().zip(indices) {
                    let reference = material.opening(kind, i).unwrap();
                    assert_eq!(o.index, i);
                    assert_eq!(o.record, reference.record);
                    assert_eq!(o.siblings, reference.siblings);
                }
                assert!(material.openings(kind, &[0, 2]).is_err());
                assert!(material.openings(kind, &[0; 17]).is_err());
            }
            let last = run.roots[3].count() - 1;
            let indices = [last, 0, last - 1, last];
            let trace = material.openings(kaspa_consensus_core::palw_qf1::TreeKind::Trace, &indices).unwrap();
            for (opening, index) in trace.iter().zip(indices) {
                assert_eq!(opening.index, index);
                assert!(run.roots[3].verify_opening(index, &opening.record, &opening.siblings));
            }
            control.cancel();
            assert_eq!(material.end_openings().err().unwrap().to_string(), "QF1 execution cancelled");
            assert_eq!(material.stop_openings().err().unwrap().to_string(), "QF1 execution cancelled");
        }
    }
    // LIMIT=1 writes committed tiles straight to the archive. Fail after
    // the last layer's tiles reached disk and compare the entire generation.
    let one = || instance.produce_trace(&input, 1, 400000, id, [3; 32], id, Some(0)).unwrap();
    set_metal_backend(false).unwrap();
    let reference = one();
    set_metal_backend(true).unwrap();
    command_fault::AFTER.set(Some(0));
    let retried = one();
    assert_eq!(retried.answer.gpu_kernels, 0);
    assert_eq!(retried.answer.cpu_retry.unwrap().position, 1);
    assert!(retried.spool.is_none() && retried.timings.body_replay.is_none());
    assert_eq!(retried.roots, reference.roots);
    assert_eq!(retried.ticket, reference.ticket);
    let baseline = reference.retained_generation.unwrap();
    let actual = retried.retained_generation.unwrap();
    assert_same_generation(&baseline, &actual);
    let required = instance.with_gpu_required(true);
    let files_before = dir.path().read_dir().unwrap().count();
    command_fault::AFTER.set(Some(0));
    let error = required.produce_trace(&input, 1, 400000, id, [3; 32], id, None).err().unwrap();
    assert_eq!(error, "QF1 required GPU completed no kernel in a committed position");
    assert_eq!(dir.path().read_dir().unwrap().count(), files_before);
    set_metal_backend(false).unwrap();
}

#[test]
#[ignore = "requires the pinned QF1 8B artifact and a unified Metal device"]
fn private_8b_recovers_matching_external_ticket() {
    verify_private_8b_retry(false);
}

#[test]
#[ignore = "requires the pinned QF1 8B artifact and a unified Metal device"]
fn private_8b_recovers_after_shared_weight_command() {
    // Isolate the process-wide heap cap and placement setting.
    const CHILD: &str = "MISAKA_TEST_PRIVATE_SHARED_RETRY";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "node::qf1::retry_tests::private_8b_recovers_after_shared_weight_command", "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    verify_private_8b_retry(true);
}

fn verify_private_8b_retry(shared: bool) {
    use crate::node::TirResidencyPolicyV1;
    use kaspa_consensus_core::palw_tir_step_v1::PalwTirStepSpaceV1;
    let source: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../../../docs/evidence/palw/pgm1-qf1-runtime/retained-original.json")).unwrap();
    let path = std::env::var_os("MISAKA_PRIVATE_QF1_FULL").unwrap();
    if shared {
        set_metal_backend(true).unwrap();
        crate::fused::metal::set_metal_buffer_budget(8 << 20).unwrap();
        crate::fused::metal::set_metal_shared_weight_staging(true);
    }
    let artifact =
        TirArtifactV1::open_with_residency(std::path::Path::new(&path), TirResidencyPolicyV1::StreamedBytes(64 << 20)).unwrap();
    assert_eq!(artifact.inventory_root().unwrap().0.to_string(), source["artifact_root"]);
    let class = artifact.class().unwrap();
    let space = PalwTirStepSpaceV1::new(&class).unwrap();
    let keyed = |key: &[u8], bytes: &[u8]| Hash64::from_bytes(*blake2b_simd::Params::new().key(key).hash(bytes).as_array());
    let manifest = keyed(b"MISAKA/private/QF1/manifest/v1", artifact.header().meta.as_bytes());
    let mut scales = [keyed(b"MISAKA/private/QF1/scale/v1", b"i16 Q15"); ROLES];
    scales[ROLES - 1] = keyed(b"MISAKA/private/QF1/scale/v1", b"i16 Q10");
    let post = &space.program.blocks[space.program.schedule.post as usize];
    let class_id = class.class_id(&artifact.inventory_root().unwrap().0);
    let norm = (0..post.nodes.len() as u16)
        .find(|&i| {
            ReadoutBinding::from_step_space(&space, i)
                .is_ok_and(|r| r.instance_descriptor(manifest, class_id, &scales).to_string() == source["local_descriptor"])
        })
        .unwrap();
    let stages = std::sync::Mutex::new(Vec::new());
    let retained = tempfile::tempdir().unwrap();
    let instance = LocalInstance::bind(&artifact, manifest, norm, &scales)
        .unwrap()
        .with_kv_spill(12800, 294912)
        .unwrap()
        .with_retained_trace(retained.path(), 128 << 20)
        .unwrap()
        .with_progress_observer(|p, _| stages.lock().unwrap().push((p.phase, p.position_committed, p.output_tokens_committed)));
    let job = keyed(b"MISAKA/private/QF1/replay-job/v1", class_id.as_byte_slice());
    let context = keyed(b"MISAKA/private/QF1/local-trace/v1", job.as_byte_slice());
    set_metal_backend(true).unwrap();
    command_fault::AFTER.set(Some(4000));
    let run = instance.produce_trace(&[151644, 8948], 1, 32000000, job, [0; 32], context, Some(1)).unwrap();
    assert_eq!(run.answer.cpu_retry, Some(CpuRetry { position: 1, reason: crate::fused::metal::MetalFailure::Command }));
    let stages = stages.lock().unwrap();
    let retried: Vec<_> = stages.iter().filter(|(phase, _, _)| *phase == RunPhase::RetryCpu).copied().collect();
    assert_eq!(retried, [(RunPhase::RetryCpu, 1, 0)]);
    assert_eq!(stages.last(), Some(&(RunPhase::ResultReady, 2, 1)));
    assert_eq!(run.answer.tokens, [43323]);
    assert_eq!(Hash64::from_bytes(run.answer.z).to_string(), source["readout_z"]);
    for (i, r) in run.roots.iter().enumerate() {
        assert_eq!(Hash64::from_bytes(r.digest).to_string(), source["roots"][i]);
    }
    let ticket = run.ticket.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(ticket, source["ticket_hex"]);
    assert!(run.spool.is_none() && run.timings.body_replay.is_none());
    let material = RetainedOriginal::open(&run.retained_generation.unwrap(), run.roots[3], run.ticket).unwrap();
    assert_eq!(material.end_openings().unwrap()[1].record, run.end_openings[1].record);
    let kv = run.kv_spill.unwrap();
    let stats = crate::fused::metal::metal_buffer_stats();
    if shared {
        assert!(stats.gemv_aliased_weight_bytes > 0);
        assert_eq!(stats.retained_gemv_heap_bytes, 0);
        assert_eq!(stats.retained_weight_registration_bytes, 0);
        assert!(stats.peak_allocated_bytes <= stats.peak_reserved_bytes && stats.peak_reserved_bytes <= 8 << 20);
    }
    println!(
        "{}",
        serde_json::json!({
            "scope":"Private QF1 8B Original with a test-only Metal command failure",
            "shared_staging":shared,"aliased_weight_bytes":stats.gemv_aliased_weight_bytes,"successful_projection_tiles_before_injected_error":4000,"cpu_retry_position":run.answer.cpu_retry.unwrap().position,
            "reason":format!("{:?}",run.answer.cpu_retry.unwrap().reason),"processed_positions":run.answer.processed_positions,
            "output_ids":run.answer.tokens,"readout_z":Hash64::from_bytes(run.answer.z).to_string(),"ticket_hex":ticket,
            "verified_cpu_roots":run.roots.map(|r|Hash64::from_bytes(r.digest).to_string()),
            "kv_read_bytes":kv.read_bytes,"kv_written_bytes":kv.written_bytes,"kv_verified_rows":kv.verified_rows
        })
    );
    if !shared {
        // Bind a separate Panel run to the externally recorded Ticket and count.
        let recorded = source["ticket_hex"].as_str().unwrap().parse::<kaspa_consensus_core::Hash>().unwrap().as_bytes();
        let count = source["tree_counts"][3].as_u64().unwrap();
        let events = std::sync::Mutex::new(Vec::new());
        let panel = LocalInstance::bind(&artifact, manifest, norm, &scales)
            .unwrap()
            .with_kv_spill(12800, 294912)
            .unwrap()
            .with_progress_observer(|p, reason| events.lock().unwrap().push((*p, reason.map(str::to_owned))));
        for mismatch in [false, true] {
            let mut expected = OriginalExpectation { ticket: recorded, trace_count: Some(count) };
            if mismatch {
                expected.ticket[0] ^= 1;
            }
            events.lock().unwrap().clear();
            command_fault::AFTER.set(Some(4000));
            let replay = panel.replay_trace_with_original(
                &[151644, 8948],
                1,
                32000000,
                job,
                [0; 32],
                TraceRequest { context_digest: context, answer_len: 1, open: Some(1) },
                Some(expected),
            );
            let events = events.lock().unwrap();
            let phases: Vec<_> = events
                .iter()
                .filter(|(p, reason)| {
                    reason.is_none() && matches!(p.phase, RunPhase::RetryCpu | RunPhase::CompareOriginal | RunPhase::ResultReady)
                })
                .map(|(p, _)| (p.phase, p.position_committed, p.output_tokens_committed))
                .collect();
            let (last, reason) = events.last().unwrap();
            assert!(last.root_sealed && !last.material_durable && last.host_reserved_bytes == 0);
            assert!(events.iter().all(|(p, _)| p.trace_spool.is_none()));
            let mut wanted = vec![(RunPhase::RetryCpu, 1, 0), (RunPhase::CompareOriginal, 2, 1)];
            if mismatch {
                let error = replay.err().unwrap();
                assert_eq!(error, "complete replay differs from external Original ticket");
                assert_eq!(last.phase, RunPhase::CompareOriginal);
                assert_eq!(reason.as_deref(), Some(error.as_str()));
            } else {
                assert!(reason.is_none());
                let replay = replay.unwrap();
                assert_eq!(replay.roots, run.roots);
                assert_eq!(replay.ticket, recorded);
                assert_eq!(replay.answer.z, run.answer.z);
                assert_eq!(replay.answer.tokens, run.answer.tokens);
                assert_eq!(replay.end_openings[1].record, run.end_openings[1].record);
                assert!(replay.spool.is_none() && replay.retained_generation.is_none());
                wanted.push((RunPhase::ResultReady, 2, 1));
            }
            assert_eq!(phases, wanted);
            println!(
                "Panel recovery: checked {count} TRACE leaves after CPU retry at position 1; external Ticket matched={}",
                !mismatch
            );
        }
    }
    set_metal_backend(false).unwrap();
}
