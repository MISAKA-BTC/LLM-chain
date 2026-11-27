//! Measure actual FPC1 inputs owned by a stopped archival rehearsal. Only the
//! scratch copies enter the production janitor. Preserve their original age.
use super::*;
use kaspa_consensus_core::{
    palw_backend::{PalwClaimRootsV1, PalwExecutionBackendV1, PalwMaterialVerdictV1},
    palw_freeprompt_v3::{fp_job_id_v3, palw_fp_capture_decode_v1},
    palw_state_v2::PalwClaimSourceV2,
};
use std::{
    io::{Read, Write},
    path::Path,
};

pub(super) struct HeldCapture {
    path: std::path::PathBuf,
    digest: Hash64,
    claim: Hash64,
}

impl HeldCapture {
    pub(super) fn check(&self, peer: &WireNode, cfg: &Config, stage: &str) {
        use sha3::{Digest, Sha3_512};
        let node = peer.factory.retained_fixture_active_consensus_v1();
        assert_eq!(node.palw_material_gc_pinned_v1(self.claim), Ok(true), "expected held claim at {stage}");
        let janitor = kaspad_lib::palw_retention::PalwRetentionJanitor::new(
            peer.manager.clone(),
            self.path.parent().unwrap().to_path_buf(),
            Duration::from_secs(3600),
            cfg.params.palw_rcore_plus_fence(),
        );
        assert_eq!(janitor.reclaim_for_budget(kaspa_utils::storage_budget::ReclaimMode::Obsolete), 0);
        assert_eq!(Hash64::from_bytes(Sha3_512::digest(std::fs::read(&self.path).unwrap()).into()), self.digest);
        eprintln!(
            "paid held capture {}",
            serde_json::json!({"stage":stage,"tip":node.get_sink(),"claim":self.claim,"sha3_512":self.digest})
        );
    }
}

pub(super) fn measure(peer: &WireNode, root: &Path, cfg: &Config, inputs: &Path) -> HeldCapture {
    use sha3::{Digest, Sha3_512};
    let node = peer.factory.retained_fixture_active_consensus_v1();
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        unreachable!()
    };
    let (tip, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!(tip, node.get_sink());
    let targets: [std::path::PathBuf; 2] = serde_json::from_slice(&std::fs::read(inputs).unwrap()).unwrap();
    let model = bundle.base_class_id;
    let artifact = state.class(&model).unwrap().artifact_root;
    let backend = misaka_palw_base0::backend::Base0Backend::new(
        misaka_palw_base0::classes::resolve_class_v1(&bundle.court, model, artifact, &[]).unwrap(),
    )
    .with_step_ladder_cap(bundle.court.max_step_leaf_count())
    .with_prompt_ids_form(cfg.params.palw_prompt_ids_form_v1());
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        cfg.params.net.to_string().as_bytes(),
        Some(cfg.params.genesis.hash),
    );
    let dest = root.join("palw-retention");
    std::fs::create_dir(&dest).unwrap();
    let mut evidence = vec![];
    let mut copies = vec![];
    for (source, held) in targets.iter().zip([true, false]) {
        let filename = source.file_name().unwrap();
        let claim: Hash64 = source.file_stem().unwrap().to_str().unwrap().parse().unwrap();
        assert_eq!(filename.to_str().unwrap(), format!("{claim}.material"));
        assert!(std::fs::symlink_metadata(source).unwrap().is_file());
        let input = std::fs::File::open(source).unwrap();
        let info = input.metadata().unwrap();
        let mtime = info.modified().unwrap();
        let mut bytes = Vec::new();
        input.take((64 << 20) + 1).read_to_end(&mut bytes).unwrap();
        assert!(bytes.len() as u64 == info.len() && bytes.len() <= 64 << 20);
        let row = state.claim(&claim).expect("claim missing from original paid cut");
        assert_eq!(row.class_id, model);
        assert!(matches!(&row.source, PalwClaimSourceV2::FreePrompt { .. }));
        let data = palw_fp_capture_decode_v1(&bytes, backend.prompt_ids_form()).unwrap();
        let job = &data.material.job;
        assert_eq!((job.network_domain, job.executor_bond, job.class_id), (network, row.bond.0, model));
        let ctx = backend.capture_shape(&data.capture).unwrap().job_context;
        assert_eq!(ctx.job_id, fp_job_id_v3(job));
        assert_ne!(row.job_identity, Hash64::default());
        assert_eq!(kaspa_consensus_core::palw_fp_execution_v3::palw_fp_job_pin_of_context_v1(&ctx), row.job_identity);
        let roots = PalwClaimRootsV1 {
            execution_root: row.execution_root,
            trace_root: row.trace_root,
            output_root: Some(row.output_root),
            attempt_draw: None,
            anchor: ctx.job_id,
            job_pin: Some(row.job_identity),
        };
        assert_eq!(backend.verify_material(&data.capture, roots), PalwMaterialVerdictV1::Matches);
        node.palw_claim_detail_v1(claim).unwrap();
        assert_eq!(node.palw_material_retention_owed_v1(claim).unwrap(), held);
        assert_eq!(node.palw_material_gc_pinned_v1(claim).unwrap(), held);
        let copy = dest.join(filename);
        let mut file = std::fs::File::create_new(&copy).unwrap();
        file.write_all(&bytes).unwrap();
        file.set_modified(mtime).unwrap();
        file.sync_all().unwrap();
        let digest = Hash64::from_bytes(Sha3_512::digest(&bytes).into());
        copies.push((copy, digest));
        evidence.push(serde_json::json!({"claim":claim,"retentionOwed":held,"traceRetentionDaa":row.trace_retention_daa,"traceRoot":row.trace_root,
            "bytes":bytes.len(),"sha3_512":digest,"originalMtimeUnixSeconds":mtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()}));
    }
    let janitor = kaspad_lib::palw_retention::PalwRetentionJanitor::new(
        peer.manager.clone(),
        dest,
        Duration::from_secs(3600),
        cfg.params.palw_rcore_plus_fence(),
    );
    storage_boundary("gc-start");
    let released = janitor.reclaim_for_budget(kaspa_utils::storage_budget::ReclaimMode::Obsolete);
    storage_boundary("gc-end");
    assert!(released > 0 && !copies[1].0.try_exists().unwrap(), "original age or chain conditions do not yet permit expiration");
    assert_eq!(Hash64::from_bytes(Sha3_512::digest(std::fs::read(&copies[0].0).unwrap()).into()), copies[0].1);
    assert_eq!(node.get_sink(), tip);
    eprintln!("paid retention {}", serde_json::json!({"tip":tip,"inputs":evidence,"janitorReportedBytes":released}));
    let (path, digest) = copies.remove(0);
    let claim = path.file_stem().unwrap().to_str().unwrap().parse().unwrap();
    HeldCapture { path, digest, claim }
}
