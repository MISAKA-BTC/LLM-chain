//! Execute the funded legacy class's actual canonical draws before the MODEL_AUDIT
//! deadline. A reader needs both the raw winning header and its retained material.
use super::*;
use crate::pipeline::virtual_processor::tests::t12_round_lane_e2e::{
    AfterPanelFinal, RealAttemptV1, executed_certification, review_executed_claim,
};
use kaspa_consensus_core::{
    config::class_manifest_const_v1::{QWEN25_A16_8K_MANIFEST_V1, class_id_of_class, inventory_root_of_class},
    palw_prompt_ids_v1::palw_prompt_ids_form_of_class_v1,
};
use misaka_palw_base0::{
    artifact::decode_artifact_file_mapped_v1, classes::canonical_classes_v1, inventory::a16_inventory_root_and_count_v1,
    mmap::ReadOnlyMap, qwen25_a16_backend::Qwen25A16Backend,
};
use sha2::{Digest, Sha256};

#[path = "tb1_legacy_genesis_anchor.rs"]
mod funded_anchor;

#[path = "tb1_s3_retained_claim_material.rs"]
mod s3_material;

#[derive(Serialize, Deserialize)]
struct WinningBlock {
    base: Hash64,
    claim: Hash64,
    raw: RpcRawBlock,
}

#[derive(Serialize, Deserialize)]
struct CertifiedBranch {
    base: Hash64,
    claim: Hash64,
    tip: Hash64,
    blocks: Vec<RpcRawBlock>,
}

fn load_backend(node: &Rig, held: &Path, id: Hash64, root: Hash64, daa: u64) -> Qwen25A16Backend {
    let artifact = std::sync::Arc::new(decode_artifact_file_mapped_v1(std::sync::Arc::new(ReadOnlyMap::open(held).unwrap())).unwrap());
    let class = canonical_classes_v1(&node.bundle.court).into_iter().find(|c| c.class_id() == id).unwrap();
    assert_eq!(a16_inventory_root_and_count_v1(&artifact, &class.profile).unwrap().0, root);
    let form = palw_prompt_ids_form_of_class_v1(node.config.params.palw_prompt_ids_form_at(daa), &class.profile);
    Qwen25A16Backend::new(artifact, node.config.params.net.to_string().into_bytes(), class.profile, class.canonical_job)
        .expect("held genesis class must be locally executable")
        .with_step_ladder_cap(node.bundle.court.max_step_leaf_count())
        .with_prompt_ids_form(form)
}

pub(in super::super) async fn extend_with_certified_work(
    node: &mut Rig,
    held: &Path,
    funding: TransactionOutpoint,
    close_blue: u64,
    output: &Path,
) {
    let base = node.chain.sink();
    let mut funds = node
        .api()
        .get_virtual_utxos(None, 1_000_000, false)
        .into_iter()
        .find(|(outpoint, _)| *outpoint == funding)
        .expect("recovery work requires an unspent lifecycle funding output");
    genesis_seats::renew(node, held, &mut funds).await;

    let id = class_id_of_class(QWEN25_A16_8K_MANIFEST_V1, 1);
    let root = inventory_root_of_class(QWEN25_A16_8K_MANIFEST_V1, 1);
    let facts = node.api().palw_producer_facts_v2(id, Some(node.chain.bonds[1].0)).unwrap();
    assert!(!facts.is_base_class && facts.artifact_root == root);
    facts
        .ready_to_produce_v3(
            TestConsensus::palw_v2_registry_keypair(1).verification_key.as_ref(),
            node.bundle.state.rcore_plus_active_at(facts.daa_score),
        )
        .unwrap();
    let backend = load_backend(node, held, id, root, facts.daa_score);
    let step = node.config.params.target_time_per_block();
    let result = node.chain.real_attempt_with_backend(1, step, id, &backend).await;
    let digest = result.replay_with_backend(&node.chain, &backend).expect("verify the new work on its own selected branch");
    review_executed_claim(&mut node.chain, &mut funds, &result, &backend, digest, AfterPanelFinal::Executed).await;
    let cert = executed_certification(&node.chain, result.claim);
    let tip = node.chain.sink();
    assert!(node.api().get_header(tip).unwrap().blue_score < close_blue, "additional work ran past the original assessment close");
    assert!(node.chain.tip_state().1.safe_frontier().0 >= result.block.header.blue_score);
    funded_anchor::save(node, result.claim, base, output);
    peer_log!(
        "arithmetic PANEL recovery work {}",
        serde_json::json!({"base":base,"claim":result.claim,"accepted":result.block.hash(),"tip":tip,
            "certified_daa":cert.outcome.unwrap().1,"approvals":cert.positive_positions()})
    );
}

pub(in super::super) fn append_certified_work(path: &Path, mut writer: impl std::io::Write, deadline: u64) {
    let branch: CertifiedBranch = serde_json::from_reader(std::io::BufReader::new(File::open(path).unwrap())).unwrap();
    assert!(!branch.blocks.is_empty());
    for block in branch.blocks {
        assert!(block.header.daa_score < deadline, "additional certification crossed the signed deadline");
        serde_json::to_writer(&mut writer, &block).unwrap();
        writer.write_all(b"\n").unwrap();
    }
}

/// Independently validate every block used to certify the new non-floor claim.
pub(in super::super) async fn replay_certified_work(node: &mut Rig, path: &Path, close_blue: u64, release_from_daa: u64) -> Hash64 {
    let branch: CertifiedBranch = serde_json::from_reader(std::io::BufReader::new(File::open(path).unwrap())).unwrap();
    assert_eq!(node.chain.sink(), branch.base);
    assert!(!branch.blocks.is_empty());
    let mut pruning_point = node.api().get_header(branch.base).unwrap().pruning_point;
    for raw in &branch.blocks {
        assert!(raw.header.blue_score < close_blue && raw.header.daa_score < release_from_daa);
        genesis_seats::replay(node, raw).await;
        let point = node.api().get_header(node.chain.sink()).unwrap().pruning_point;
        if point != pruning_point {
            super::await_pruning_capture(node, point).await;
            pruning_point = point;
        }
    }
    assert_eq!(node.chain.sink(), branch.tip);
    let (_, state) = node.chain.tip_state();
    let claim = state.claim(&branch.claim).expect("the recorded continuation must contain its claim");
    assert_eq!(claim.class_id, class_id_of_class(QWEN25_A16_8K_MANIFEST_V1, 1));
    assert!(claim.accepted_blue_score > node.api().get_header(branch.base).unwrap().blue_score);
    assert!(state.safe_frontier().0 >= claim.accepted_blue_score);
    let row = executed_certification(&node.chain, branch.claim);
    let tip_header = node.api().get_header(branch.tip).unwrap();
    peer_log!(
        "arithmetic PANEL recovery work replay {}",
        serde_json::json!({"pid":std::process::id(),"blue":tip_header.blue_score,"daa":tip_header.daa_score,
            "base":branch.base,"claim":branch.claim,"accepted":claim.accepted_block,"tip":branch.tip,
            "certified_daa":row.outcome.unwrap().1,"approvals":row.positive_positions()})
    );
    branch.tip
}

pub(super) async fn run(node: &mut Rig, held: &Path, dir: &Path, produce: bool, renewed: Hash64) {
    let id = class_id_of_class(QWEN25_A16_8K_MANIFEST_V1, 1);
    let root = inventory_root_of_class(QWEN25_A16_8K_MANIFEST_V1, 1);
    let (base, state) = node.chain.tip_state();
    let facts = node.api().palw_producer_facts_v2(id, Some(node.chain.bonds[1].0)).unwrap();
    assert_eq!(facts.artifact_root, root);
    facts
        .ready_to_produce_v3(
            TestConsensus::palw_v2_registry_keypair(1).verification_key.as_ref(),
            node.bundle.state.rcore_plus_active_at(facts.daa_score),
        )
        .unwrap();
    assert!(!facts.is_base_class && facts.class_target > 0);
    assert!(state.bond_budget().unwrap().model_blocks_available_v1(&id, facts.daa_score) > 0);
    let backend = load_backend(node, held, id, root, facts.daa_score);
    let record = dir.join("winning.json");
    let capture = dir.join("capture.bin");
    let result = if produce {
        std::fs::create_dir(dir).expect("fresh output directory for the real draw");
        let step = node.config.params.target_time_per_block();
        let result = node.chain.draw_with_backend(1, step, id, &backend, None).await;
        let row = WinningBlock { base, claim: result.claim, raw: RpcRawBlock::from(&result.block) };
        let mut bytes = File::create_new(&capture).unwrap();
        bytes.write_all(&result.material).unwrap();
        bytes.sync_all().unwrap();
        let mut head = File::create_new(&record).unwrap();
        serde_json::to_writer(&mut head, &row).unwrap();
        head.sync_all().unwrap();
        result
    } else {
        let row: WinningBlock = serde_json::from_reader(File::open(&record).unwrap()).unwrap();
        assert_eq!(row.base, base);
        let block = Block::try_from(row.raw.clone()).unwrap();
        genesis_seats::replay(node, &row.raw).await;
        RealAttemptV1 { block, claim: row.claim, material: std::fs::read(&capture).unwrap() }
    };
    let digest = result.replay_with_backend(&node.chain, &backend).expect("independent replay of actual non-floor job");
    let (tip, state) = node.chain.tip_state();
    let claim = state.claim(&result.claim).unwrap();
    assert_eq!((claim.class_id, claim.accepted_block, claim.bond), (id, tip, node.chain.bonds[1]));
    peer_log!(
        "legacy genesis claim {} {}",
        std::process::id(),
        serde_json::json!({
            "base":base,"class":id,"artifact":root,"claim":result.claim,"tip":tip,"state":state.state_root(),"daa":node.chain.daa_of(tip),
            "target":format!("{:032x}",facts.class_target),"phase":format!("{:?}",claim.phase),"replay":faster_hex::hex_string(&digest),
            "capture_bytes":result.material.len(),"capture_sha256":faster_hex::hex_string(&Sha256::digest(&result.material)),
            "trace":claim.trace_root,"output":claim.output_root,"execution":claim.execution_root
        })
    );
    let write = std::env::var_os("MISAKA_PRIVATE_GENESIS_CERTIFY_WRITE");
    let read = std::env::var_os("MISAKA_PRIVATE_GENESIS_CERTIFY_READ");
    let checkpoint = std::env::var_os("MISAKA_PRIVATE_GENESIS_FINAL_WRITE");
    assert!(checkpoint.is_none() || (write.is_none() && read.is_none()), "choose one Final or certification output");
    if let Some(path) = std::env::var_os("MISAKA_PRIVATE_GENESIS_SUFFIX_READ") {
        assert!(checkpoint.is_none() && write.is_none() && read.is_none(), "cold suffix inspection must not mine or attest");
        let branch: CertifiedBranch = serde_json::from_reader(std::io::BufReader::new(File::open(path).unwrap())).unwrap();
        assert_eq!((branch.base, branch.claim), (tip, result.claim));
        assert!(!branch.blocks.is_empty());
        for raw in &branch.blocks {
            genesis_seats::replay(node, raw).await;
        }
        let (end, state) = node.chain.tip_state();
        assert_eq!(end, branch.tip);
        let claim = state.claim(&result.claim).unwrap();
        assert_eq!(claim.accepted_block, tip);
        use kaspa_consensus_core::palw_security_certification_v1::*;
        let route = state.kernel_route_state_v1().unwrap();
        let row: PalwClaimCertificationRowV1 = route
            .aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_claim_key_v1(&palw_certification_id_v1(&result.claim)))
            .unwrap();
        let network: PalwCertificationNetworkRowV1 =
            route.aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_network_key_v1()).unwrap_or_default();
        let daa = node.chain.daa_of(end);
        let anchor = state.round_seed_anchor().map(|a| (a.span, a.block));
        let policy = node.chain.bundle.state.rfc0018_v1().unwrap().certification;
        peer_log!(
            "legacy genesis recovered {} {}",
            std::process::id(),
            serde_json::json!({
                "claim":result.claim,"accepted":tip,"tip":end,"state":state.state_root(),"blocks":branch.blocks.len(),"daa":daa,
                "phase":format!("{:?}",claim.phase),"final_daa":row.final_daa,"committed_span":row.committed_span,
                "current_seed_anchor":anchor,"drawn_daa":row.drawn_daa,"draws":row.draws.len(),"approvals":row.positive_positions(),
                "outcome":format!("{:?}",row.outcome),"epoch":network.epoch,"network_draws":network.draws,
                "epoch_cap":policy.draws_per_epoch,
                "anchor_delay_spans":policy.anchor_delay_spans,"certify_by_daa":row.committed_daa+policy.certify_by_daa,
                "claim_local_settlement":node.chain.bundle.state.claim_local_settlement_active_at(claim.accepted_daa),
                "replay":faster_hex::hex_string(&digest)
            })
        );
        if let Some(path) = std::env::var_os("MISAKA_PRIVATE_GENESIS_FUNDED_ANCHOR") {
            assert!(row.outcome.is_none() && row.anchor.is_none() && row.draws.is_empty());
            funded_anchor::continue_final(
                node,
                &branch,
                &result,
                &backend,
                digest,
                row.committed_daa + policy.certify_by_daa,
                Path::new(&path),
            )
            .await;
        }
        return;
    }
    let final_only = checkpoint.is_some();
    match (checkpoint.or(write), read) {
        (Some(path), None) => {
            let mut funds = genesis_seats::funding_change(node, renewed);
            let slot = claim.bind_base_daa() + node.bundle.panel.anchor_delay();
            let registry = node.api().palw_model_registry_v1().unwrap();
            let expires: Vec<_> = registry
                .readiness
                .iter()
                .filter(|r| r.class_id == id)
                .map(|r| (r.bond, r.row.proved_daa.saturating_add(registry.readiness_max_age_daa)))
                .collect();
            let stale_at_slot = expires.iter().filter(|(_, until)| *until < slot).count();
            peer_log!(
                "legacy genesis seat horizon claim={} slot={} max_age={} expiring_before_slot={} seats={:?}",
                result.claim,
                slot,
                registry.readiness_max_age_daa,
                stale_at_slot,
                expires
            );
            if stale_at_slot > 0 {
                genesis_seats::renew(node, held, &mut funds).await;
            }
            let after_final = if final_only { AfterPanelFinal::Checkpoint } else { AfterPanelFinal::Executed };
            review_executed_claim(&mut node.chain, &mut funds, &result, &backend, digest, after_final).await;
            funded_anchor::save(node, result.claim, tip, Path::new(&path));
            if final_only {
                let (end, state) = node.chain.tip_state();
                let row = state.claim(&result.claim).unwrap();
                assert_eq!(row.accepted_block, tip);
                peer_log!(
                    "legacy genesis final checkpoint claim={} accepted={} tip={} phase={:?} state={}",
                    result.claim,
                    tip,
                    end,
                    row.phase,
                    state.state_root()
                );
                return;
            }
        }
        (None, Some(path)) => {
            let branch: CertifiedBranch = serde_json::from_reader(std::io::BufReader::new(File::open(path).unwrap())).unwrap();
            assert_eq!((branch.base, branch.claim), (tip, result.claim));
            assert!(!branch.blocks.is_empty());
            for raw in &branch.blocks {
                genesis_seats::replay(node, raw).await;
            }
            assert_eq!(node.chain.sink(), branch.tip);
        }
        (None, None) => return,
        _ => panic!("certification either writes or reads one branch"),
    }
    let row = executed_certification(&node.chain, result.claim);
    assert!(row.attestations.iter().all(|a| a.transcript == digest));
    let (end, state) = node.chain.tip_state();
    let claim = state.claim(&result.claim).unwrap();
    assert_eq!(claim.accepted_block, tip);
    assert!(matches!(claim.phase, kaspa_consensus_core::palw_state_v2::PalwClaimPhaseV2::Final { .. }));
    peer_log!(
        "legacy genesis certification {} {}",
        std::process::id(),
        serde_json::json!({"claim":result.claim,"class":claim.class_id,"accepted":tip,"final_daa":row.final_daa,
            "certified_daa":row.outcome.unwrap().1,"drawn":row.draws.len(),"approvals":row.positive_positions(),
            "replay":faster_hex::hex_string(&digest),"tip":end,"state":state.state_root(),"frontier":state.safe_frontier()})
    );
}

fn open_private_snapshot(path: &Path) -> std::sync::Arc<kaspa_database::prelude::DB> {
    let files_limit = 32;
    let guard = kaspa_utils::fd_budget::acquire_guard(files_limit).unwrap();
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(files_limit);
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, path, false).unwrap();
    std::sync::Arc::new(kaspa_database::prelude::DB::new(inner, guard))
}

/// Audit the actual closed IBD receiver without starting either node or rewriting either DB.
#[test]
#[ignore = "requires distinct sealed Round 16 archival and terminal receiver consensus databases"]
fn round16_cold_primary_state_and_suffix_match() {
    use crate::{
        model::stores::{
            headers::{DbHeadersStore, HeaderStoreReader},
            palw_state_v2::DbPalwStateV2Store,
            virtual_state::VirtualState,
        },
        pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration,
    };
    use kaspa_consensus_core::{
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwStateCarriageV2, apply_delta_v2, revert_delta_v2},
    };
    use kaspa_database::{
        prelude::{CachePolicy::Empty, CachedDbItem},
        registry::DatabaseStorePrefixes,
    };

    let paths = ["MISAKA_PRIVATE_GENESIS_SUFFIX_DB", "MISAKA_ROUND16_TERMINAL_DB"]
        .map(|name| std::fs::canonicalize(std::env::var_os(name).expect(name)).unwrap());
    assert_ne!(paths[0], paths[1]);
    let (config, _, _, _) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let dbs = paths.each_ref().map(|path| open_private_snapshot(path));
    let headers = DbHeadersStore::new(dbs[0].clone(), Empty, Empty);
    let sinks = dbs.each_ref().map(|db| {
        CachedDbItem::<Arc<VirtualState>>::new(db.clone(), DatabaseStorePrefixes::VirtualState.into())
            .read()
            .unwrap()
            .ghostdag_data
            .selected_parent
    });
    let stores = dbs.map(|db| {
        DbPalwStateV2Store::new(db, Empty)
            .with_uncertified_weightless(config.params.palw_uncertified_weightless)
            .with_canonical_work_daa(config.params.palw_canonical_work_daa())
            .with_native39_frontier_context_v1(&config.params)
    });
    let [(tip, mut archive), (other, mut pruned)] = stores.each_ref().map(|s| s.load_tip(&bundle.state).unwrap().unwrap());
    assert_eq!([tip, other], sinks);
    assert_eq!(tip, other);
    assert_eq!(archive.last_point().unwrap().daa_score, 51258);
    assert!(archive == pruned, "cold tip primary state or rebuilt indices differ");
    let root = archive.state_root();
    let primary = PalwStateCarriageV2::from_state(&archive);
    let rows = primary.kernel_route.as_ref().map_or(0, |route| route.aux.len());
    println!(
        "terminal={tip} root={root} primary_bytes={} bonds={} classes={} claims={} court_sessions={} pending_payouts={} model_markets={} moe2_settlements={} kernel_aux_rows={rows}",
        borsh::object_length(&primary).unwrap(),
        primary.bonds.len(),
        primary.classes.len(),
        primary.claims.len(),
        primary.court_sessions.len(),
        primary.pending_payouts.len(),
        primary.model_markets.len(),
        primary.private_moe2_exec_settlements.len()
    );
    let mut suffix = Vec::new();
    for _ in 0..32 {
        let child = archive.last_point().unwrap().block;
        let [(left_root, left), (right_root, right)] = stores.each_ref().map(|s| s.delta_of(child).unwrap());
        assert_eq!(left_root, archive.state_root());
        assert_eq!(right_root, left_root);
        assert!(left == right, "journal differs at {child}");
        archive = revert_delta_v2(&archive, &left, &bundle.state).unwrap();
        pruned = revert_delta_v2(&pruned, &right, &bundle.state).unwrap();
        let header = headers.get_header(child).unwrap();
        assert_eq!(archive.state_root(), header.palw_state_root);
        assert!(archive == pruned, "rollback states differ at {child}");
        suffix.push((left_root, left));
    }
    println!("oldest_parent={} daa={}", archive.last_point().unwrap().block, archive.last_point().unwrap().daa_score);
    for (expected, delta) in suffix.iter().rev() {
        archive = apply_delta_v2(&archive, delta, &bundle.state).unwrap();
        pruned = apply_delta_v2(&pruned, delta, &bundle.state).unwrap();
        assert_eq!(archive.state_root(), *expected);
        assert!(archive == pruned, "forward replay states differ at {}", delta.point.block);
    }
    assert_eq!(archive.last_point().unwrap().block, tip);
    assert_eq!(archive.state_root(), root);
    assert!(PalwStateCarriageV2::from_state(&archive) == primary);
}

#[test]
#[ignore = "requires the preserved private Round 16 ConsensusV2 database"]
fn verify_recovery_pruning_snapshot_at_selected_successor() {
    use crate::{
        model::stores::{
            headers::{DbHeadersStore, HeaderStoreReader},
            palw_state_v2::DbPalwStateV2Store,
            pruning::{DbPruningStore, PruningStoreReader},
            selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
        },
        pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration,
    };
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
    use kaspa_database::prelude::CachePolicy::Empty;
    use std::path::PathBuf;

    let source = PathBuf::from(std::env::var_os("MISAKA_PRIVATE_GENESIS_SUFFIX_DB").unwrap());
    let copy_dir = kaspa_database::utils::get_kaspa_tempdir();
    let copy = copy_dir.path().join("db");
    crate::pipeline::virtual_processor::tests::copy_closed_fixture_db(&source, &copy);
    let (mut config, _, _, _) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
    config.is_archival = true;
    let original = open_private_snapshot(&source);
    let original_pruning = DbPruningStore::new(original.clone());
    let original_point = original_pruning.pruning_point_and_index().unwrap();
    let original_retention = original_pruning.retention_period_root().unwrap();
    assert_eq!(original_retention, original_pruning.retention_checkpoint().unwrap());
    let old_snapshot = DbPalwStateV2Store::new(original, Empty).pruning_snapshot_key().unwrap().unwrap().0;
    assert_ne!(old_snapshot, original_point.0, "fixture must require recovery");
    println!("recovering point={} from captured={old_snapshot}", original_point.0);
    let consensus = stable_panel::reopen_checkpoint(&config, &copy);
    let unchanged_sink = consensus.get_sink();
    let ctx = crate::pipeline::virtual_processor::tests::TestContext::new(consensus);
    assert_eq!(ctx.consensus.get_sink(), unchanged_sink);
    let donor = &ctx.consensus;
    let point = original_point.0;
    let header = donor.get_header(point).unwrap();
    assert!(config.is_evm_active(header.daa_score));
    let (evm, accounts) = donor.pruning_point_evm_state(point).expect("servable EVM snapshot");
    assert_eq!(evm.commitment_root(), header.evm_commitment_root);
    let restored = kaspa_evm::snapshot::seed_cachedb(&accounts).unwrap();
    assert_eq!(evm.state_root, kaspa_hashes::EvmH256::from_bytes(kaspa_evm::state::state_root(&restored).0));
    assert_eq!(donor.pruning_point_overlay_snapshot().expect("servable overlay").pruning_point, point);

    use kaspa_consensus_core::muhash::MuHashExtensions;
    let mut utxos = kaspa_muhash::MuHash::new();
    let mut cursor = None;
    let mut count = 0;
    loop {
        let page = donor.get_pruning_point_utxos(point, cursor, 32, cursor.is_some()).unwrap();
        if page.is_empty() {
            break;
        }
        for (outpoint, entry) in &page {
            utxos.add_utxo(outpoint, entry);
        }
        let next = page.last().unwrap().0;
        assert_ne!(cursor, Some(next));
        cursor = Some(next);
        count += page.len();
    }
    assert_eq!(utxos.finalize(), header.utxo_commitment);
    let lease = donor.palw_reserve_native_snapshot_v1(point).unwrap();
    let carriage = donor.try_pruning_point_palw_state_shared_v1(point).unwrap().expect("servable PALW snapshot");
    let declarations = donor.palw_class_carriages_for_snapshot_v1(&carriage, true).expect("complete class declarations");
    println!("donor UTXOs={count} EVM_commitment={} class_declarations={}", header.evm_commitment_root, declarations.len());
    donor.palw_validate_snapshot_declarations_v1(&carriage, &declarations, true).unwrap();
    drop((carriage, lease));
    drop(ctx);
    let mut pruned = config.clone();
    pruned.is_archival = false;
    pruned.evm_retire_206 = true;
    pruned.evm_flat_authoritative = true;
    pruned.evm_shadow_state_backend = true;
    pruned.evm_history_mode = kaspa_consensus_core::evm::EvmHistoryMode::Recent;
    let reader = stable_panel::reopen_checkpoint(&pruned, &copy);
    // Use normal recovery with the retention root still at the saved checkpoint.
    assert!(reader.recover_pruning_for_tests());
    assert!(reader.recover_pruning_for_tests(), "reuse the persisted EVM checkpoint");
    assert_eq!(reader.get_sink(), unchanged_sink);
    // Inject a damaged local EVM checkpoint only in the disposable copy, after
    // verifying the served state. Pruning must preserve its reconstruction inputs.
    use crate::model::stores::evm::{DbEvmStateCheckpointStore, EvmStateCheckpointStoreReader};
    let anchors = DbEvmStateCheckpointStore::new(reader.virtual_processor().db.clone(), Empty);
    let mut damaged = anchors.get(point).unwrap().expect("persisted checkpoint");
    damaged.checksum[0] ^= 1;
    let mut batch = rocksdb::WriteBatch::default();
    anchors.delete_batch(&mut batch, point).unwrap();
    reader.virtual_processor().db.write(batch).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    anchors.insert_batch(&mut batch, point, damaged).unwrap();
    reader.virtual_processor().db.write(batch).unwrap();
    assert!(!reader.recover_pruning_for_tests(), "a corrupt checkpoint must defer pruning recovery");
    drop(anchors);
    drop(reader);
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let db = open_private_snapshot(&copy);
    let recovered = DbPruningStore::new(db.clone());
    assert_eq!(recovered.retention_period_root().unwrap(), original_retention);
    assert_eq!(recovered.retention_checkpoint().unwrap(), original_retention);
    let (point, generation) = recovered.pruning_point_and_index().unwrap();
    assert_eq!((point, generation), original_point);
    assert_ne!(point, config.params.genesis.hash);
    assert!(generation > 0);
    let selected = DbSelectedChainStore::new(db.clone(), Empty);
    let successor = selected.get_by_index(selected.get_by_hash(point).unwrap() + 1).unwrap();
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let store = DbPalwStateV2Store::new(db, Empty)
        .with_uncertified_weightless(config.params.palw_uncertified_weightless)
        .with_canonical_work_daa(config.params.palw_canonical_work_daa())
        .with_native39_frontier_context_v1(&config.params);
    let (captured, state) = store.load_pruning_snapshot_retained_v1(&bundle.state).unwrap().expect("captured pruning snapshot");
    assert_eq!(point, captured);
    let root = state.state_root();
    let successor_header = headers.get_header(successor).unwrap();
    assert_eq!(kaspa_consensus_core::hashing::header::hash(&successor_header), successor);
    assert_eq!(successor_header.palw_state_root, root);
    println!(
        "pruning point={point} index={generation} daa={} successor={successor} root={root}",
        headers.get_header(point).unwrap().daa_score
    );
}

#[test]
#[ignore = "requires a preserved private consensus DB and its accepted raw block archive"]
fn verify_recovery_snapshot_tip() {
    use crate::{
        model::stores::{
            headers::{DbHeadersStore, HeaderStoreReader},
            palw_state_v2::DbPalwStateV2Store,
        },
        pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration,
    };
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
    use kaspa_database::prelude::CachePolicy::Empty;
    use std::io::{BufRead, BufReader};

    let db = open_private_snapshot(Path::new(&std::env::var_os("MISAKA_PRIVATE_GENESIS_SUFFIX_DB").unwrap()));
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let (config, _, _, _) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let store = DbPalwStateV2Store::new(db, Empty)
        .with_uncertified_weightless(config.params.palw_uncertified_weightless)
        .with_canonical_work_daa(config.params.palw_canonical_work_daa())
        .with_native39_frontier_context_v1(&config.params);
    let point = store.tip_record().unwrap().unwrap();
    let (tip, state) = store.load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!((tip, state.state_root()), (point.block, point.state_root));
    let header = headers.get_header(tip).unwrap();
    assert_eq!(kaspa_consensus_core::hashing::header::hash(&header), tip);
    let archive = File::open(std::env::var_os("MISAKA_PRIVATE_SNAPSHOT_ARCHIVE").unwrap()).unwrap();
    for line in BufReader::new(archive).lines() {
        let raw: RpcRawBlock = serde_json::from_str(&line.unwrap()).unwrap();
        if raw.header.blue_score != header.blue_score {
            continue;
        }
        let block = Block::try_from(raw).unwrap();
        if block.hash() == tip {
            assert_eq!(block.header.daa_score, header.daa_score);
            println!("snapshot tip={tip} daa={} blue={} state_root={}", header.daa_score, header.blue_score, point.state_root);
            let conviction = config.params.palw_tir_public_conviction_v1_fence();
            let active = conviction.is_some_and(|fence| fence.is_active(header.daa_score));
            let classes: Vec<_> = state
                .classes_iter()
                .map(|(id, class)| {
                    let tir = state.tir_class_v1(id);
                    serde_json::json!({
                        "class": id, "root": class.artifact_root, "registered_daa": class.registered_daa,
                        "status": format!("{:?}", class.status), "tokenizer": state.class_tokenizer_listing_v1(id),
                        "tir_context": tir.map(|record| record.facts.max_context),
                        "tir_held": tir.map(|record| record.facts.held),
                        "free_prompt_lane": kaspa_consensus_core::palw_state_v2::palw_fp_lane_available_v1(
                            &state, &bundle.state, id, active),
                    })
                })
                .collect();
            println!(
                "snapshot_studio_inventory={}",
                serde_json::json!({
                    "genesis": config.params.genesis.hash, "tip": tip, "state_root": point.state_root,
                    "daa": header.daa_score, "blue": header.blue_score,
                    "funded_tir_from_daa": conviction.map(|fence| fence.daa_score()), "classes": classes,
                })
            );
            return;
        }
    }
    panic!("materialized PALW tip {tip} missing from the supplied archive");
}

/// Export a retained private suffix from a read-only database copy. Readers
/// validate the raw blocks from the signed job as usual; no state is imported.
#[test]
#[ignore = "requires a copied private consensus DB and the accepted native job"]
fn export_genesis_claim_suffix() {
    use crate::model::stores::{
        block_transactions::{BlockTransactionsStoreReader, DbBlockTransactionsStore},
        evm::{DbEvmPayloadStore, EvmPayloadStoreReader},
        ghostdag::{DbGhostdagStore, GhostdagStoreReader},
        headers::{DbHeadersStore, HeaderStoreReader},
        palw_state_v2::DbPalwStateV2Store,
    };
    use kaspa_database::prelude::{CachePolicy::Empty, StoreResultExt};
    use std::sync::Arc;
    let db = open_private_snapshot(Path::new(&std::env::var_os("MISAKA_PRIVATE_GENESIS_SUFFIX_DB").unwrap()));
    let held = std::path::PathBuf::from(std::env::var_os("MISAKA_PRIVATE_GENESIS_ATTEMPT_READ").unwrap());
    let winning: WinningBlock = serde_json::from_reader(File::open(held.join("winning.json")).unwrap()).unwrap();
    let base = Block::try_from(winning.raw).unwrap().hash();
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let ghost = DbGhostdagStore::new(db.clone(), 0, Empty, Empty);
    let bodies = DbBlockTransactionsStore::new(db.clone(), Empty);
    let payloads = DbEvmPayloadStore::new(db.clone(), Empty);
    use crate::pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::arm_private_registration;
    use kaspa_consensus_core::{
        palw_attempt_v2::{PalwAttemptEnvelopeV2, attempt_id_v2},
        palw_mode_v2::PalwConsensusMode,
        palw_security_certification_v1::*,
        palw_state_v2::PalwDeltaEntryV2,
    };
    let (config, _, _, _) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let store = DbPalwStateV2Store::new(db, Empty)
        .with_uncertified_weightless(config.params.palw_uncertified_weightless)
        .with_canonical_work_daa(config.params.palw_canonical_work_daa())
        .with_native39_frontier_context_v1(&config.params);
    let point = store.tip_record().unwrap().unwrap();
    let (tip, state) = store.load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!((tip, state.state_root()), (point.block, point.state_root));
    let route = state.kernel_route_state_v1().unwrap();
    let row: PalwClaimCertificationRowV1 = route
        .aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_claim_key_v1(&palw_certification_id_v1(&winning.claim)))
        .unwrap();
    let network: PalwCertificationNetworkRowV1 =
        route.aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_network_key_v1()).unwrap_or_default();
    let mut candidates = 0usize;
    let mut admitted = 0usize;
    let mut seeded = 0usize;
    let start_daa = headers.get_header(base).unwrap().daa_score;
    let mut at = point.block;
    let mut blocks = Vec::new();
    while at != base {
        let header = headers.get_header(at).unwrap();
        assert_eq!(kaspa_consensus_core::hashing::header::hash(&header), at);
        assert!(header.daa_score >= start_daa);
        if header.daa_score >= row.final_daa && !header.palw_commitment.is_empty() {
            let envelope = PalwAttemptEnvelopeV2::decode_wire(&header.palw_commitment).unwrap();
            let claim = attempt_id_v2(&envelope.attempt);
            let (_, delta) = store.delta_of(at).unwrap();
            candidates += 1;
            admitted += usize::from(
                delta.entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::Claim { key, old: None, new: Some(_) } if *key == claim)),
            );
            seeded += usize::from(
                delta.entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::RoundSeedAnchor { new: Some(a), .. } if a.block == at)),
            );
        }
        let block = Block {
            header,
            transactions: bodies.get(at).unwrap(),
            evm_payload: Arc::new(payloads.get(at).optional().unwrap().unwrap_or_default()),
        };
        let raw = RpcRawBlock::from(&block);
        assert_eq!(Block::try_from(raw.clone()).unwrap().hash(), at);
        blocks.push(raw);
        at = ghost.get_selected_parent(at).unwrap();
    }
    blocks.reverse();
    assert!(!blocks.is_empty());
    let count = blocks.len();
    let end_daa = blocks.last().unwrap().header.daa_score;
    peer_log!(
        "legacy genesis journal {}",
        serde_json::json!({
            "claim": winning.claim, "tip": tip, "state_root":point.state_root, "daa":end_daa,
            "final_daa":row.final_daa,"committed_span":row.committed_span,"drawn_daa":row.drawn_daa,
            "draws":row.draws.len(),"outcome":format!("{:?}",row.outcome),"approvals":row.positive_positions(),
            "epoch":network.epoch,"network_draws":network.draws,"epoch_cap":bundle.state.rfc0018_v1().unwrap().certification.draws_per_epoch,
            "post_final_attempt_blocks":candidates,"attempt_claims_created":admitted,"seed_anchor_writes":seeded,
            "latest_seed":state.round_seed_anchor().map(|a| (a.span,a.block))
        })
    );
    let mut writer =
        std::io::BufWriter::new(File::create_new(std::env::var_os("MISAKA_PRIVATE_GENESIS_SUFFIX_WRITE").unwrap()).unwrap());
    serde_json::to_writer(&mut writer, &CertifiedBranch { base, claim: winning.claim, tip: point.block, blocks }).unwrap();
    writer.flush().unwrap();
    writer.get_ref().sync_all().unwrap();
    eprintln!(
        "exported accepted job={} base={} tip={} daa={} state={} blocks={}",
        winning.claim, base, point.block, end_daa, point.state_root, count
    );
}

/// Check the actual durable snapshot frames, before any journal walk to virtual.
#[test]
#[ignore = "requires the sealed S3 DAA 8602, 8667 and 8703 generations"]
fn s3_cold_pruning_frames_preserve_awarded_and_covering_claims() {
    use crate::model::stores::{palw_class_carriage::DbPalwClassCarriageStore, palw_state_v2::DbPalwStateV2Store};
    use kaspa_consensus_core::{
        palw_class_sync_v1::validate_class_declaration_v1, palw_native_resource_v1::preflight_native_snapshot_v1,
        palw_state_v2::PalwStateCarriageV2,
    };
    use kaspa_database::prelude::CachePolicy::Empty;

    let pool = std::path::PathBuf::from(std::env::var_os("MISAKA_S3_SNAPSHOTS").unwrap());
    let award: Hash64 = "70894ea93a9428de8ea6335ea9cc1dbb70b341e2a8a2808b82185b7bb41179e9c7583f814725a5ccf3b4d3a0b40d644aee1aa793266960302ee65d4354684448".parse().unwrap();
    let covering: Hash64 = "4501e672586bf6c9d7833296e53c4f2592f17e879ecfe44d55a4d6d3c74ceb197f9b2aee2bc0ec76f3d36f40e19cf6293f76521c4884f6c2bfd928d2dfa3456e".parse().unwrap();
    for (generation, daa) in [
        ("ef7c7a37e92c440fa3ef4f487455f1b8", 8602),
        ("72e6a8b458184ee6ab3b67ac939f918b", 8667),
        ("bda15b77344d4277b7a1a63c690da3a1", 8703),
    ] {
        let mut baseline = None;
        for peer in 0..3 {
            let path = pool
                .join(generation)
                .join(format!("data/run-1795508221092963000/peer-{peer}/misaka-testnet-12/datadir/consensus/consensus-001"));
            let db = open_private_snapshot(&path);
            let store = DbPalwStateV2Store::new(db.clone(), Empty);
            let declarations = DbPalwClassCarriageStore::new(db, Empty);
            let record = store.tip_record().unwrap().unwrap();
            assert_eq!(store.state_root_of(record.block).unwrap(), record.state_root);
            let primary: PalwStateCarriageV2 = borsh::from_slice(&record.carriage_borsh).unwrap();
            let point = primary.last_point.unwrap();
            assert_eq!((point.block, point.daa_score), (record.block, daa));
            assert_eq!(primary.claims.len(), if daa == 8703 { 24 } else { 23 });
            assert!(primary.claims.contains_key(&award) && primary.claims.contains_key(&covering));
            if peer == 1 {
                s3_material::verify(
                    &pool.join(generation).join("data/run-1795508221092963000"),
                    award,
                    &primary.claims[&award],
                    covering,
                    &primary.claims[&covering],
                );
            }
            let mut auxiliary = Vec::new();
            for (id, class) in &primary.classes {
                if let Some(row) = declarations.get_checked(*id).unwrap() {
                    assert_eq!((row.registered_daa, row.artifact_root), (class.registered_daa, class.artifact_root));
                    validate_class_declaration_v1(*id, class, primary.class_semantics.get(id), &row.carriage).unwrap();
                    auxiliary.push((*id, row.carriage.clone()));
                }
            }
            assert_eq!(auxiliary.len(), 2, "both saved declarations must be available");
            let mut frame = Vec::new();
            frame.extend_from_slice(&1u16.to_le_bytes());
            frame.extend_from_slice(&(record.carriage_borsh.len() as u64).to_le_bytes());
            frame.extend_from_slice(&record.carriage_borsh);
            borsh::BorshSerialize::serialize(&auxiliary, &mut frame).unwrap();
            preflight_native_snapshot_v1(frame.as_slice(), frame.len() as u64).unwrap();
            assert!(preflight_native_snapshot_v1(&frame[..frame.len() - 1], frame.len() as u64 - 1).is_err());
            println!(
                "S3 generation={daa} peer={peer} anchor_daa={} root={} claims={} declarations={} frame_bytes={}",
                point.daa_score,
                record.state_root,
                primary.claims.len(),
                auxiliary.len(),
                frame.len()
            );
            let observed = (point.block, record.state_root, frame);
            if let Some(first) = &baseline {
                assert!(first == &observed, "peer {peer} differs from peer 0 at generation {daa}");
            } else {
                baseline = Some(observed);
            }
        }
    }
}
