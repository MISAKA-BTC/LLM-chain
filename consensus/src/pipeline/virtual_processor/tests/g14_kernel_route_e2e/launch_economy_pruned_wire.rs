//! Run against an actual accepted transition: the input checkpoint precedes
//! the economic block so both directions of the reorg change economic state.
use super::*;
use kaspa_consensus_core::{block::Block, palw_state_v2::PalwChainStateV2};

/// Count live rows at one selected tip. Cross-test unions cannot satisfy this
/// inventory. Legacy and converted markets can coexist under separate owners.
fn economic_inventory(state: &PalwChainStateV2) -> std::collections::BTreeMap<&'static str, usize> {
    use kaspa_consensus_core::{
        palw_bmr1::{Lot, Purpose},
        palw_state_v2::{PalwBondKeyV2, PalwClaimSourceV2, palw_court_conviction_offence_id_v1},
    };
    let mut rows = std::collections::BTreeMap::from([
        ("legacyMarket", state.model_markets_iter().count()), ("moe3Market", 0), ("positionBalance", 0),
        ("permanentLp", 0), ("registrantLot", 0), ("miningLot", 0), ("panelLot", 0), ("gateCLot", 0),
        ("modelRetirement", 0), ("courtCollection", 0), ("outstandingReceipt", 0),
    ]);
    for (model, _) in state.classes_iter() {
        if let Some(market) = state.moe3_market(*model) {
            market.effective_reserve().unwrap();
            *rows.get_mut("moe3Market").unwrap() += 1;
        }
        if let Some(record) = state.bmr1_retirement(*model) {
            assert_eq!(record.ballot.model, *model);
            *rows.get_mut("modelRetirement").unwrap() += 1;
        }
    }
    let Some(route) = state.kernel_route_state_v1() else { return rows };
    // The isolated QF1/MAD2 economic owner occupies native table 212.
    for ((_, key), bytes) in route.aux.range((212, Vec::new())..).take_while(|((table, _), _)| *table == 212) {
        if let Some(raw) = key.strip_prefix(b"MOE3r").filter(|raw| raw.len() == 64) {
            let claim = Hash64::from_bytes(raw.try_into().unwrap());
            if let Some(receipt) = state.moe3_award_receipt(claim) {
                receipt.check_conservation().unwrap();
                assert!(state.moe3_work_consumed(receipt.work));
                if receipt.lp_cash > 0 && receipt.lp_atoms > 0 && state.moe3_market(receipt.model).is_some() {
                    *rows.get_mut("permanentLp").unwrap() += 1;
                }
            }
        } else if key.starts_with(b"MOE3p") && key.len() == 5 + 64 + 68 {
            use kaspa_consensus_core::tx::TransactionOutpoint;
            let model = Hash64::from_bytes(key[5..69].try_into().unwrap());
            let miner = PalwBondKeyV2(TransactionOutpoint::new(
                Hash64::from_bytes(key[69..133].try_into().unwrap()), u32::from_be_bytes(key[133..].try_into().unwrap()),
            ));
            if state.moe3_position_atoms(model, miner) > 0 {
                *rows.get_mut("positionBalance").unwrap() += 1;
            }
        } else if key.first() == Some(&b'L') && key.len() == 77 {
            if let Ok(lot) = borsh::from_slice::<Lot>(bytes)
                && lot.remaining > 0 && state.bmr1_lot(lot.funding, lot.index) == Some(lot) {
                let category = match lot.purpose {
                    Purpose::Registrant => "registrantLot", Purpose::Mining => "miningLot",
                    Purpose::Panel => "panelLot", Purpose::GateC => "gateCLot",
                };
                *rows.get_mut(category).unwrap() += 1;
            }
        } else if let Some(raw) = key.strip_prefix(b"BMR1/court-collection/").filter(|raw| raw.len() == 64) {
            let judgement = Hash64::from_bytes(raw.try_into().unwrap());
            if let Some(collection) = state.bmr1_court_collection(judgement) {
                assert_eq!(judgement, palw_court_conviction_offence_id_v1(&collection.funding.0, &collection.claim));
                if collection.offence.collected > 0 {
                    *rows.get_mut("courtCollection").unwrap() += 1;
                }
            }
        } else if key.len() == 129 && key[0] == b'U' {
            let model = Hash64::from_bytes(key[1..65].try_into().unwrap());
            let id = Hash64::from_bytes(key[65..].try_into().unwrap());
            if let Some(claim) = state.claim(&id)
                && claim.class_id == model && borsh::from_slice::<PalwBondKeyV2>(bytes).ok() == Some(claim.bond)
                && let PalwClaimSourceV2::FreePrompt { quanta, spent } = &claim.source
                && spent.len() < *quanta as usize {
                *rows.get_mut("outstandingReceipt").unwrap() += 1;
            }
        }
    }
    rows
}

pub(in crate::pipeline::virtual_processor::tests) async fn compare_launch_transition(
    prefix: &TestConsensus,
    cfg: &Config,
    economic_block: Block,
    check: impl Fn(&PalwChainStateV2, bool) -> serde_json::Value,
) {
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        panic!("expected PALW consensus");
    };
    assert!(cfg.is_archival && prefix.pruning_point() != cfg.params.genesis.hash);
    let common_parent = prefix.get_sink();
    let branch_a = economic_block.hash();
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let (_, _, premine, floats) = crate::pipeline::virtual_processor::tests::t12_round_lane_e2e::t12_with_harness_cards_and_evm(true);
    let clock = FixtureClockV1::new(economic_block.header.timestamp);
    let mut pruned = cfg.clone();
    pruned.is_archival = false;
    let start = |role: &str, settings: &Config, seed: bool, reopen: bool| {
        let root = dir.path().join(role);
        if !reopen {
            std::fs::create_dir(&root).unwrap();
        }
        let management = ConnBuilder::default().with_files_limit(20).with_create_if_missing(!reopen)
            .with_db_path(root.join("management")).build().unwrap();
        if !reopen {
            let path = reserve_existing_entry_v1(management.clone(), &root);
            if seed {
                let db = ConnBuilder::default().with_files_limit(20).with_db_path(path).build().unwrap();
                let (tx, _rx) = async_channel::unbounded();
                let genesis = t12_genesis_chain_on(TestConsensus::with_db(db, settings, tx), settings, bundle, &premine, &floats);
                assert_eq!(genesis.sink(), settings.params.genesis.hash);
                assert!(genesis.ctx.consensus.get_header(common_parent).is_err());
            } else {
                prefix.checkpoint_database(&path);
            }
        }
        let (tx, _rx) = async_channel::unbounded();
        let notifications = Arc::new(ConsensusNotificationRoot::new(tx));
        let factory = Factory::retained_wire_fixture_v1(
            management, settings, root.clone(), notifications.clone(), &premine,
            settings.params.genesis.hash, &settings.params.consensus_params_id().to_string(), clock.clone(),
        );
        WireNode::start(factory, settings, notifications, root.join("addresses"), role == "archive")
    };

    let source = start("archive", cfg, false, false);
    let archive = source.factory.retained_fixture_active_consensus_v1();
    archive.validate_and_insert_block(economic_block.clone()).virtual_state_task.await.unwrap();
    assert_eq!(archive.get_sink(), branch_a);
    let connect = async |peer: &WireNode| {
        peer.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(50)).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !source.flow.hub().has_peers() || !peer.flow.hub().has_peers() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
    };
    let converge = async |peer: &WireNode, tip: Hash64| {
        source.announce(tip).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let receiver = peer.factory.retained_fixture_active_consensus_v1();
                if receiver.get_sink() == tip && receiver.pruning_point() == archive.pruning_point()
                    && receiver.is_pruning_utxoset_stable() && !peer.flow.is_ibd_running() {
                    break;
                }
                assert!(peer.flow.hub().has_peers(), "economic IBD peer disconnected");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("economic pruned peer did not converge");
    };
    let compare = |peer: &WireNode, tip, on_a, stage| {
        use sha3::{Digest, Sha3_512};
        let receiver = peer.factory.retained_fixture_active_consensus_v1();
        let point = archive.pruning_point();
        assert_eq!(point, receiver.pruning_point());
        let left = archive.pruning_point_palw_state_shared_v1(point).unwrap();
        let right = receiver.pruning_point_palw_state_shared_v1(point).unwrap();
        assert!(**left == **right);
        let load = |native: &crate::consensus::Consensus| {
            let (block, state) = native.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
            assert_eq!((native.get_sink(), block), (tip, tip));
            let economic = check(&state, on_a);
            (state, economic)
        };
        let (left, economic) = load(&archive);
        let (right, restored_economic) = load(&receiver);
        assert_eq!(economic, restored_economic);
        assert!(left == right);
        let rows = wire_rows(&archive);
        assert!(!rows.is_empty());
        assert_eq!(rows, wire_rows(&receiver));
        let inventory = economic_inventory(&left);
        assert_eq!(inventory, economic_inventory(&right));
        let digest = Hash64::from_bytes(Sha3_512::digest(borsh::to_vec(&rows).unwrap()).into());
        eprintln!("launch economy {}", serde_json::json!({
            "stage": stage, "economic": economic, "inventory": inventory, "tip": tip, "pruningPoint": point, "stateRoot": left.state_root(),
            "utxoRows": rows.len(), "allUtxoRowsSha3_512": digest,
            "archiveJournal": market_journal_usage(&archive), "prunedJournal": market_journal_usage(&receiver),
        }));
    };

    storage_boundary("ibd-start");
    let fresh = start("pruned", &pruned, true, false);
    let original = fresh.factory.retained_fixture_active_directory_v1();
    connect(&fresh).await;
    converge(&fresh, branch_a).await;
    let imported = fresh.factory.retained_fixture_active_directory_v1();
    assert_ne!(original, imported);
    assert!(fresh.reset.0.load(Ordering::Relaxed) > 0);
    storage_boundary("ibd-end");
    compare(&fresh, branch_a, true, "fresh-ibd");
    storage_boundary("compaction-start");
    let active = fresh.factory.retained_fixture_active_consensus_v1();
    active.virtual_processor.db.flush().unwrap();
    active.virtual_processor.db.compact_range::<&[u8], &[u8]>(None, None);
    drop(active);
    storage_boundary("compaction-end");
    fresh.stop().await;
    let cold = start("pruned", &pruned, false, true);
    assert_eq!(cold.factory.retained_fixture_active_directory_v1(), imported);
    compare(&cold, branch_a, true, "cold-reopen");
    connect(&cold).await;
    let step = cfg.params.target_time_per_block();
    // Produce both continuations independently on the same accepted prefix.
    let alternative = start("fork", cfg, false, false);
    let b = qf1_heartbeat_suffix(&alternative.factory.retained_fixture_active_consensus_v1(), &clock, step, 0xb100).await;
    alternative.stop().await;
    let continued = start("continued", cfg, false, false);
    let miner = continued.factory.retained_fixture_active_consensus_v1();
    miner.validate_and_insert_block(economic_block).virtual_state_task.await.unwrap();
    let a = qf1_heartbeat_suffix(&miner, &clock, step, 0xa100).await;
    drop(miner);
    continued.stop().await;
    let mut prior = branch_a;
    for (suffix, on_a, stage) in [(b, false, "rollback"), (a, true, "reapply")] {
        let end = suffix.last().unwrap().hash();
        for block in suffix {
            archive.validate_and_insert_block(block).virtual_state_task.await.unwrap();
        }
        assert_eq!(archive.get_sink(), end);
        converge(&cold, end).await;
        let receiver = cold.factory.retained_fixture_active_consensus_v1();
        let path = receiver.get_virtual_chain_from_block(prior, None).unwrap();
        assert!(path.removed.contains(&prior) && path.added.contains(&end));
        compare(&cold, end, on_a, stage);
        prior = end;
    }
    cold.stop().await;
    drop(archive);
    source.stop().await;
}
