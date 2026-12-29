//! Child of the existing retained-source native pruned-import fixture.
//! Real TCP flows + production Factory staging/Ctl/Manager. Not full daemon Args startup.
use super::*;
use crate::consensus::factory::{
    Factory,
    retained_source_wire_fixture_v1::{FixtureClockV1, reserve_existing_entry_v1},
};
use crate::pipeline::virtual_processor::tests::{OnetimeTxSelector, new_miner_data};
use kaspa_consensus_core::block::TemplateBuildMode;
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_consensusmanager::{ConsensusManager, ConsensusResetHandler};
use kaspa_core::{core::Core, service::Service, task::tick::TickService};
use kaspa_mining::{
    AttestationMempoolPolicy,
    manager::{MiningManager, MiningManagerProxy},
};
use kaspa_p2p_flows::flow_context::FlowContext;
use kaspa_p2p_lib::{Adaptor, pb};
use kaspa_p2p_mining::rule_engine::MiningRuleEngine;
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

#[derive(Default)]
struct ResetCount(AtomicUsize);
impl ConsensusResetHandler for ResetCount {
    fn handle_consensus_reset(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

struct WireNode {
    factory: Arc<Factory>,
    manager: Arc<ConsensusManager>,
    flow: Arc<FlowContext>,
    tick: Arc<TickService>,
    adaptor: Arc<Adaptor>,
    address: Option<SocketAddr>,
    workers: Vec<std::thread::JoinHandle<()>>,
    reset: Arc<ResetCount>,
    _address_db: Arc<kaspa_database::prelude::DB>,
}
impl WireNode {
    fn start(
        factory: Arc<Factory>,
        cfg: &Config,
        notifications: Arc<ConsensusNotificationRoot>,
        address_db: PathBuf,
        listen: bool,
    ) -> Self {
        let manager = Arc::new(ConsensusManager::new(factory.clone()).unwrap());
        let reset = Arc::new(ResetCount::default());
        manager.register_consensus_reset_handler(reset.clone());
        let workers = manager.clone().start(Arc::new(Core::new()));
        let tick = Arc::new(TickService::new());
        let db = ConnBuilder::default().with_files_limit(20).with_db_path(address_db).build().unwrap();
        let config = Arc::new(cfg.clone());
        let (addresses, _) = kaspa_addressmanager::AddressManager::new(config.clone(), db.clone(), tick.clone());
        let pool = MiningManagerProxy::new(Arc::new(MiningManager::new_with_extended_config(
            config.target_time_per_block(),
            false,
            config.max_block_mass,
            config.ram_scale,
            config.block_template_cache_lifetime,
            Default::default(),
            true,
            config.palw_model_market.is_some(),
            config.palw_activation_pool_fence().is_some(),
            None,
            AttestationMempoolPolicy::disabled(),
            kaspa_mining::mempool::config::palw_h1_carrier_priority_for(&config.params),
        )));
        let hub = kaspa_p2p_lib::Hub::new();
        let rules = Arc::new(MiningRuleEngine::new(
            manager.clone(),
            config.clone(),
            Default::default(),
            tick.clone(),
            hub.clone(),
            Default::default(),
            Arc::new(kaspa_core::chain_participation::ChainParticipationGate::new(true)),
        ));
        let flow =
            Arc::new(FlowContext::new(manager.clone(), addresses, config, pool, tick.clone(), notifications, hub.clone(), rules));
        let (adaptor, address) = if listen {
            let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let address = socket.local_addr().unwrap();
            drop(socket);
            (Adaptor::bidirectional(address.into(), hub, flow.clone(), Default::default()).unwrap(), Some(address))
        } else {
            (Adaptor::client_only(hub, flow.clone(), Default::default()), None)
        };
        Self { factory, manager, flow, tick, adaptor, address, workers, reset, _address_db: db }
    }
    async fn announce(&self, block: Hash64) {
        self.flow
            .hub()
            .broadcast(
                pb::KaspadMessage {
                    payload: Some(pb::kaspad_message::Payload::InvRelayBlock(pb::InvRelayBlockMessage { hash: Some(block.into()) })),
                    ..Default::default()
                },
                None,
            )
            .await;
    }
    async fn stop(self) {
        self.stop_with_drain(Duration::from_secs(10)).await;
    }
    async fn stop_with_drain(self, drain: Duration) {
        let flow_released = Arc::downgrade(&self.flow);
        let manager_released = Arc::downgrade(&self.manager);
        self.tick.shutdown();
        self.adaptor.close().await;
        drop(self.adaptor);
        self.manager.clone().stop();
        for worker in self.workers {
            worker.join().unwrap();
        }
        drop(self.flow);
        drop(self.manager);
        drop(self.factory);
        drop(self._address_db);
        tokio::time::timeout(drain, async {
            while flow_released.strong_count() != 0 || manager_released.strong_count() != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("actual socket/flow/manager owners close before cold reopen");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires completed retained source, explicit new run directory and exclusive source DB closure"]
async fn retained_source_tcp_pruned_ibd_publishes_real_staging_and_relays_one_new_block() {
    retained_source_tcp_pruned_ibd(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires completed retained source, explicit new run directory and exclusive source DB closure"]
async fn rfc37_retained_source_tcp_rows_full_import_new_block_and_cold_reopen() {
    retained_source_tcp_pruned_ibd(true).await;
}

async fn retained_source_tcp_pruned_ibd(rows: bool) {
    let before_rows = kaspa_p2p_flows::ibd::IbdFlow::last_authenticated_row_snapshot_v1();
    let original = required_path("MISAKA_RFC12_PRUNED_SOURCE_DB_V1").canonicalize().expect("completed source required");
    let requested = required_path("MISAKA_RFC12_PRUNED_WIRE_RUN_V1");
    let run = requested.parent().unwrap().canonicalize().unwrap().join(requested.file_name().unwrap());
    assert!(!run.exists() && !run.starts_with(&original));
    let inputs = original.join("source-fixture-input-v1");
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(inputs.join("manifest.json")).expect("complete source manifest")).unwrap();
    validate_inputs(&inputs, &manifest);
    let reader: ReaderInput = borsh::from_slice(&std::fs::read(inputs.join("reader-input")).unwrap()).unwrap();
    let admission: SignedAdmission = borsh::from_slice(&std::fs::read(inputs.join("signed-admission")).unwrap()).unwrap();
    let replacement: SignedReplacement = borsh::from_slice(&std::fs::read(inputs.join("signed-replacement")).unwrap()).unwrap();
    assert_eq!(admission.request, reader.request.id());
    let root = reader.request.intent.manifest.root;
    assert_eq!(root.to_string(), manifest.material_root);
    let consents = [admission.consent, replacement.consent];
    let point: Hash64 = manifest.pruning_point.parse().unwrap();
    let tip: Hash64 = manifest.tip.parse().unwrap();
    let release: Hash64 = manifest.release.parse().unwrap();
    let (mut cfg, bundle, premine, floats) = config();
    cfg.palw_row_stream_ibd = rows;
    if rows {
        assert!(cfg.params.palw_fork_choice_commitment_v1.is_none(), "row fixture must use the adopted flat-header commitment");
    }
    assert_eq!(cfg.params.genesis.hash.to_string(), manifest.genesis);
    assert_eq!(cfg.params.consensus_params_id().to_string(), manifest.consensus_params_id);
    assert_ne!(point, cfg.params.genesis.hash);
    assert_eq!(reader.expected_tip, tip);
    std::fs::create_dir(&run).unwrap();
    let source_root = run.join("source-consensus");
    let target_root = run.join("target-consensus");
    std::fs::create_dir(&source_root).unwrap();
    std::fs::create_dir(&target_root).unwrap();
    let source_management = ConnBuilder::default().with_files_limit(20).with_db_path(run.join("source-management")).build().unwrap();
    let target_management = ConnBuilder::default().with_files_limit(20).with_db_path(run.join("target-management")).build().unwrap();
    let source_path = reserve_existing_entry_v1(source_management.clone(), &source_root, &cfg);
    let target_path = reserve_existing_entry_v1(target_management.clone(), &target_root, &cfg);
    copy_closed_fixture_db(&original, &source_path);
    let seed_db = ConnBuilder::default().with_files_limit(20).with_db_path(target_path).build().unwrap();
    let (seed_tx, _seed_rx) = async_channel::unbounded();
    let seed = t12_genesis_chain_on(TestConsensus::with_db(seed_db.clone(), &cfg, seed_tx), &cfg, &bundle, &premine, &floats);
    assert_eq!(seed.sink(), cfg.params.genesis.hash);
    drop(seed);
    let weak = Arc::downgrade(&seed_db);
    drop(seed_db);
    assert_eq!(weak.strong_count(), 0);
    let (source_tx, _source_rx) = async_channel::unbounded();
    let (target_tx, _target_rx) = async_channel::unbounded();
    let source_notifications = Arc::new(ConsensusNotificationRoot::new(source_tx));
    let target_notifications = Arc::new(ConsensusNotificationRoot::new(target_tx));
    let source_clock = FixtureClockV1::new(reader.simulated_time);
    let target_clock = FixtureClockV1::new(reader.simulated_time);
    let source_factory = Factory::retained_wire_fixture_v1(
        source_management,
        &cfg,
        source_root,
        source_notifications.clone(),
        &premine,
        cfg.params.genesis.hash,
        &manifest.consensus_params_id,
        source_clock.clone(),
    );
    let target_factory = Factory::retained_wire_fixture_v1(
        target_management,
        &cfg,
        target_root.clone(),
        target_notifications.clone(),
        &premine,
        cfg.params.genesis.hash,
        &manifest.consensus_params_id,
        target_clock.clone(),
    );
    {
        let source = source_factory.retained_fixture_active_directory_v1();
        let target = target_factory.retained_fixture_active_directory_v1();
        assert_eq!(source, target, "both independent management stores begin at their own first entry");
    }
    let source = WireNode::start(source_factory.clone(), &cfg, source_notifications, run.join("source-addresses"), true);
    let target = WireNode::start(target_factory.clone(), &cfg, target_notifications, run.join("target-addresses"), false);
    let old_directory = target_factory.retained_fixture_active_directory_v1();
    {
        let active = target_factory.retained_fixture_active_consensus_v1();
        assert_eq!(active.get_sink(), cfg.params.genesis.hash);
        assert!(active.get_header(point).is_err(), "target has not received source headers by direct API");
    }
    {
        let active = source_factory.retained_fixture_active_consensus_v1();
        assert_eq!(active.get_sink(), tip);
        assert_eq!(active.pruning_point(), point);
        assert!(!active.storage.block_transactions_store.has(release).unwrap());
        assert!(!active.storage.palw_state_v2_store.read().has_delta(release).unwrap());
    }
    let address = source.address.unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if target.adaptor.connect_peer(address.to_string()).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("real TCP handshake deadline");
    // Read-only metadata from the same production
    // routing constants used by register/request/decode, not fixture integers.
    let (current, complete_snapshot, prefix_history) = kaspa_p2p_flows::flow_context::palw_pruning_protocol_versions_v1();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !source.flow.hub().has_peers() || !target.flow.hub().has_peers() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both actual handshake hub registrations complete");
    for flow in [&source.flow, &target.flow] {
        let peers = flow.hub().active_peers();
        assert!(!peers.is_empty());
        for peer in peers {
            let negotiated = peer.properties().protocol_version;
            let expected = if rows { 109 } else { current };
            assert_eq!(negotiated, expected, "both nodes must negotiate exactly their explicit local opt-in dialect");
            assert!(negotiated >= complete_snapshot, "snapshot must include native complete material and declarations");
            assert!(
                negotiated >= prefix_history,
                "this fixture retains the current history-capable dialect; it does not test history-page retrieval"
            );
            eprintln!(
                "PRUNED_WIRE_V1 negotiated={negotiated} current={current} required_complete={complete_snapshot} history_capability={prefix_history}"
            );
        }
    }
    source.announce(tip).await;
    // This is one finite transfer, not an operational campaign. Keep the
    // existing retained-source bound; an unavailable source is a hard failure.
    let deadline = Instant::now() + Duration::from_secs(7200);
    let mut last = None;
    loop {
        let active = target_factory.retained_fixture_active_consensus_v1();
        let observed = (
            active.get_sink(),
            active.pruning_point(),
            active.is_pruning_utxoset_stable(),
            target_clock.staging_created(),
            target.reset.0.load(Ordering::Relaxed),
        );
        if last != Some(observed) {
            eprintln!("PRUNED_WIRE_V1 target={observed:?} expected_tip={tip} pp={point} ibd={}", target.flow.is_ibd_running());
            last = Some(observed);
        }
        if observed.0 == tip && observed.1 == point && observed.2 && !target.flow.is_ibd_running() {
            break;
        }
        drop(active); // do not retain an old native DB across production staging cleanup
        assert!(Instant::now() < deadline, "actual P2P headers-proof/pruning import did not complete");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(target_clock.staging_created() > 0, "production Factory::new_staging_consensus must actually run");
    assert_ne!(
        target_factory.retained_fixture_active_directory_v1(),
        old_directory,
        "actual durable management publication, not relay-only catchup"
    );
    assert!(target.reset.0.load(Ordering::Relaxed) > 0, "production manager reset handler invoked");
    let target_active = target_factory.retained_fixture_active_consensus_v1();
    let epoch = target_active.pruning_import_session().unwrap();
    assert!(epoch.epoch > 0 && epoch.active.is_none() && !epoch.utxos_started && !epoch.utxos_imported);
    drop(target_active);
    compare_wire_nodes(&source_factory, &target_factory, &bundle, tip, root, &consents);
    if rows {
        let receipt =
            kaspa_p2p_flows::ibd::IbdFlow::last_authenticated_row_snapshot_v1().expect("codec2 full inventory was actually received");
        assert!(receipt.0 > before_rows.map_or(0, |old| old.0), "negotiation or codec1 fallback alone cannot pass this fixture");
        assert_eq!(receipt.1, point);
        let source = source_factory.retained_fixture_active_consensus_v1();
        let (snapshot_point, state) = source
            .storage
            .palw_state_v2_store
            .read()
            .load_pruning_snapshot_retained_v1(&bundle.state)
            .unwrap()
            .expect("canonical source snapshot remains servable");
        assert_eq!(snapshot_point, point);
        assert_eq!(state.state_root(), receipt.2, "source matches actual row-authenticated root");
        assert!(
            state.kernel_route_state_v1().is_some(),
            "this is the retained native/material source, not an empty genesis codec fixture"
        );
        let Some(kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryRowV2::Terminal(terminal)) =
            state.material_recovery_row_v2(root)
        else {
            panic!("the row generation's native suffix must itself retain the actual material terminal receipt");
        };
        for consent in consents {
            assert!(terminal.covers(root, consent), "both real material generations are in the pruning snapshot");
        }
        let mut count = 0;
        state
            .visit_direct_state_root_collections_v1(|_, _, _, _| {
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(receipt.3, count, "the real peer delivered the entire canonical inventory");
        eprintln!(
            "RFC37_WIRE_V1 codec=2 generation=1 point={point} state_root={} collections={} actual_receive_sequence={}",
            receipt.2, receipt.3, receipt.0
        );
    }

    let now = reader.simulated_time.checked_add(cfg.params.target_time_per_block()).unwrap();
    source_clock.advance(now);
    target_clock.advance(now);
    let active = source_factory.retained_fixture_active_consensus_v1();
    let mut template =
        active.build_block_template(new_miner_data(), Box::new(OnetimeTxSelector::new(vec![])), TemplateBuildMode::Standard).unwrap();
    template.block.header.nonce = reader.nonce.checked_add(1).unwrap();
    template.block.header.finalize();
    let (template, _) = active.heartbeat_adapt_block_template(template).unwrap();
    let block = template.block.to_immutable();
    let next = block.hash();
    let final_clock = now.max(block.header.timestamp);
    source_clock.advance(final_clock);
    target_clock.advance(final_clock);
    assert!(final_clock >= block.header.timestamp, "same explicit validation clock covers the native slot timestamp");
    active.validate_and_insert_block(block).virtual_state_task.await.unwrap();
    drop(active);
    source.announce(next).await;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let active = target_factory.retained_fixture_active_consensus_v1();
        if active.get_sink() == next && active.block_status(next) == BlockStatus::StatusUTXOValid {
            break;
        }
        drop(active);
        assert!(Instant::now() < deadline, "one post-IBD block did not arrive through actual relay");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    compare_wire_nodes(&source_factory, &target_factory, &bundle, next, root, &consents);
    let final_directory = target_factory.retained_fixture_active_directory_v1();
    target.stop().await;
    drop(target_factory);
    // Cold check uses real Factory reopening the management-selected directory,
    // rather than a raw DB path chosen before the actual staging publication.
    let management = ConnBuilder::default()
        .with_files_limit(20)
        .with_db_path(run.join("target-management"))
        .with_create_if_missing(false)
        .build()
        .unwrap();
    let (cold_tx, _cold_rx) = async_channel::unbounded();
    let cold_notifications = Arc::new(ConsensusNotificationRoot::new(cold_tx));
    let cold_factory = Factory::retained_wire_fixture_v1(
        management,
        &cfg,
        target_root,
        cold_notifications,
        &premine,
        cfg.params.genesis.hash,
        &manifest.consensus_params_id,
        FixtureClockV1::new(final_clock),
    );
    let cold_manager = ConsensusManager::new(cold_factory.clone()).unwrap();
    assert_eq!(cold_factory.retained_fixture_active_directory_v1(), final_directory);
    compare_wire_nodes(&source_factory, &cold_factory, &bundle, next, root, &consents);
    drop(cold_manager);
    drop(cold_factory);
    source.stop().await;
    eprintln!(
        "PRUNED_WIRE_V1 actual_tcp_factory_staging_session_snapshot_cold_and_newblock=PASS rows={rows} run={run:?} full_daemon_args_os_crash_campaign=NOT_RUN"
    );
}

fn wire_rows(native: &crate::consensus::Consensus) -> Vec<(TransactionOutpoint, UtxoEntry)> {
    let mut rows = vec![];
    let mut from = None;
    loop {
        let page = native.get_virtual_utxos(from, 4096, from.is_some());
        if page.is_empty() {
            break;
        }
        from = page.last().map(|(out, _)| *out);
        rows.extend(page);
    }
    rows.sort_unstable_by_key(|(out, _)| (out.transaction_id, out.index));
    rows
}
fn compare_wire_nodes(
    left: &Factory,
    right: &Factory,
    bundle: &PalwConsensusParamsV2,
    tip: Hash64,
    root: Hash64,
    consents: &[Hash64; 2],
) {
    let left = left.retained_fixture_active_consensus_v1();
    let right = right.retained_fixture_active_consensus_v1();
    assert_eq!(left.get_sink(), tip);
    assert_eq!(right.get_sink(), tip);
    assert!(right.is_pruning_utxoset_stable());
    let (_, lhs) = left.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    let (_, rhs) = right.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!(lhs.state_root(), rhs.state_root());
    assert_eq!(wire_rows(&left), wire_rows(&right));
    for consent in consents {
        let lhs = left.palw_material_terminal_receipt_finalized_v2(root, *consent).unwrap().expect("source finalized receipt");
        let rhs = right.palw_material_terminal_receipt_finalized_v2(root, *consent).unwrap().expect("wire-imported finalized receipt");
        assert!(rhs.1.covers(root, *consent));
        assert_eq!(lhs, rhs);
    }
}

#[path = "material_typed_pruned_wire_fp_v1.rs"]
pub(in crate::pipeline::virtual_processor::tests) mod actual_fp_v1;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the preserved private Round 16 database"]
#[cfg(feature = "evm")]
async fn round16_archival_to_genesis_node_over_tcp() {
    let scratch = kaspa_database::utils::get_kaspa_tempdir();
    let receiver = scratch.path().join("receiver");
    round16_sync_phase(&receiver, Round16Phase::Prepare).await;
    round16_sync_phase(&receiver, Round16Phase::Resume).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the preserved Round 16 source and a fresh receiver path"]
#[cfg(feature = "evm")]
async fn round16_prepare_closed_receiver() {
    round16_sync_phase(&required_path("MISAKA_ROUND16_RECEIVER"), Round16Phase::Prepare).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a closed receiver from round16_prepare_closed_receiver"]
#[cfg(feature = "evm")]
async fn round16_resume_closed_receiver_to_archival_tip() {
    round16_sync_phase(&required_path("MISAKA_ROUND16_RECEIVER"), Round16Phase::Resume).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a receiver that has finished real Round 16 IBD"]
#[cfg(feature = "evm")]
async fn round16_cold_terminal_receiver_matches_archive() {
    round16_sync_phase(&required_path("MISAKA_ROUND16_RECEIVER"), Round16Phase::VerifyTerminal).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the saved terminal receiver and the Round 16 archival source"]
#[cfg(feature = "evm")]
async fn round16_disconnect_during_archival_history_read() {
    round16_sync_phase(&required_path("MISAKA_ROUND16_RECEIVER"), Round16Phase::Disconnect).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Round16Phase {
    Prepare,
    Resume,
    VerifyTerminal,
    Disconnect,
}

#[cfg(feature = "evm")]
async fn round16_sync_phase(receiver: &Path, phase: Round16Phase) {
    let resume = phase != Round16Phase::Prepare;
    use crate::pipeline::virtual_processor::tests::{
        g14_registration_e2e::private_moe2::arm_private_registration,
        rfc12_zero_dns_matrix::{FENCE, parts_custom},
    };
    use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;

    kaspa_core::log::try_init_logger("info");
    let original = required_path("MISAKA_PRIVATE_GENESIS_SUFFIX_DB");
    let run = kaspa_database::utils::get_kaspa_tempdir();
    let (cfg, _, premine, floats) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
    let PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else { unreachable!() };
    let identity = cfg.params.consensus_params_id().to_string();
    let directories = |role: &str| {
        let root = run.path().join(role);
        std::fs::create_dir(&root).unwrap();
        let management =
            ConnBuilder::default().with_files_limit(20).with_db_path(run.path().join(format!("{role}-management"))).build().unwrap();
        let path = reserve_existing_entry_v1(management.clone(), &root, &cfg);
        let (tx, rx) = async_channel::unbounded();
        (root, management, path, Arc::new(ConsensusNotificationRoot::new(tx)), rx)
    };
    let (src_root, src_management, src_path, src_notifications, _src_rx) = directories("archive");
    copy_closed_fixture_db(&original, &src_path);
    let checkpoint = receiver.join("closed-state.json");
    let prior = if resume {
        Some(serde_json::from_slice::<serde_json::Value>(&std::fs::read(&checkpoint).unwrap()).unwrap())
    } else {
        std::fs::create_dir(receiver).expect("receiver must be a new directory");
        None
    };
    let dst_management = ConnBuilder::default()
        .with_files_limit(20)
        .with_db_path(receiver.join("management"))
        .with_create_if_missing(!resume)
        .build()
        .unwrap();
    let dst_root = receiver.join("consensus");
    if !resume {
        std::fs::create_dir(&dst_root).unwrap();
        let dst_path = reserve_existing_entry_v1(dst_management.clone(), &dst_root, &cfg);
        let seed_db = ConnBuilder::default().with_files_limit(20).with_db_path(dst_path).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let seed = t12_genesis_chain_on(TestConsensus::with_db(seed_db, &cfg, tx), &cfg, &bundle, &premine, &floats);
        assert_eq!(seed.sink(), cfg.params.genesis.hash);
    }
    let (tx, _rx) = async_channel::unbounded();
    let dst_notifications = Arc::new(ConsensusNotificationRoot::new(tx));
    let source_db = ConnBuilder::default().with_files_limit(20).with_db_path(src_path).with_create_if_missing(false).build().unwrap();
    let mut archival = cfg.clone();
    archival.is_archival = true;
    let (tx, _rx) = async_channel::unbounded();
    let mut existing = archival.clone();
    existing.process_genesis = false;
    let src = TestConsensus::with_db(source_db, &existing, tx);
    let tip = src.get_sink();
    let point = src.pruning_point();
    let tip_header = src.get_header(tip).unwrap();
    assert_eq!(tip_header.daa_score, 51258);
    assert_eq!(src.get_header(point).unwrap().daa_score, 13798);
    drop(src);
    let clock = FixtureClockV1::new(tip_header.timestamp);
    let genesis = cfg.params.genesis.hash;
    let src_factory = Factory::retained_wire_fixture_v1(
        src_management,
        &archival,
        src_root,
        src_notifications.clone(),
        &premine,
        genesis,
        &identity,
        FixtureClockV1::new(tip_header.timestamp),
    );
    let mut pruned = cfg.clone();
    pruned.is_archival = false;
    let dst_factory = Factory::retained_wire_fixture_v1(
        dst_management,
        &pruned,
        dst_root.clone(),
        dst_notifications.clone(),
        &premine,
        genesis,
        &identity,
        clock.clone(),
    );
    let source = WireNode::start(src_factory.clone(), &archival, src_notifications, run.path().join("src-addresses"), true);
    let target = WireNode::start(dst_factory.clone(), &pruned, dst_notifications, run.path().join("dst-addresses"), false);
    let initial_dir = dst_factory.retained_fixture_active_directory_v1();
    let address = source.address.unwrap().to_string();
    let connect = async |target: &WireNode| {
        while target.adaptor.connect_peer(address.clone()).await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        while !source.flow.hub().has_peers() || !target.flow.hub().has_peers() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        source.announce(tip).await;
    };
    let root_at_tip = |node: &crate::consensus::Consensus| {
        let (block, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
        assert_eq!(block, node.get_sink());
        state.state_root()
    };
    let state = |active: &crate::consensus::Consensus| {
        serde_json::json!({
            "identity": identity,
            "archiveTip": tip.to_string(),
            "directory": dst_factory.retained_fixture_active_directory_v1(),
            "point": active.pruning_point().to_string(),
            "tip": active.get_sink().to_string(),
            "daa": active.get_header(active.get_sink()).unwrap().daa_score,
            "root": root_at_tip(active).to_string(),
            "utxos": wire_rows(active),
        })
    };
    let check_terminal = |active: &crate::consensus::Consensus| {
        let archive = src_factory.retained_fixture_active_consensus_v1();
        assert_eq!(active.get_sink(), tip);
        assert_eq!(active.pruning_point(), point);
        assert!(active.is_pruning_utxoset_stable());
        assert_eq!(root_at_tip(active), root_at_tip(&archive));
        assert_eq!(wire_rows(active), wire_rows(&archive));
        assert_eq!(dst_factory.retained_fixture_active_directory_v1(), initial_dir);
        assert_eq!(clock.staging_created(), 0);
        eprintln!(
            "Round 16 TCP: matched tip={tip} DAA={} root={} UTXOs={}",
            tip_header.daa_score,
            root_at_tip(active),
            wire_rows(active).len()
        );
    };
    let active = dst_factory.retained_fixture_active_consensus_v1();
    if let Some(prior) = &prior {
        if matches!(phase, Round16Phase::VerifyTerminal | Round16Phase::Disconnect) {
            assert_eq!(prior["directory"], initial_dir);
            assert_eq!(prior["archiveTip"], tip.to_string());
            assert_eq!(prior["identity"], identity);
            check_terminal(&active);
            if phase == Round16Phase::Disconnect {
                tokio::time::timeout(Duration::from_secs(10), connect(&target)).await.expect("connect the terminal receiver");
                target
                    .flow
                    .hub()
                    .broadcast(
                        pb::KaspadMessage {
                            payload: Some(pb::kaspad_message::Payload::RequestPruningPointProof(
                                pb::RequestPruningPointProofMessage::default(),
                            )),
                            ..Default::default()
                        },
                        None,
                    )
                    .await;
                let archive = src_factory.retained_fixture_active_consensus_v1();
                tokio::time::timeout(Duration::from_secs(10), async {
                    while !archive.services.pruning_proof_manager.pruning_history_read_in_progress() {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("archive must start reading history before disconnect");
                drop(archive);
                drop(active);
                let started = Instant::now();
                target.stop().await;
                source.stop_with_drain(Duration::from_secs(90)).await;
                eprintln!(
                    "Round 16 TCP: disconnected during archival history read; all flow and manager owners released in {:?}",
                    started.elapsed()
                );
                return;
            }
            // Observe an idle reopened node for ten seconds with its normal
            // workers running. Include both DB endpoints in capacity sampling.
            tokio::time::sleep(Duration::from_secs(10)).await;
            check_terminal(&active);
            drop(active);
            target.stop().await;
            source.stop().await;
            return;
        }
        assert_eq!(&state(&active), prior);
        assert!(active.is_pruning_utxoset_stable());
        assert_eq!(active.pruning_point(), point);
    } else {
        assert!(active.get_header(point).is_err());
    }
    drop(active);
    let timeout = Duration::from_secs(if resume { 240 } else { 300 });
    let result = tokio::time::timeout(timeout, async {
        connect(&target).await;
        let mut checked_import = false;
        loop {
            let active = dst_factory.retained_fixture_active_consensus_v1();
            if !resume && !checked_import && target.reset.0.load(Ordering::Relaxed) > 0 && active.is_pruning_utxoset_stable() {
                let source = src_factory.retained_fixture_active_consensus_v1();
                assert_ne!(dst_factory.retained_fixture_active_directory_v1(), initial_dir);
                assert_eq!(active.pruning_point(), point);
                assert!(active.is_pruning_utxoset_stable());
                let snapshot = |node: &crate::consensus::Consensus| {
                    let (captured, state) =
                        node.storage.palw_state_v2_store.read().load_pruning_snapshot_retained_v1(&bundle.state).unwrap().unwrap();
                    assert_eq!(captured, point);
                    state.state_root()
                };
                let root = snapshot(&active);
                assert_eq!(root, snapshot(&source));
                let rows = active.get_pruning_point_utxos(point, None, 74, false).unwrap();
                assert_eq!(rows.len(), 73);
                assert_eq!(rows, source.get_pruning_point_utxos(point, None, 74, false).unwrap());
                eprintln!("Round 16 TCP: imported point={point} root={root} UTXOs={}", rows.len());
                checked_import = true;
            }
            let daa = active.get_header(active.get_sink()).unwrap().daa_score;
            if resume && active.get_sink() == tip && !target.flow.is_ibd_running() {
                check_terminal(&active);
                break;
            }
            if checked_import && daa >= 28_000 {
                assert_ne!(active.get_sink(), tip);
                break;
            }
            drop(active);
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await;
    let active = dst_factory.retained_fixture_active_consensus_v1();
    target.stop().await;
    // Seal the actual receiver even after a bounded resume expires. The next
    // invocation checks every saved UTXO and the PALW root before reconnecting.
    if resume || result.is_ok() {
        let saved = state(&active);
        eprintln!(
            "Round 16 TCP: closed receiver DAA={} root={} UTXOs={}",
            saved["daa"],
            saved["root"],
            saved["utxos"].as_array().unwrap().len()
        );
        drop(active);
        drop(dst_factory);
        let pending = checkpoint.with_extension("tmp");
        std::fs::write(&pending, serde_json::to_vec(&saved).unwrap()).unwrap();
        std::fs::rename(pending, checkpoint).unwrap();
    }
    // A disconnected peer may still be finishing a pruning-history read on the archive.
    source.stop_with_drain(Duration::from_secs(90)).await;
    result.expect("bounded Round 16 sync phase did not reach its target");
}

#[test]
#[ignore = "requires the preserved private Round 16 database"]
#[cfg(feature = "evm")]
fn round16_build_validate_pruning_history_with_storage_cap() {
    use crate::pipeline::virtual_processor::tests::{
        g14_registration_e2e::private_moe2::arm_private_registration,
        rfc12_zero_dns_matrix::{FENCE, parts_custom},
    };
    use kaspa_utils::storage_budget::{self, STORAGE_TMP_DIR, StorageBudget, StorageBudgetConfig, StorageCategory};
    const WORKER: &str = "MISAKA_ROUND16_PROOF_SCRATCH_WORKER";
    if let Some(root) = std::env::var_os(WORKER) {
        let root = std::path::PathBuf::from(root);
        let budget = StorageBudget::new(StorageBudgetConfig::for_cap(root.clone(), 30_000_000_000));
        budget.assign_path(root.join(STORAGE_TMP_DIR), StorageCategory::IbdSpill);
        budget.refresh();
        assert!(storage_budget::install_global(budget.clone()).is_ok());
        let db_path = root.join("archive");
        copy_closed_fixture_db(&required_path("MISAKA_PRIVATE_GENESIS_SUFFIX_DB"), &db_path);
        let (mut cfg, _, _, _) = parts_custom(Some(FENCE), false, |params| arm_private_registration(params, true));
        cfg.is_archival = true;
        cfg.process_genesis = false;
        let db = ConnBuilder::default().with_files_limit(20).with_db_path(db_path).with_create_if_missing(false).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let source = TestConsensus::with_db(db, &cfg, tx);
        let point = source.pruning_point();
        assert_eq!(source.get_header(point).unwrap().daa_score, 13798);
        let started = Instant::now();
        let history = source.try_get_pruning_point_proof().unwrap();
        let built = started.elapsed();
        assert_eq!(history[0].last().unwrap().hash, point);
        assert_eq!(history.iter().map(Vec::len).sum::<usize>(), 27826);
        source.validate_pruning_proof_standalone(&history).unwrap();
        let completed = budget.refresh();
        assert_eq!(completed.reserved[StorageCategory::IbdSpill.index()], 0);
        assert_eq!(std::fs::read_dir(root.join(STORAGE_TMP_DIR)).unwrap().count(), 0);
        eprintln!("Round 16: built in {built:?}, validated in {:?}", started.elapsed() - built);
        return;
    }

    let root = kaspa_database::utils::get_kaspa_tempdir();
    let name = format!("{}::round16_build_validate_pruning_history_with_storage_cap", module_path!().split_once("::").unwrap().1);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", &name, "--nocapture"])
        .env(WORKER, root.path())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let scratch = root.path().join(STORAGE_TMP_DIR);
    let mut peak = 0;
    loop {
        peak = peak.max(storage_budget::disk_usage(&scratch));
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > Duration::from_secs(120) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("Round 16 pruning history exceeded the short fixture budget");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(peak > 0);
    eprintln!("Round 16: sampled peak scratch allocation {peak} bytes");
}

fn market_journal_usage(native: &crate::consensus::Consensus) -> serde_json::Value {
    use kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2;
    use kaspa_database::registry::DatabaseStorePrefixes;
    use rocksdb::{Direction, IteratorMode};
    let prefix = DatabaseStorePrefixes::PalwStateV2Deltas.as_ref();
    let store = native.storage.palw_state_v2_store.read();
    let mut rows = 0u64;
    let mut stored_bytes = 0u64;
    let mut court_bytes = 0u64;
    let mut court_by_kind = std::collections::BTreeMap::<&str, u64>::new();
    for record in native.virtual_processor.db.iterator(IteratorMode::From(prefix, Direction::Forward)) {
        let (key, value) = record.unwrap();
        let Some(id) = key.strip_prefix(prefix) else { break };
        let block = Hash64::from_bytes(id.try_into().expect("delta block key"));
        rows += 1;
        stored_bytes += value.len() as u64;
        let (_, delta) = store.delta_of_retained_v1(block).unwrap();
        for entry in &delta.entries {
            let kind = match entry {
                PalwDeltaEntryV2::StagedCourtSeed { .. } => "stagedSeed",
                PalwDeltaEntryV2::StagedCourtMove { .. } => "stagedMove",
                PalwDeltaEntryV2::Court { .. } => "session",
                PalwDeltaEntryV2::CourtCloseGroup { .. } => "closeGroup",
                PalwDeltaEntryV2::CourtCloseChunkArrived { .. } => "closeChunk",
                PalwDeltaEntryV2::ClassCourtWindow { .. } => "classWindow",
                PalwDeltaEntryV2::LegacyDispute { .. } => "dispute",
                _ => continue,
            };
            let bytes = borsh::object_length(entry).unwrap() as u64;
            *court_by_kind.entry(kind).or_default() += bytes;
            if kind == "stagedSeed" {
                court_bytes += bytes;
            }
        }
    }
    // Mixed SST blocks cannot be attributed exactly to individual Court entries.
    // These on-disk key-range estimates exclude unflushed memtables.
    let db = &native.virtual_processor.db;
    let range_estimate = |prefix: DatabaseStorePrefixes| {
        let lower = [prefix as u8];
        let upper = [lower[0].checked_add(1).unwrap()];
        db.get_approximate_sizes(&[rocksdb::Range::new(&lower, &upper)])[0]
    };
    serde_json::json!({
        "deltaRows": rows, "storedDeltaValueBytes": stored_bytes, "stagedCourtDeltaBorshBytes": court_bytes,
        "typedCourtDeltaBorshBytes": court_by_kind,
        "estimatedFlushedBytes": {
            "deltaStore": range_estimate(DatabaseStorePrefixes::PalwStateV2Deltas),
            "currentState": range_estimate(DatabaseStorePrefixes::PalwStateV2Tip),
            "pruningState": range_estimate(DatabaseStorePrefixes::PalwPruningPointState),
        },
        "liveSstBytes": db.property_int_value("rocksdb.live-sst-files-size").unwrap(),
        "pendingCompactionEstimateBytes": db.property_int_value("rocksdb.estimate-pending-compaction-bytes").unwrap(),
        "allMemtablesBytes": db.property_int_value("rocksdb.size-all-mem-tables").unwrap(),
    })
}

#[path = "launch_economy_pruned_wire.rs"]
mod launch_economy;
pub(in crate::pipeline::virtual_processor::tests) use launch_economy::compare_launch_transition;

/// Synchronize physical samples with the operation under measurement. The
/// scratch wrapper owns the rendezvous, direct libtest runs skip it.
fn storage_boundary(name: &str) {
    let Some(root) = std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE") else { return };
    let root = std::path::PathBuf::from(root);
    let pending = root.join(format!("{name}.ready"));
    std::fs::File::create_new(&pending).unwrap();
    let started = Instant::now();
    while !root.join(format!("{name}.sampled")).is_file() {
        assert!(started.elapsed() < Duration::from_secs(15), "media sampler missed {name}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn measure_retention_expiry(
    target: &WireNode, root: &std::path::Path, required: Hash64, displaced: Hash64, cfg: &Config,
) {
    use std::io::Write;
    let dir = root.join("palw-retention");
    std::fs::create_dir(&dir).unwrap();
    let horizon = Duration::from_secs(2);
    let old = std::time::SystemTime::now() - 2 * horizon;
    // Allocation probes only. Authentic claim roots and their original
    // retention deadlines are compared independently against the archival node.
    let payload = vec![0x5au8; 1 << 20];
    let orphan = Hash64::from_u64_word(0x65787069726564);
    for claim in [required, displaced, orphan] {
        let mut file = std::fs::File::create_new(dir.join(format!("{claim}.material"))).unwrap();
        file.write_all(&payload).unwrap();
        file.set_modified(old).unwrap();
        file.sync_all().unwrap();
    }
    let native = target.factory.retained_fixture_active_consensus_v1();
    assert_eq!(native.palw_material_retention_owed_v1(required), Ok(true));
    assert_eq!(native.palw_material_retention_owed_v1(displaced), Ok(false));
    assert_eq!(native.palw_material_gc_pinned_v1(displaced), Ok(true));
    assert_eq!(native.palw_material_gc_pinned_v1(orphan), Ok(false));
    for recheck in [false, true] {
        let (held, point, basis) = native.palw_material_gc_observed_v1(displaced, recheck).unwrap();
        assert!(held && matches!(basis, "reversible" | "reversible_window"));
        assert_eq!(point, Some((native.get_sink(), native.get_virtual_daa_score())));
    }
    let janitor = kaspad_lib::palw_retention::PalwRetentionJanitor::new(
        target.manager.clone(), dir.clone(), horizon, cfg.params.palw_rcore_plus_fence(),
    );
    storage_boundary("gc-start");
    let reclaimed = janitor.reclaim_for_budget(kaspa_utils::storage_budget::ReclaimMode::Obsolete);
    storage_boundary("gc-end");
    assert!(reclaimed > 0);
    assert!(!dir.join(format!("{orphan}.material")).try_exists().unwrap());
    assert_eq!(std::fs::read(dir.join(format!("{displaced}.material"))).unwrap(), payload);
    assert_eq!(std::fs::read(dir.join(format!("{required}.material"))).unwrap(), payload);
    assert_eq!(janitor.reclaim_for_budget(kaspa_utils::storage_budget::ReclaimMode::Obsolete), 0);
    eprintln!("market retention required={required} reorg_pinned={displaced} expired_orphan={orphan} allocation_removed={reclaimed}");
}

/// Start the receiving Factory with only its genesis allocation. Publish the
/// source tip over TCP and read both databases independently after convergence.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn registered_market_pruned_node_catches_up_over_tcp() {
    use crate::pipeline::virtual_processor::tests::g14_registration_e2e::private_moe2::{market_wire_config, market_wire_source};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    // Opt in only in a dedicated libtest process; the node budget is process-wide.
    let capped = std::env::var_os("MISAKA_PRIVATE_MARKET_STORAGE_CAP").is_some();
    if capped {
        use kaspa_utils::storage_budget::{self, StorageBudget, StorageBudgetConfig};
        assert!(std::env::args().any(|arg| arg.contains("registered_market_pruned_node_catches_up_over_tcp")));
        let budget = StorageBudget::new(StorageBudgetConfig::for_cap(dir.path().to_owned(), 30_000_000_000));
        assert!(budget.refresh().usage_known);
        assert!(storage_budget::install_global(budget).is_ok());
    }
    let setup = |role: &str, cfg: &Config| {
        let root = dir.path().join(role);
        std::fs::create_dir(&root).unwrap();
        let management =
            ConnBuilder::default().with_files_limit(20).with_db_path(dir.path().join(format!("{role}-management"))).build().unwrap();
        let db = reserve_existing_entry_v1(management.clone(), &root, cfg);
        (management, root, db)
    };
    let parts = market_wire_config();
    let (source_management, source_root, source_path) = setup("archive", &parts.0);
    let (mut cfg, bundle, premine, floats, [class, branch_class], [claim, branch_claim], branches) = market_wire_source(&source_path, parts).await;
    let genesis = cfg.params.genesis.hash;
    let (source_tx, _source_rx) = async_channel::unbounded();
    let (target_tx, _target_rx) = async_channel::unbounded();
    let source_notifications = Arc::new(ConsensusNotificationRoot::new(source_tx));
    let target_notifications = Arc::new(ConsensusNotificationRoot::new(target_tx));
    let params = cfg.params.consensus_params_id().to_string();
    let (tip, point, timestamp) = {
        let db = ConnBuilder::default().with_files_limit(20).with_db_path(source_path).with_create_if_missing(false).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let mut cold = cfg.clone();
        cold.process_genesis = false;
        let archive = TestConsensus::with_db(db, &cold, tx);
        let tip = archive.get_sink();
        (tip, archive.pruning_point(), archive.get_header(tip).unwrap().timestamp)
    };
    let source_clock = FixtureClockV1::new(timestamp);
    let source_factory = Factory::retained_wire_fixture_v1(
        source_management,
        &cfg,
        source_root,
        source_notifications.clone(),
        &premine,
        genesis,
        &params,
        source_clock.clone(),
    );
    let source = WireNode::start(source_factory.clone(), &cfg, source_notifications, dir.path().join("src-addresses"), true);
    cfg.is_archival = false;
    let (target_management, target_root, target_path) = setup("pruned", &cfg);
    {
        let db = ConnBuilder::default().with_files_limit(20).with_db_path(target_path).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let seed = t12_genesis_chain_on(TestConsensus::with_db(db, &cfg, tx), &cfg, &bundle, &premine, &floats);
        assert_eq!(seed.sink(), genesis);
        assert!(seed.ctx.consensus.get_header(point).is_err());
    }
    let clock = FixtureClockV1::new(timestamp);
    let target_factory = Factory::retained_wire_fixture_v1(
        target_management,
        &cfg,
        target_root.clone(),
        target_notifications.clone(),
        &premine,
        genesis,
        &params,
        clock.clone(),
    );
    let target = WireNode::start(target_factory.clone(), &cfg, target_notifications, dir.path().join("dst-addresses"), false);
    storage_boundary("ibd-start");
    let address = source.address.unwrap().to_string();
    tokio::time::timeout(Duration::from_secs(60), async {
        while target.adaptor.connect_peer(address.clone()).await.is_err() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        while !source.flow.hub().has_peers() || !target.flow.hub().has_peers() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        source.announce(tip).await;
        loop {
            let active = target_factory.retained_fixture_active_consensus_v1();
            if active.get_sink() == tip
                && active.pruning_point() == point
                && active.is_pruning_utxoset_stable()
                && !target.flow.is_ibd_running()
            {
                break;
            }
            assert!(target.flow.hub().has_peers(), "peer disconnected during market IBD at {}", active.get_sink());
            drop(active);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("fresh node must reach the advertised tip over TCP");
    assert!(clock.staging_created() > 0 && target.reset.0.load(Ordering::Relaxed) > 0, "the receiver must adopt a staging consensus");
    storage_boundary("ibd-end");
    let compare = |peer: &Factory, tip, point, branch_claim_selected: bool| {
        let a = source_factory.retained_fixture_active_consensus_v1();
        let b = peer.retained_fixture_active_consensus_v1();
        let (sa, left) = a.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
        let (sb, right) = b.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
        assert_eq!((sa, sb), (tip, tip));
        assert!(left.model_market(&class).is_some() && left.tir_class_v1(&class).is_some());
        let archived = a.pruning_point_palw_state_shared_v1(point).expect("archival snapshot");
        let imported = b.pruning_point_palw_state_shared_v1(point).expect("pruned snapshot");
        assert!(archived.model_markets.contains_key(&class) && archived.tir_classes.contains_key(&class));
        let active_claim = left.claim(&claim).expect("pending claim on the selected chain");
        assert!(!active_claim.phase.is_terminal());
        assert!(active_claim.reserved > 0 && active_claim.escrowed_reward > 0);
        assert!(a.get_header(point).unwrap().blue_score < active_claim.accepted_blue_score);
        assert!(!imported.claims.contains_key(&claim));
        assert_eq!(Some(active_claim), right.claim(&claim));
        for (node, state) in [(&a, &left), (&b, &right)] {
            use kaspa_consensus_core::{
                palw_attempt_v2::{PalwAttemptEnvelopeV2, attempt_id_v2},
                palw_security_certification_v1::{checked_pruning_progress_ceiling_v1, palw_claim_certification_status_v1},
            };
            // A cold GC reader can defer. It must never authorize deletion of this claim.
            assert_ne!(node.palw_material_retention_owed_v1(claim), Ok(false));
            let (_, detail) = node.palw_claim_detail_v1(claim).unwrap().unwrap();
            assert!(detail.is_some());
            assert_eq!(node.palw_material_retention_owed_v1(claim), Ok(true));
            assert_eq!(state.claim(&branch_claim).is_some(), branch_claim_selected);
            assert_eq!(node.palw_material_retention_owed_v1(branch_claim).unwrap(), branch_claim_selected);
            let row = state.claim(&claim).unwrap();
            assert_eq!(palw_claim_certification_status_v1(state, &bundle.state, &claim, row), "pending");
            assert_eq!(checked_pruning_progress_ceiling_v1(state, &bundle.state), Ok(Some(row.accepted_blue_score - 1)));
            // Exercise the selected-state model-control reader after IBD, detach, reattach and reopen.
            let base = bundle.state.base_class_id();
            let genesis_artifact = state.class(&base).unwrap().artifact_root;
            assert_eq!(node.palw_non_genesis_control_target_v1(tip, base, genesis_artifact), Ok(false));
            assert_eq!(node.palw_non_genesis_control_target_v1(tip, class, state.class(&class).unwrap().artifact_root), Ok(true));
            if branch_claim_selected {
                let artifact = state.class(&branch_class).unwrap().artifact_root;
                assert_eq!(node.palw_non_genesis_control_target_v1(tip, branch_class, artifact), Ok(true));
            } else {
                assert!(state.class(&branch_class).is_none());
                assert_eq!(
                    node.palw_non_genesis_control_target_v1(tip, branch_class, genesis_artifact).unwrap_err(),
                    "model-control class missing from selected state"
                );
            }
            let block = node.get_block(row.accepted_block).expect("retained attempt block body");
            assert!(!block.transactions.is_empty());
            let signed = PalwAttemptEnvelopeV2::decode_wire(&block.header.palw_commitment).unwrap();
            assert_eq!(attempt_id_v2(&signed.attempt), claim);
            assert_eq!((signed.attempt.trace_root, signed.attempt.execution_root), (row.trace_root, row.execution_root));
        }
        eprintln!(
            "pending claim={claim} escrow={} reserved={} phase={:?}",
            active_claim.escrowed_reward, active_claim.reserved, active_claim.phase
        );
        assert!(**archived == **imported, "pruning boundary carriage differs");
        assert_eq!(a.palw_tir_class_record_v1(class), b.palw_tir_class_record_v1(class));
        assert!(left == right, "archival and pruned primary rows or derived indices diverged");
        let rows = wire_rows(&a);
        assert!(!rows.is_empty());
        assert_eq!(rows, wire_rows(&b));
        if std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").is_some() {
            use sha3::{Digest, Sha3_512};
            let encoded = borsh::to_vec(&rows).unwrap();
            let digest = Hash64::from_bytes(Sha3_512::digest(&encoded).into());
            eprintln!("market comparison {}", serde_json::json!({
                "tip": tip, "pruningPoint": point, "stateRoot": left.state_root(), "utxoRows": rows.len(),
                "allUtxoRowsSha3_512": digest, "retainedClaim": claim, "acceptedBlock": active_claim.accepted_block,
                "traceRetentionDaa": active_claim.trace_retention_daa, "traceRoot": active_claim.trace_root,
                "executionRoot": active_claim.execution_root, "branchClaimSelected": branch_claim_selected,
                "archiveJournal": market_journal_usage(&a), "prunedJournal": market_journal_usage(&b),
            }));
        }
        eprintln!(
            "market TCP tip={tip} daa={} point={point} pp_daa={} root={} utxos={} staging={}",
            a.get_header(tip).unwrap().daa_score,
            a.get_header(point).unwrap().daa_score,
            left.state_root(),
            rows.len(),
            clock.staging_created()
        );
        if capped {
            use kaspa_utils::storage_budget::{StorageBudget, StorageBudgetConfig, global};
            let budget = global().unwrap();
            let combined = budget.refresh();
            assert!(combined.usage_known && !combined.paused && combined.charge_total <= combined.cap_bytes);
            for role in ["archive", "pruned"] {
                let consensus = StorageBudget::new(StorageBudgetConfig::for_cap(dir.path().join(role), combined.cap_bytes));
                let measured = consensus.snapshot();
                let allocated = measured.scanned.iter().sum::<u64>();
                assert!(measured.usage_known && allocated > 0);
                eprintln!("market budget role={role} tip={tip} consensus_allocated={allocated} combined_charge={}", combined.charge_total);
            }
        }
        left.state_root()
    };
    if capped {
        for (role, factory) in [("archive", &source_factory), ("pruned", &target_factory)] {
            let db = dir.path().join(role).join(factory.retained_fixture_active_directory_v1());
            let (_, options) = std::fs::read_dir(db)
                .unwrap()
                .map(|entry| entry.unwrap())
                .filter_map(|entry| {
                    let sequence = entry.file_name().to_str()?.strip_prefix("OPTIONS-")?.parse::<u64>().ok()?;
                    Some((sequence, entry.path()))
                })
                .max_by_key(|(sequence, _)| *sequence)
                .expect("persisted RocksDB options");
            let settings = std::fs::read_to_string(options).unwrap();
            assert!(settings.lines().any(|line| line.trim() == "wal_compression=kZSTD"), "{role} WAL configuration");
        }
    }
    compare(&target_factory, tip, point, false);
    let (_, prefix_state) = target_factory
        .retained_fixture_active_consensus_v1()
        .storage
        .palw_state_v2_store
        .read()
        .load_tip(&bundle.state)
        .unwrap()
        .unwrap();
    assert!(prefix_state.class(&branch_class).is_none());
    let mut registrant = None;
    let mut end = tip;
    let mut end_point = point;
    let mut now = timestamp;
    for (phase, branch) in branches.into_iter().enumerate() {
        let previous = end;
        end = branch.blocks.last().unwrap().hash();
        let archive = source_factory.retained_fixture_active_consensus_v1();
        for block in branch.blocks {
            now = now.max(block.header.timestamp);
            source_clock.advance(now);
            clock.advance(now);
            archive.validate_and_insert_block(block).virtual_state_task.await.unwrap();
        }
        assert_eq!(archive.get_sink(), end);
        source.announce(end).await;
        let path = tokio::time::timeout(Duration::from_secs(15), async {
            use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
            loop {
                let peer = target_factory.retained_fixture_active_consensus_v1();
                end_point = archive.pruning_point();
                if peer.get_sink() == end
                    && peer.pruning_point() == end_point
                    && peer.is_pruning_utxoset_stable()
                    && peer.pruning_point_palw_state_shared_v1(end_point).is_some()
                    && archive.pruning_point_palw_state_shared_v1(end_point).is_some()
                {
                    match peer.get_virtual_chain_from_block(previous, None) {
                        Ok(path) if peer.get_sink() == end && peer.pruning_point() == end_point
                            && archive.pruning_point() == end_point => break path,
                        Ok(_) | Err(ConsensusError::History(
                            H::GenerationChanged | H::Unavailable | H::Continue | H::Storage | H::Memory | H::Source, _,
                        )) => {}
                        Err(err) => panic!("market chain delta from {previous}: {err}"),
                    }
                }
                assert!(target.flow.hub().has_peers());
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            let peer = target_factory.retained_fixture_active_consensus_v1();
            panic!(
                "Pruned branch selection timed out: wanted {end}, selected {}, has body {}, IBD {}",
                peer.get_sink(),
                peer.get_block(end).is_ok(),
                target.flow.is_ibd_running()
            );
        });
        let peer = target_factory.retained_fixture_active_consensus_v1();
        let (_, state) = peer.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
        assert_eq!(state.model_market(&branch_class).is_some(), phase != 1);
        assert_eq!(peer.palw_tir_class_record_v1(branch_class).is_some(), phase != 1);
        if phase == 0 {
            registrant = state.class(&branch_class).unwrap().registrant_bond;
        }
        let bond = registrant.expect("accepted registration names its bonded signer");
        let debit = if phase == 1 { 0 } else { kaspa_consensus_core::palw_state_v2::PALW_CLASS_REGISTRATION_BURN_SOMPI_V1 };
        assert_eq!(state.bond(&bond).unwrap().collateral, prefix_state.bond(&bond).unwrap().collateral - debit);
        assert!(path.added.contains(&end));
        if phase == 0 {
            assert!(path.removed.is_empty());
        } else {
            assert!(path.removed.contains(&previous));
        }
        eprintln!("market branch {phase}: removed={} added={} change={}", path.removed.len(), path.added.len(), branch.change);
        assert!(peer.get_virtual_utxo_entry(branch.change).is_some());
        assert!(peer.get_virtual_utxo_entry(branch.displaced).is_none());
        assert_eq!(compare(&target_factory, end, end_point, phase != 1), branch.root);
        if phase == 1 && std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").is_some() {
            measure_retention_expiry(&target, &target_root, claim, branch_claim, &cfg);
        }
    }
    if std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").is_some() {
        storage_boundary("compaction-start");
        let native = target_factory.retained_fixture_active_consensus_v1();
        native.virtual_processor.db.flush().unwrap();
        native.virtual_processor.db.compact_range::<&[u8], &[u8]>(None, None);
        storage_boundary("compaction-end");
    }
    let directory = target_factory.retained_fixture_active_directory_v1();
    target.stop().await;
    drop(target_factory);
    let management = ConnBuilder::default()
        .with_files_limit(20)
        .with_db_path(dir.path().join("pruned-management"))
        .with_create_if_missing(false)
        .build()
        .unwrap();
    let (tx, _rx) = async_channel::unbounded();
    let material_file = target_root.join("palw-retention").join(format!("{branch_claim}.material"));
    let cold = Factory::retained_wire_fixture_v1(
        management,
        &cfg,
        target_root,
        Arc::new(ConsensusNotificationRoot::new(tx)),
        &premine,
        genesis,
        &params,
        FixtureClockV1::new(now),
    );
    let manager = Arc::new(ConsensusManager::new(cold.clone()).unwrap());
    assert_eq!(cold.retained_fixture_active_directory_v1(), directory);
    // Reopening the DB alone must not authorize GC before pruning recovery.
    assert!(cold.retained_fixture_active_consensus_v1().palw_material_retention_owed_v1(claim).is_err());
    let workers = manager.clone().start(Arc::new(Core::new()));
    // Service::start only waits for worker entry. A guarded session waits for
    // finish_startup, after interrupted pruning and processor startup.
    let instance = manager.consensus();
    let ready = tokio::time::timeout(Duration::from_secs(60), instance.session()).await.expect("cold consensus startup");
    drop(ready);
    drop(instance);
    compare(&cold, end, end_point, true);
    if std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").is_some() {
        assert_eq!(std::fs::read(material_file).unwrap(), vec![0x5a; 1 << 20]);
        assert_eq!(cold.retained_fixture_active_consensus_v1().palw_material_gc_pinned_v1(branch_claim), Ok(true));
    }
    manager.clone().stop();
    for worker in workers {
        worker.join().unwrap();
    }
    drop(manager);
    drop(cold);
    source.stop().await;
}

async fn qf1_heartbeat_suffix(
    node: &crate::consensus::Consensus, clock: &FixtureClockV1, step: u64, nonce: u64,
) -> Vec<kaspa_consensus_core::block::Block> {
    launch_heartbeat_blocks(node, clock, step, nonce, 2, None).await
}

async fn launch_heartbeat_blocks(
    node: &crate::consensus::Consensus, clock: &FixtureClockV1, step: u64, nonce: u64, count: u64,
    pow: Option<(&str, u32)>,
) -> Vec<kaspa_consensus_core::block::Block> {
    launch_heartbeat_with_carriers(node, clock, step, nonce, count, pow, &[]).await
}

async fn launch_heartbeat_with_carriers(
    node: &crate::consensus::Consensus, clock: &FixtureClockV1, step: u64, nonce: u64, count: u64,
    pow: Option<(&str, u32)>, first: &[kaspa_consensus_core::tx::Transaction],
) -> Vec<kaspa_consensus_core::block::Block> {
    let mut suffix = Vec::new();
    for offset in 0..count {
        let parent = node.get_sink();
        clock.advance(node.get_header(parent).unwrap().timestamp + step);
        // Pruning publishes its snapshot after virtual acceptance. The template
        // reader may temporarily decline while that writer owns its generation.
        let mut template = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match node.build_block_template(new_miner_data(), Box::new(OnetimeTxSelector::new(if offset == 0 { first.to_vec() } else { vec![] })), TemplateBuildMode::Standard) {
                    Ok(template) => break template,
                    Err(kaspa_consensus_core::errors::block::RuleError::LocalNativeStateContextUnavailable(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    )) => tokio::time::sleep(Duration::from_millis(20)).await,
                    Err(why) => panic!("QF1 fork {nonce:x} template {offset}: {why}"),
                }
            }
        }).await.unwrap_or_else(|_| panic!("QF1 fork {nonce:x} template {offset} history unavailable at {parent}"));
        template.block.header.nonce = nonce + offset;
        template.block.header.finalize();
        let (mut template, _) = node.heartbeat_adapt_block_template(template).unwrap();
        if let Some((network, work)) = pow {
            let header = template.block.header.clone();
            let network = network.to_owned();
            template.block.header.nonce = tokio::task::spawn_blocking(move || {
                let state = kaspa_pow::StateLayer0::with_heartbeat_work(&header, network.as_bytes(), work);
                (header.nonce..=u64::MAX).find(|&n| state.check_pow_layer0(n).expect("configured heartbeat algorithm").0)
                    .expect("nonce space exhausted")
            }).await.unwrap();
            template.block.header.finalize();
        }
        let block = template.block.to_immutable();
        clock.advance(block.header.timestamp);
        node.validate_and_insert_block(block.clone()).virtual_state_task.await.unwrap();
        assert_eq!(node.get_sink(), block.hash());
        suffix.push(block);
    }
    suffix
}

/// Open one side of the cross-process holder fixture at the selected checkpoint.
fn holder_wire_peer(prefix: &TestConsensus, cfg: &Config, root: &std::path::Path, listen: bool) -> WireNode {
    let management = ConnBuilder::default().with_files_limit(20).with_db_path(root.join("management")).build().unwrap();
    prefix.checkpoint_database(&reserve_existing_entry_v1(management.clone(), &root.to_owned(), cfg));
    let (_, _, premine, _) = crate::pipeline::virtual_processor::tests::t12_round_lane_e2e::t12_with_harness_cards_and_evm(true);
    let (tx, _rx) = async_channel::unbounded();
    let notifications = Arc::new(ConsensusNotificationRoot::new(tx));
    let time = prefix.get_header(prefix.get_sink()).unwrap().timestamp + cfg.params.target_time_per_block();
    let factory = Factory::retained_wire_fixture_v1(management, cfg, root.to_owned(), notifications.clone(),
        &premine, cfg.params.genesis.hash, &cfg.params.consensus_params_id().to_string(), FixtureClockV1::new(time));
    WireNode::start(factory, cfg, notifications, root.join("addresses"), listen)
}

/// Run the daemon holder loop until its peer has mined the complete exchange.
pub(in crate::pipeline::virtual_processor::tests) async fn send_holder_pair(
    prefix: &TestConsensus,
    cfg: &Config,
    address: SocketAddr,
    holder_dir: &std::path::Path,
) {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let node = holder_wire_peer(prefix, cfg, dir.path(), false);
    let session = node.manager.consensus().unguarded_session();
    let tip = prefix.get_sink();
    node.adaptor.connect_peer_with_retries(address.to_string(), 10, Duration::from_millis(20)).await.unwrap();
    let service = kaspad_lib::private_integration::private_holder_service(
        holder_dir,
        node.manager.clone(),
        Arc::new(cfg.clone()),
        node.flow.clone(),
    )
    .unwrap();
    let worker = tokio::spawn(service.clone().start());
    let count: usize = std::env::var("MISAKA_PRIVATE_QF1_DELIVERY_BLOCKS").unwrap().parse().unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let observed = session.with_consensus_api_v1(|api| {
                let mut head = api.get_sink();
                for _ in 0..count {
                    if head == tip {
                        return false;
                    }
                    assert_eq!(api.get_block(head).unwrap().transactions.len(), 3);
                    head = api.get_ghostdag_data(head).unwrap().selected_parent;
                }
                assert_eq!(head, tip);
                true
            });
            if observed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("holder must select the receiving peer's blocks");
    service.signal_exit();
    worker.await.unwrap().unwrap();
    drop(session);
    node.stop().await;
}

/// Mine only P2P-delivered pairs, with every assigned holder connected before the first block.
pub(in crate::pipeline::virtual_processor::tests) async fn receive_holder_pair<const N: usize>(
    prefix: &TestConsensus,
    cfg: &Config,
    launch: impl FnOnce(SocketAddr) -> [std::process::Child; N],
) -> [kaspa_consensus_core::block::MutableBlock; N] {
    use kaspa_mining::model::tx_query::TransactionQuery;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let node = holder_wire_peer(prefix, cfg, dir.path(), true);
    let session = node.manager.consensus().unguarded_session();
    let pool = node.flow.mining_manager();
    let mut children = launch(node.address.unwrap());
    eprintln!("QF1 resident holders {:?}", children.each_ref().map(|c| c.id()));
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let mut blocks = Vec::new();
        for _ in 0..N {
            loop {
                for child in &mut children {
                    if let Some(status) = child.try_wait().unwrap() {
                        panic!("holder exited before peer admission: {status}")
                    }
                }
                let (pending, _) = pool.clone().get_all_transactions(TransactionQuery::TransactionsOnly).await;
                if pending.len() == 2 && node.flow.hub().peers_query(false) == N {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let template = pool.clone().get_block_template(&session, new_miner_data()).await.unwrap();
            let api = node.factory.retained_fixture_active_consensus_v1();
            let (template, _) = api.heartbeat_adapt_block_template(template).unwrap();
            let block = template.block;
            assert_eq!(block.transactions.len(), 3);
            let hash = block.header.hash;
            api.validate_and_insert_block(block.clone().to_immutable()).virtual_state_task.await.unwrap();
            assert_eq!(api.get_sink(), hash);
            assert_eq!(api.block_status(hash), BlockStatus::StatusUTXOValid);
            pool.clone()
                .handle_new_block_transactions(&session, block.header.daa_score, block.transactions.clone().into())
                .await
                .unwrap();
            node.announce(hash).await;
            blocks.push(block);
        }
        for child in &mut children {
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        blocks.try_into().ok().unwrap()
    })
    .await;
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(session);
    node.stop().await;
    result.expect("cross-process holder delivery timed out")
}

/// Relay a funded material pair before either carrier has entered a block.
/// Each peer opens its own checkpoint, pool, consensus manager and TCP adaptor.
pub(in crate::pipeline::virtual_processor::tests) async fn relay_material_pair(
    prefix: &TestConsensus,
    cfg: &Config,
    pair: &[kaspa_consensus_core::tx::Transaction],
    original: Hash64,
    seat: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    request: Option<(misaka_palw_remote::tb1_exposure::exec_input::material_request::EndOpening, u8)>,
    received: Option<kaspa_consensus_core::block::MutableBlock>,
) -> kaspa_consensus_core::block::MutableBlock {
    use kaspa_mining::model::tx_query::TransactionQuery;
    let actor = kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&seat.verification_key);
    assert_eq!(pair.len(), 2);
    let tip = prefix.get_sink();
    let timestamp = prefix.get_header(tip).unwrap().timestamp;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        unreachable!()
    };
    let (_, _, premine, floats) = crate::pipeline::virtual_processor::tests::t12_round_lane_e2e::t12_with_harness_cards_and_evm(true);
    let clock = FixtureClockV1::new(timestamp);
    let answering = prefix.palw_qf1_pending_material_case(tip, original, actor).unwrap().is_some();
    assert_eq!(request.is_none(), answering);
    let measure = |role: &str, phase: &str, factory: &Factory| {
        if std::env::var_os("MISAKA_PRIVATE_QF1_STORAGE_CAP").is_none() { return None; }
        use kaspa_utils::storage_budget::{StorageBudget, StorageBudgetConfig, StorageCategory};
        let path = dir.path().join(role);
        let cap = 30_000_000_000;
        let budget = StorageBudget::new(StorageBudgetConfig::for_cap(path.clone(), cap));
        for db in ["management".to_owned(), "addresses".to_owned(), factory.retained_fixture_active_directory_v1()] {
            budget.assign_path(path.join(db), StorageCategory::ActiveDb);
        }
        let snapshot = budget.refresh();
        let allocated = snapshot.scanned.iter().sum::<u64>();
        let active = snapshot.scanned[StorageCategory::ActiveDb.index()];
        let wal = snapshot.scanned[StorageCategory::WalMaintenance.index()];
        let free = snapshot.physical_free.expect("physical volume probe");
        assert!(snapshot.usage_known && active > 0 && allocated <= cap && !snapshot.paused);
        assert!(free >= 12 * 1024_u64.pow(3), "physical free space below fixture floor");
        if phase != "sampling" {
            eprintln!("QF1 storage answer={answering} role={role} phase={phase} allocated={allocated} active={active} wal_and_logs={wal} free={free}");
        }
        Some(allocated)
    };
    let open = |root: PathBuf, management, listen, cfg: &Config| {
        let (tx, rx) = async_channel::unbounded();
        let notifications = Arc::new(ConsensusNotificationRoot::new(tx));
        let factory = Factory::retained_wire_fixture_v1(
            management,
            cfg,
            root.clone(),
            notifications.clone(),
            &premine,
            cfg.params.genesis.hash,
            &cfg.params.consensus_params_id().to_string(),
            clock.clone(),
        );
        (WireNode::start(factory, cfg, notifications, root.join("addresses"), listen), rx)
    };
    let start = |role: &str, listen, cfg: &Config, fresh: bool| {
        let root = dir.path().join(role);
        std::fs::create_dir(&root).unwrap();
        let management = ConnBuilder::default().with_files_limit(20).with_db_path(root.join("management")).build().unwrap();
        let path = reserve_existing_entry_v1(management.clone(), &root, cfg);
        if fresh {
            let db = ConnBuilder::default().with_files_limit(20).with_db_path(path).build().unwrap();
            let (tx, _rx) = async_channel::unbounded();
            let seed = t12_genesis_chain_on(TestConsensus::with_db(db, cfg, tx), cfg, bundle, &premine, &floats);
            assert_eq!(seed.sink(), cfg.params.genesis.hash);
            assert!(seed.ctx.consensus.get_header(tip).is_err());
        } else {
            prefix.checkpoint_database(&path);
        }
        open(root, management, listen, cfg)
    };
    assert!(cfg.is_archival);
    let (source, _payer_notifications) = start("payer", true, cfg, false);
    let mut pruned = cfg.clone();
    pruned.is_archival = false;
    let (target, _recipient_notifications) = start("recipient", false, &pruned, false);
    let session = source.manager.consensus().unguarded_session();
    let remote = target.manager.consensus().unguarded_session();
    assert!(target.flow.is_nearly_synced(&remote).await, "relay fixture needs a current sink");
    target.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(20)).await.unwrap();
    let recipient = target.factory.retained_fixture_active_consensus_v1();
    let payer = source.factory.retained_fixture_active_consensus_v1();
    let block = if let Some(block) = received {
        assert!(pair.iter().all(|tx| block.transactions[1..].contains(tx)));
        block
    } else {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !source.flow.hub().has_peers() || !target.flow.hub().has_peers() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let epoch = session.with_consensus_api_v1(|api| api.pruning_import_status().unwrap().0.epoch);
            let carriers = || std::array::from_fn(|i| pair[i].clone());
            let version = session.with_consensus_api_v1(|api| api.palw_producer_read_generation_v1().unwrap());
            let error = source.flow.submit_qf1_material_pair_in_view(
                &session, tip, epoch, Some(version.wrapping_sub(1)), carriers(),
            ).await.unwrap_err();
            assert!(error.to_string().contains("PANEL material publication changed"), "{error}");
            for (stale_tip, stale_epoch, reason) in [
                (tip, epoch + 1, "PANEL material import epoch changed"),
                (cfg.params.genesis.hash, epoch, "PANEL material selected parent changed"),
            ] {
                let error = source.flow.submit_qf1_material_pair(&session, stale_tip, stale_epoch, carriers()).await.unwrap_err();
                assert!(error.to_string().contains(reason), "{error}");
                for tx in pair {
                    assert!(!source.flow.mining_manager().clone().has_transaction(tx.id(), TransactionQuery::TransactionsOnly).await);
                }
            }
            for tx in pair {
                assert!(!target.flow.mining_manager().clone().has_transaction(tx.id(), TransactionQuery::TransactionsOnly).await);
            }
            if answering {
                // Resume with the reply already admitted locally, before its reference was submitted.
                source.flow.submit_rpc_transaction(&session, pair[0].clone(), kaspa_mining::mempool::tx::Orphan::Forbidden).await.unwrap();
                assert!(!source.flow.mining_manager().clone().has_transaction(pair[1].id(), TransactionQuery::TransactionsOnly).await);
            }
            source.flow.submit_qf1_material_pair(&session, tip, epoch, carriers()).await.unwrap();
            source.flow.submit_qf1_material_pair(&session, tip, epoch, carriers()).await.unwrap();
            for tx in pair {
                loop {
                    if let Some(received) =
                        target.flow.mining_manager().clone().get_transaction(tx.id(), TransactionQuery::TransactionsOnly).await
                    {
                        assert_eq!(received.tx.as_ref(), tx);
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        })
        .await
        .expect("payer's two signed transactions reach recipient pool before mining");
        clock.advance(timestamp + cfg.params.target_time_per_block());
        let template = target.flow.mining_manager().clone().get_block_template(&remote, new_miner_data()).await.unwrap();
        assert!(pair.iter().all(|tx| template.block.transactions.iter().skip(1).any(|included| included == tx)));
        assert_eq!(remote.with_consensus_api_v1(|api| api.get_sink()), tip);
        let (template, _) = recipient.heartbeat_adapt_block_template(template).unwrap();
        template.block
    };
    let hash = block.header.hash;
    clock.advance(block.header.timestamp);
    recipient.validate_and_insert_block(block.clone().to_immutable()).virtual_state_task.await.unwrap();
    target.announce(hash).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while payer.get_sink() != hash {
            assert!(source.flow.hub().has_peers(), "payer disconnected during block relay");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("payer must select recipient's block over TCP");
    let checked_state = |node: &crate::consensus::Consensus| {
        assert_eq!(node.block_status(hash), BlockStatus::StatusUTXOValid);
        let (selected, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
        assert_eq!(selected, hash);
        let case = state.qf1_pending_material_case(original, actor).unwrap();
        assert_eq!(node.palw_qf1_pending_material_page(hash, actor, None).unwrap().0.contains(&original), !answering);
        assert!(!node.palw_qf1_pending_material_page(hash, actor, Some(original)).unwrap().0.contains(&original));
        assert!(!node.palw_qf1_pending_material_page(hash, Hash64::default(), None).unwrap().0.contains(&original));
        if answering {
            assert!(case.is_none());
            let stored = node.get_block(hash).unwrap();
            let (record, _) =
                state.qf1_answered_trace_opening(original, &stored, 1).expect("authenticated End survives on both peers");
            assert_eq!(record.len(), kaspa_consensus_core::palw_qf1::terminal::END_BYTES);
        } else {
            assert_eq!(case.expect("material case opened").request_block(), hash);
        }
        state
    };
    let archived_state = checked_state(&payer);
    let root = archived_state.state_root();
    let archived_utxos = wire_rows(&payer);
    assert!(!archived_utxos.is_empty());
    let compare = |peer: &crate::consensus::Consensus| {
        assert_eq!(peer.get_sink(), hash);
        let state = checked_state(peer);
        assert_eq!(state.state_root(), root);
        assert!(state == archived_state, "selected PALW rows or derived indices differ");
        assert_eq!(wire_rows(peer), archived_utxos, "selected UTXO rows differ");
    };
    compare(&recipient);
    eprintln!("QF1 selected state answer={answering} tip={hash} utxos={}", archived_utxos.len());
    measure("payer", "selected", &source.factory);
    measure("recipient", "selected", &target.factory);
    if std::env::var_os("MISAKA_PRIVATE_QF1_FRESH_IBD").is_some() {
        let (fresh, _fresh_notifications) = start("fresh", false, &pruned, true);
        measure("fresh", "genesis", &fresh.factory);
        let previous_directory = fresh.factory.retained_fixture_active_directory_v1();
        fresh.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(20)).await.unwrap();
        let mut sampled_peak = 0;
        let mut samples = 0;
        tokio::time::timeout(Duration::from_secs(30), async {
            while source.flow.hub().peers_query(false) < 2 || !fresh.flow.hub().has_peers() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            source.announce(hash).await;
            loop {
                if let Some(bytes) = measure("fresh", "sampling", &fresh.factory) {
                    sampled_peak = sampled_peak.max(bytes);
                    samples += 1;
                }
                let active = fresh.factory.retained_fixture_active_consensus_v1();
                if active.get_sink() == hash && active.is_pruning_utxoset_stable() && !fresh.flow.is_ibd_running() {
                    break;
                }
                if !fresh.flow.is_ibd_running() && fresh.reset.0.load(Ordering::Relaxed) > 0 && active.is_pruning_utxoset_stable() {
                    let sink = active.get_sink();
                    let origin = prefix.palw_qf1_original_block(tip, original).unwrap().unwrap();
                    panic!("fresh peer stopped at {sink} before material block {hash}; Original {origin} header present {}, body present {}", active.get_header(origin).is_ok(), active.get_block(origin).is_ok());
                }
                assert!(fresh.flow.hub().has_peers(), "fresh QF1 peer disconnected during IBD");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("fresh QF1 node must catch up over TCP");
        if samples > 0 {
            eprintln!("QF1 fresh IBD answer={answering} observations={samples} max_observed_allocated={sampled_peak}");
        }
        assert_ne!(fresh.factory.retained_fixture_active_directory_v1(), previous_directory);
        assert!(fresh.reset.0.load(Ordering::Relaxed) > 0);
        let imported = fresh.factory.retained_fixture_active_consensus_v1();
        assert_eq!(imported.pruning_point(), payer.pruning_point());
        compare(&imported);
        if !answering {
            let origin = payer.palw_qf1_original_block(hash, original).unwrap().unwrap();
            assert!(imported.get_block(origin).is_err(), "auxiliary import must preserve historical block status");
            let original_header = imported.get_header(origin).unwrap();
            let wrong_body = kaspa_consensus_core::block::Block::from_arcs(original_header, payer.get_block(hash).unwrap().transactions);
            assert_eq!(imported.palw_qf1_import_original(hash, original, wrong_body).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
            imported.palw_qf1_import_original(hash, original, payer.get_block(origin).unwrap()).unwrap();
            compare(&imported);
        }
        eprintln!("QF1 fresh Pruned IBD reached {hash} at point {}, root {root}", imported.pruning_point());
        measure("fresh", "ibd", &fresh.factory);
        let directory = fresh.factory.retained_fixture_active_directory_v1();
        drop(imported);
        fresh.stop().await;
        let cold_root = dir.path().join("fresh");
        let management = ConnBuilder::default().with_files_limit(20).with_db_path(cold_root.join("management"))
            .with_create_if_missing(false).build().unwrap();
        let (cold, _notifications) = open(cold_root, management, false, &pruned);
        assert_eq!(cold.factory.retained_fixture_active_directory_v1(), directory);
        let reopened = cold.factory.retained_fixture_active_consensus_v1();
        assert_eq!(reopened.get_sink(), hash);
        compare(&reopened);
        if !answering {
            let origin = payer.palw_qf1_original_block(hash, original).unwrap().unwrap();
            let missing = || reopened.palw_qf1_missing_original_page(hash, None).unwrap().0.contains(&(original, origin));
            if archived_state.qf1_deadlines(original).is_none() {
                // A restart by itself must no longer discard an imported legacy
                // body. Then explicitly remove only the disposable fixture row
                // to exercise the original peer-failover regression.
                let vp = &reopened.virtual_processor;
                assert!(!missing());
                assert_eq!(reopened.palw_qf1_source_body(origin).unwrap().hash(), origin);
                assert!(reopened.get_block(origin).is_err());
                let mut inventory = vp.qf1_legacy.lock();
                let prefix = [kaspa_database::registry::DatabaseStorePrefixes::Qf1LegacySourceV1 as u8];
                vp.db.delete([prefix.as_slice(),origin.as_byte_slice()].concat()).unwrap();
                *inventory = Default::default();
            }
            assert!(missing(), "cold node must recover an actual missing Original");
            let (short_source, _short_notifications) = start("short-source", true, cfg, true);
            assert!(short_source.factory.retained_fixture_active_consensus_v1().get_block(origin).is_err());
            cold.adaptor.connect_peer_with_retries(short_source.address.unwrap().to_string(), 10, Duration::from_millis(20)).await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while cold.flow.hub().has_peers() || short_source.flow.hub().has_peers() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }).await.expect("unavailable IBD body closes the unsuccessful source connection");
            assert!(missing());
            assert_eq!(reopened.get_sink(), hash);
            short_source.stop().await;
            cold.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(20)).await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while missing() { tokio::time::sleep(Duration::from_millis(20)).await; }
            }).await.expect("a peer at the same sink must resupply the Original without another block announcement");
            assert!(reopened.get_block(origin).is_err());
            assert_eq!(reopened.get_sink(), hash);
            compare(&reopened);
        }
        measure("fresh", "reopened", &cold.factory);
        if std::env::var("MISAKA_PRIVATE_QF1_MATERIAL_REORG").as_deref() == Ok("within-window") {
            if answering {
                cold.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(20)).await.unwrap();
            }
            // A already contains the paid pair. B starts one block earlier, before that pair.
            let (fork, _fork_notifications) = start("fork", false, cfg, false);
            let fork_miner = fork.factory.retained_fixture_active_consensus_v1();
            assert_eq!(fork_miner.get_sink(), tip);
            let step = cfg.params.target_time_per_block();
            let b_blocks = qf1_heartbeat_suffix(&fork_miner, &clock, step, 0xb000).await;
            let (a_miner, _a_notifications) = start("continued", false, cfg, false);
            let continued = a_miner.factory.retained_fixture_active_consensus_v1();
            continued.validate_and_insert_block(block.clone().to_immutable()).virtual_state_task.await.unwrap();
            let a_blocks = qf1_heartbeat_suffix(&continued, &clock, step, 0xa000).await;
            drop(continued);
            a_miner.stop().await;
            let mut previous = hash;
            for (on_a, suffix) in [(false, b_blocks), (true, a_blocks)] {
                let end = suffix.last().unwrap().hash();
                for next in suffix {
                    payer.validate_and_insert_block(next).virtual_state_task.await.unwrap();
                }
                assert_eq!(payer.get_sink(), end, "archival fork selection");
                source.announce(end).await;
                tokio::time::timeout(Duration::from_secs(10), async {
                    while reopened.get_sink() != end {
                        assert!(cold.flow.hub().has_peers());
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }).await.expect("cold Pruned node must select the competing suffix over TCP");
                let path = reopened.get_virtual_chain_from_block(previous, None).unwrap();
                assert!(path.removed.contains(&previous) && path.added.contains(&end));
                let load = |node: &crate::consensus::Consensus| {
                    let (at, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
                    assert_eq!(at, end);
                    let pending = state.qf1_pending_material_case(original, actor).unwrap();
                    assert_eq!(state.qf1_panel_material_pending(original), on_a != answering);
                    assert_eq!(pending.is_some(), on_a != answering);
                    assert_eq!(node.palw_qf1_pending_material_page(end, actor, None).unwrap().0.contains(&original), pending.is_some());
                    if let Some(case) = pending {
                        let expected = if answering {
                            prefix.palw_qf1_pending_material_case(tip, original, actor).unwrap().unwrap().request_block()
                        } else { hash };
                        assert_eq!(case.request_block(), expected);
                    }
                    if answering {
                        let reply = node.get_block(hash).expect("retained End response during the fork");
                        assert_eq!(state.qf1_answered_trace_opening(original, &reply, 1).is_some(), on_a);
                    }
                    state
                };
                if let Some((opening, entropy)) = request {
                    use misaka_palw_remote::tb1_exposure::exec_input::material_request::end_material_request;
                    use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
                    let reference = Moe2AwardReference::from_transactions(pair.iter()).unwrap();
                    let sign = |api: &dyn ConsensusApi| end_material_request(api, reference.close, reference.slot,
                        opening, seat, [entropy; 32]).unwrap();
                    let origin = reopened.palw_qf1_original_block(end, original).unwrap().unwrap();
                    assert!(reopened.get_block(origin).is_err());
                    let signed = sign(reopened.as_ref());
                    assert_eq!(signed, sign(payer.as_ref()));
                    if on_a { assert!(signed.is_none()); } else {
                        assert_eq!(signed.unwrap(), (pair[0].payload.clone(), reference));
                    }
                }
                let archived = load(&payer);
                let pruned = load(&reopened);
                assert_eq!(archived.state_root(), pruned.state_root());
                assert!(archived == pruned);
                let rows = wire_rows(&payer);
                assert_eq!(rows, wire_rows(&reopened));
                eprintln!("QF1 reorg answer={answering} on_a={on_a} removed={} added={} utxos={}", path.removed.len(), path.added.len(), rows.len());
                previous = end;
            }
            drop(fork_miner);
            fork.stop().await;
        }
        drop(reopened);
        cold.stop().await;
    }
    drop((recipient, payer));
    drop((session, remote));
    target.stop().await;
    source.stop().await;
    block
}
