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
        let janitor = kaspad_lib::palw_retention::PalwRetentionJanitor::for_params(
            peer.manager.clone(),
            self.path.parent().unwrap().to_path_buf(),
            Duration::from_secs(3600),
            &cfg.params,
        );
        assert_eq!(janitor.reclaim_for_budget(kaspa_utils::storage_budget::ReclaimMode::Obsolete), 0);
        assert_eq!(Hash64::from_bytes(Sha3_512::digest(std::fs::read(&self.path).unwrap()).into()), self.digest);
        eprintln!(
            "paid held capture {}",
            serde_json::json!({"stage":stage,"tip":node.get_sink(),"claim":self.claim,"sha3_512":self.digest})
        );
    }
}

pub(super) async fn measure(archive: &WireNode, peer: &WireNode, root: &Path, cfg: &Config, inputs: &Path) -> HeldCapture {
    use sha3::{Digest, Sha3_512};
    let node = peer.factory.retained_fixture_active_consensus_v1();
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        unreachable!()
    };
    let tip = node.get_sink();
    let state = selected_launch_state(&node, &bundle.state, tip);
    let targets: [std::path::PathBuf; 2] = serde_json::from_slice(&std::fs::read(inputs).unwrap()).unwrap();
    let model = bundle.base_class_id;
    let artifact = state.class(&model).unwrap().artifact_root;
    let new_backend = || {
        misaka_palw_base0::backend::Base0Backend::new(
            misaka_palw_base0::classes::resolve_class_v1(&bundle.court, model, artifact, &[]).unwrap(),
        )
        .with_step_ladder_cap(bundle.court.max_step_leaf_count())
        .with_prompt_ids_form(cfg.params.palw_prompt_ids_form_v1())
    };
    let backend = new_backend();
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
        let point = Some((tip, node.get_virtual_daa_score()));
        let basis = if held { "selected" } else { "clear" };
        for recheck in [false, true] {
            assert_eq!(node.palw_material_gc_observed_v1(claim, recheck), Ok((held, point, basis)));
        }
        if held {
            serve_held_interval(archive, &backend, network, claim, &data, &bytes);
            check_wire_opening(peer, cfg, &new_backend(), network, claim, row, tip).await;
        }
        let copy = dest.join(filename);
        let mut file = std::fs::File::create_new(&copy).unwrap();
        file.write_all(&bytes).unwrap();
        file.set_modified(mtime).unwrap();
        file.sync_all().unwrap();
        let digest = Hash64::from_bytes(Sha3_512::digest(&bytes).into());
        copies.push((copy, digest));
        evidence.push(serde_json::json!({"claim":claim,"retentionOwed":held,"traceRetentionDaa":row.trace_retention_daa,"traceRoot":row.trace_root,"jobPin":row.job_identity,"producerBond":row.bond.0.to_string(),
            "bytes":bytes.len(),"sha3_512":digest,"originalMtimeUnixSeconds":mtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()}));
    }
    let janitor = kaspad_lib::palw_retention::PalwRetentionJanitor::for_params(
        peer.manager.clone(),
        dest,
        Duration::from_secs(3600),
        &cfg.params,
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

/// The archive derives the answer and interval from its retained original.
fn serve_held_interval(
    archive: &WireNode,
    source_backend: &misaka_palw_base0::backend::Base0Backend,
    network: Hash64,
    claim: Hash64,
    data: &kaspa_consensus_core::palw_freeprompt_v3::PalwFpCaptureV1,
    original: &[u8],
) {
    use kaspa_consensus_core::palw_freeprompt_v3::palw_fp_answer_encode_v1;
    use kaspa_p2p_flows::palw_gossip::material_is_private;
    let answer = if original.len() <= kaspa_p2p_flows::palw_gossip::PALW_MATERIAL_MAX_BYTES {
        original.to_vec()
    } else {
        palw_fp_answer_encode_v1(
            &data.material.job,
            &data.material.prompt_token_ids,
            &source_backend.fp_committed_output_ids(&data.capture).unwrap(),
        )
    };
    let private = material_is_private(original);
    let opening = source_backend.open_fp_interval_with_close(&data.capture, 0, &data.material.prompt_token_ids, &[]).unwrap();
    let source = archive.flow.palw_gossip();
    let manager = Arc::downgrade(&archive.manager);
    source.set_opening_authorizer(Arc::new(move |req| {
        let manager = manager.upgrade().ok_or(kaspa_p2p_flows::palw_gossip::PalwServeRefusalV1::NotServing)?;
        manager
            .consensus()
            .unguarded_session()
            .with_consensus_api_v1(|api| kaspad_lib::palw_panel::authorize_retained_opening_v1(api, network, req, || private))
    }));
    source.set_material_resolver(Arc::new(move |id| (id == claim).then(|| answer.clone())));
    source.set_interval_opening_resolver(Arc::new(move |id, index, leaf| {
        (id == claim && index == 0 && leaf.is_none()).then(|| opening.clone())
    }));
}

/// A newly synchronized bonded reader obtains both the answer and interval from the
/// negotiated P2P routes and verifies them against its imported claim.
async fn check_wire_opening(
    peer: &WireNode,
    cfg: &Config,
    backend: &misaka_palw_base0::backend::Base0Backend,
    network: Hash64,
    claim: Hash64,
    row: &kaspa_consensus_core::palw_state_v2::PalwClaimStateV2,
    tip: Hash64,
) {
    use kaspa_consensus_core::{
        config::drill::palw_t12_drill_cards_v1,
        palw_backend::PalwFpIntervalVerdictV1,
        palw_freeprompt_v3::{PALW_FP_CAPTURE_V1_MAGIC, palw_fp_answer_decode_v1, palw_fp_capture_parts_v1},
    };
    use kaspa_p2p_flows::palw_gossip::PalwGossipEvent;
    use kaspad_lib::palw_fp_seat::palw_fp_sign_opening_request_v1;
    let node = peer.factory.retained_fixture_active_consensus_v1();
    let peers = peer.flow.hub().active_peers();
    let [source] = peers.as_slice() else {
        panic!("fresh reader must have exactly its archive peer");
    };
    let protocol = source.properties().protocol_version;
    assert!(protocol >= kaspa_p2p_flows::flow_context::PROTOCOL_VERSION_PALW_INTERVAL);
    let daa = node.get_virtual_daa_score();
    let readers = node.palw_claim_readers_v2(claim);
    let (key, requester) = palw_t12_drill_cards_v1(cfg.palw_drill_genesis_salt.as_ref().unwrap())
        .into_iter()
        .filter_map(|card| node.palw_bond_of_pubkey_v2(&card.bond.pubkey).map(|(bond, _)| (card.bond, bond)))
        .filter(|(_, bond)| *bond != row.bond)
        .max_by_key(|(_, bond)| readers.contains(bond))
        .expect("the paid cut must supply a bonded reader distinct from the producer");
    assert_eq!(node.get_sink(), tip);
    let pair = key.keypair();
    let signature = |index| palw_fp_sign_opening_request_v1(&pair.signing_key, network, claim, index, daa).unwrap();
    let target = peer.flow.palw_gossip();
    let mut inbox = target.take_inbox().expect("a fresh peer has no prior evidence consumer");
    target.note_pull_request(claim);
    peer.flow.request_palw_material_signed(claim, key.pubkey.clone(), signature(None), daa).await;
    let answer = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = inbox.recv().await {
            if let PalwGossipEvent::Material { claim: id, bytes } = event
                && id == claim
            {
                return bytes;
            }
        }
        panic!("late reader lost its material inbox");
    })
    .await
    .expect("late reader did not receive the signed pull's answer");
    let answer_bytes = answer.len();
    use sha3::{Digest, Sha3_512};
    let answer_digest = Hash64::from_bytes(Sha3_512::digest(&answer).into());
    let (material, output_ids, kind) = if answer.starts_with(&PALW_FP_CAPTURE_V1_MAGIC) {
        let (material, capture) = palw_fp_capture_parts_v1(&answer, backend.prompt_ids_form()).unwrap();
        (material, backend.fp_committed_output_ids(capture).unwrap(), "signed-fpc1-interval-v1")
    } else {
        let answer = palw_fp_answer_decode_v1(&answer, backend.prompt_ids_form()).unwrap();
        (answer.material, answer.output_token_ids, "signed-fpa1-interval-v1")
    };
    let job = &material.job;
    assert_eq!((job.network_domain, job.executor_bond, job.class_id), (network, row.bond.0, row.class_id));
    target.note_interval_pull_request(claim, 0);
    peer.flow.request_palw_interval_opening(claim, 0, key.pubkey, signature(Some(0)), daa, None).await;
    let interval = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = inbox.recv().await {
            if let PalwGossipEvent::IntervalOpening { claim: id, interval_index: 0, bytes } = event
                && id == claim
            {
                return bytes;
            }
        }
        panic!("late reader lost its opening inbox");
    })
    .await
    .expect("late reader did not receive the signed interval pull");
    let context = backend.fp_opening_job_context_v1(&interval).unwrap();
    assert_eq!(context.job_id, fp_job_id_v3(job));
    assert_eq!(kaspa_consensus_core::palw_fp_execution_v3::palw_fp_job_pin_of_context_v1(&context), row.job_identity);
    let derived = backend.fp_job_context_for_executed_v1(job, output_ids.len().try_into().unwrap()).unwrap();
    assert_eq!(derived, context);
    assert_eq!(backend.output_root_for_context_v1(&context, &output_ids), Some(row.output_root));
    let roots = PalwClaimRootsV1 {
        execution_root: row.execution_root,
        trace_root: row.trace_root,
        output_root: Some(row.output_root),
        attempt_draw: None,
        anchor: context.job_id,
        job_pin: Some(row.job_identity),
    };
    let ids = &material.prompt_token_ids;
    if let Some((_, covered, expected)) = misaka_palw_base0::fp_interval::base0_fp_interval_opening_anchor_v1(&interval) {
        assert!(covered > 0 && covered <= backend.checkpoint_covered_bound_for_context_v1(&context));
        assert_eq!(backend.checkpoint_root_for_context_v1(&context, ids, &output_ids, covered).unwrap(), expected);
    }
    let verdict = if job.decodes_under_v4_rules() {
        backend.verify_fp_interval_opening_under_job_v1(&interval, roots, 0, ids, row.work_leaves, job, &output_ids)
    } else {
        backend.verify_fp_interval_opening(&interval, roots, 0, ids, row.work_leaves)
    };
    assert_eq!(verdict, PalwFpIntervalVerdictV1::Valid);
    assert_eq!(node.get_sink(), tip);
    eprintln!(
        "paid late evidence {}",
        serde_json::json!({"tip":node.get_sink(),"claim":claim,"requestedDaa":daa,
        "evidenceKind":kind,"negotiatedProtocol":protocol,"answerSha3_512":answer_digest,"requesterBond":requester.0.to_string(),"producerBond":row.bond.0.to_string(),
        "readerDistinctFromProducer":requester != row.bond,"interval":0,"answerBytes":answer_bytes,"openingBytes":interval.len(),"jobPin":row.job_identity,"traceRoot":row.trace_root})
    );
}
