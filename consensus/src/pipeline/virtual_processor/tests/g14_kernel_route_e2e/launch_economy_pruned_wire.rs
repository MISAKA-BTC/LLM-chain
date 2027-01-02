//! Run against an actual accepted transition: the input checkpoint precedes
//! the economic block so both directions of the reorg change economic state.
use super::*;
use kaspa_consensus_core::{block::Block, palw_state_v2::PalwChainStateV2};

#[path = "paid_material_gc.rs"]
mod paid_material_gc;
#[path = "paid_retirement_extension.rs"]
mod paid_retirement_extension;

fn selected_launch_state(
    native: &crate::consensus::Consensus,
    params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
    tip: Hash64,
) -> PalwChainStateV2 {
    assert_eq!(native.get_sink(), tip);
    let chain = native.storage.selected_chain_store.read().clone();
    let store = native.storage.palw_state_v2_store.read();
    let (_, anchor) = store.load_tip(params).unwrap().unwrap();
    crate::processes::palw_state_walk::walk_to_selected_for_audit(&store, &chain, &native.storage.ghostdag_store, params, anchor, tip)
        .unwrap()
        .0
}

#[derive(Debug, PartialEq)]
struct EconomicInventory {
    rows: std::collections::BTreeMap<&'static str, usize>,
    courts: Vec<serde_json::Value>,
    gate_c_lots: Vec<serde_json::Value>,
    seeded_market: Option<serde_json::Value>,
    retirements: Vec<serde_json::Value>,
}

/// Count live rows at one selected tip. Cross-test unions cannot satisfy this
/// inventory. Legacy and converted markets can coexist under separate owners.
fn economic_inventory(state: &PalwChainStateV2) -> EconomicInventory {
    use kaspa_consensus_core::{
        palw_bmr1::{Lot, Purpose},
        palw_state_v2::{PalwBondKeyV2, PalwClaimSourceV2, palw_court_conviction_offence_id_v1},
    };
    let mut rows = std::collections::BTreeMap::from([
        ("legacyMarket", state.model_markets_iter().count()),
        ("moe3Market", 0),
        ("positionBalance", 0),
        ("permanentLp", 0),
        ("registrantLot", 0),
        ("miningLot", 0),
        ("panelLot", 0),
        ("gateCLot", 0),
        ("tb1HolderLot", 0),
        ("commonServiceLot", 0),
        ("modelRetirement", 0),
        ("courtCollection", 0),
        ("outstandingReceipt", 0),
    ]);
    let seed_line = kaspa_consensus_core::palw_context_ladder::palw_a16_context_row_profile_v7(
        kaspa_consensus_core::config::params::PALW_T12_DENSE_N_CTX,
    )
    .unwrap()
    .shape_profile_id();
    let seeded_market = state.model_market(&seed_line).map(|market| {
        serde_json::json!({
            "model":seed_line, "seedSompi":market.seed_sompi, "pledgedSompi":market.seed_pledged_sompi,
            "seededBy":market.seeded_by, "openedDaa":market.opened_daa,
        })
    });
    let mut retirements = Vec::new();
    for (model, _) in state.classes_iter() {
        if let Some(market) = state.moe3_market(*model) {
            market.effective_reserve().unwrap();
            *rows.get_mut("moe3Market").unwrap() += 1;
        }
        if let Some(record) = state.bmr1_retirement(*model) {
            assert_eq!(record.ballot.model, *model);
            retirements.push(serde_json::json!({
                "model":model, "caseId":record.ballot.case_id, "terminal":record.block,
                "quorum":Hash64::from_bytes(record.quorum), "burnedSompi":record.burned_misaka_sompi().unwrap().to_string(),
                "poolLive":state.moe3_market(*model).is_some(),
            }));
            *rows.get_mut("modelRetirement").unwrap() += 1;
        }
    }
    let mut courts = Vec::new();
    let mut gate_c_lots = Vec::new();
    let mut gate_c_funding = std::collections::BTreeSet::new();
    let Some(route) = state.kernel_route_state_v1() else {
        return EconomicInventory { rows, courts, gate_c_lots, seeded_market, retirements };
    };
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
                Hash64::from_bytes(key[69..133].try_into().unwrap()),
                u32::from_be_bytes(key[133..].try_into().unwrap()),
            ));
            if state.moe3_position_atoms(model, miner) > 0 {
                *rows.get_mut("positionBalance").unwrap() += 1;
            }
        } else if key.starts_with(&[b'K', 3]) && key.len() == 134 {
            // BMR1 GateCAttestor pointers are sorted by claim, funding transaction and big-endian outpoint index.
            let claim = Hash64::from_bytes(key[2..66].try_into().unwrap());
            let funding = PalwBondKeyV2(kaspa_consensus_core::tx::TransactionOutpoint::new(
                Hash64::from_bytes(key[66..130].try_into().unwrap()),
                u32::from_be_bytes(key[130..].try_into().unwrap()),
            ));
            let lot = state.bmr1_gate_c_lot(claim, funding).expect("Gate C duty pointer must resolve to its funding lot");
            if lot.held && lot.remaining > 0 {
                assert!(gate_c_funding.insert((funding, lot.index)), "two Gate C claims point to the same held lot");
                let verifier = kaspa_consensus_core::palw_kernel_route_v1::palw_kernel_bond_id_v1(&funding);
                gate_c_lots.push(serde_json::json!({
                    "claim":claim, "model":lot.model, "verifier":Hash64::from_bytes(verifier), "fundingBond":funding.0.to_string(),
                    "owner":lot.owner, "index":lot.index, "sequence":lot.sequence, "remainingSompi":lot.remaining,
                    "held":lot.held, "liabilityUntilDaa":lot.liability_until,
                }));
            }
        } else if key.first() == Some(&b'L') && key.len() == 77 {
            if let Ok(lot) = borsh::from_slice::<Lot>(bytes)
                && lot.held
                && lot.remaining > 0
                && state.bmr1_lot(lot.funding, lot.index) == Some(lot)
            {
                let category = match lot.purpose {
                    Purpose::Registrant => "registrantLot",
                    Purpose::Mining => "miningLot",
                    Purpose::Panel => "panelLot",
                    Purpose::GateC => "gateCLot",
                    Purpose::Tb1Holder => "tb1HolderLot",
                    Purpose::CommonService => "commonServiceLot",
                };
                *rows.get_mut(category).unwrap() += 1;
            }
        } else if let Some(raw) = key.strip_prefix(b"BMR1/court-collection/").filter(|raw| raw.len() == 64) {
            let judgement = Hash64::from_bytes(raw.try_into().unwrap());
            if let Some(collection) = state.bmr1_court_collection(judgement) {
                assert_eq!(judgement, palw_court_conviction_offence_id_v1(&collection.funding.0, &collection.claim));
                let conviction = state.consumed_offence(&judgement).expect("Court collection lacks a consumed conviction");
                assert_eq!(conviction.kind, kaspa_consensus_core::palw_offence_v1::PalwOffenceKindV1::CourtConviction);
                assert_eq!((conviction.claim_id, conviction.accused), (collection.claim, collection.funding.0));
                assert!(conviction.collected > 0);
                assert_eq!(conviction.collected, collection.offence.collected);
                assert_eq!(collection.finder_allocation.checked_add(collection.initial_burn), Some(conviction.collected));
                courts.push(serde_json::json!({
                    "judgement":judgement,"claim":collection.claim,"model":collection.offence.model,
                    "fundingBond":collection.funding.0.to_string(),"acceptedDaa":conviction.accepted_daa,
                    "collectedSompi":conviction.collected,"finderAllocationSompi":collection.finder_allocation,
                    "initialBurnSompi":collection.initial_burn,"firstLotIndex":collection.lot_index,
                    "firstLotSequence":collection.lot_sequence,"plan":collection.offence.plan
                }));
                *rows.get_mut("courtCollection").unwrap() += 1;
            }
        } else if key.len() == 129 && key[0] == b'U' {
            let model = Hash64::from_bytes(key[1..65].try_into().unwrap());
            let id = Hash64::from_bytes(key[65..].try_into().unwrap());
            if let Some(claim) = state.claim(&id)
                && claim.class_id == model
                && borsh::from_slice::<PalwBondKeyV2>(bytes).ok() == Some(claim.bond)
                && let PalwClaimSourceV2::FreePrompt { quanta, spent } = &claim.source
                && spent.len() < *quanta as usize
            {
                *rows.get_mut("outstandingReceipt").unwrap() += 1;
            }
        }
    }
    // Independent count from the primary lot records detects a missing claim pointer.
    assert_eq!(gate_c_lots.len(), rows["gateCLot"], "every positive held Gate C lot needs one claim");
    EconomicInventory { rows, courts, gate_c_lots, seeded_market, retirements }
}

pub(in crate::pipeline::virtual_processor::tests) async fn compare_launch_transition(
    prefix: &TestConsensus,
    cfg: &Config,
    economic_block: Block,
    check: impl Fn(&PalwChainStateV2, bool) -> serde_json::Value,
) {
    let (_, _, premine, _) = crate::pipeline::virtual_processor::tests::t12_round_lane_e2e::t12_with_harness_cards_and_evm(true);
    compare_launch_ledger(prefix, cfg, &premine, Some(economic_block), None, check).await;
}

async fn compare_launch_ledger(
    prefix: &TestConsensus,
    cfg: &Config,
    premine: &[(TransactionOutpoint, UtxoEntry)],
    transition: Option<Block>,
    retirement: Option<(Hash64, Hash64, &std::path::Path)>,
    check: impl Fn(&PalwChainStateV2, bool) -> serde_json::Value,
) {
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        panic!("expected PALW consensus");
    };
    assert!(cfg.is_archival && prefix.pruning_point() != cfg.params.genesis.hash);
    let common_parent = prefix.get_sink();
    let external = transition.is_none();
    let network = cfg.params.net.to_string();
    let pow = (!cfg.params.skip_proof_of_work).then_some((network.as_str(), cfg.params.heartbeat_work_log2_for_genesis()));
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let clock = FixtureClockV1::new(
        transition.as_ref().map_or_else(|| prefix.get_header(common_parent).unwrap().timestamp, |block| block.header.timestamp),
    );
    let mut pruned = cfg.clone();
    pruned.is_archival = false;
    let start = |role: &str, settings: &Config, seed: bool, reopen: bool| {
        let root = dir.path().join(role);
        if !reopen {
            std::fs::create_dir(&root).unwrap();
        }
        let management = ConnBuilder::default()
            .with_files_limit(20)
            .with_create_if_missing(!reopen)
            .with_db_path(root.join("management"))
            .build()
            .unwrap();
        if !reopen {
            let path = reserve_existing_entry_v1(management.clone(), &root, settings);
            if seed {
                let db = ConnBuilder::default().with_files_limit(20).with_db_path(path).build().unwrap();
                let (tx, _rx) = async_channel::unbounded();
                let genesis = TestConsensus::with_db(db, settings, tx);
                let mut commitment = kaspa_muhash::MuHash::new();
                genesis.append_imported_pruning_point_utxos(premine, &mut commitment).unwrap();
                genesis.import_pruning_point_utxo_set(settings.params.genesis.hash, commitment).unwrap();
                assert_eq!(genesis.get_sink(), settings.params.genesis.hash);
                assert!(genesis.get_header(common_parent).is_err());
            } else {
                prefix.checkpoint_database(&path);
            }
        }
        let (tx, rx) = async_channel::unbounded();
        let notifications = Arc::new(ConsensusNotificationRoot::new(tx));
        let factory = Factory::retained_wire_fixture_v1(
            management,
            settings,
            root.clone(),
            notifications.clone(),
            premine,
            settings.params.genesis.hash,
            &settings.params.consensus_params_id().to_string(),
            clock.clone(),
        );
        // The Factory checks that the notification channel remains open when it creates a staging DB.
        (WireNode::start(factory, settings, notifications, root.join("addresses"), role == "archive"), rx)
    };

    let (source, _source_notifications) = start("archive", cfg, false, false);
    let archive = source.factory.retained_fixture_active_consensus_v1();
    let step = cfg.params.target_time_per_block();
    let mut opening_block = None;
    let transition = if let Some((model, awarded, journal)) = retirement {
        assert!(transition.is_none());
        let (open, terminal) = paid_retirement_extension::append(&archive, cfg, &clock, model, awarded, journal).await;
        opening_block = Some(open);
        Some(terminal)
    } else {
        transition
    };
    let initial_tip = if opening_block.is_some() {
        transition.as_ref().unwrap().hash()
    } else if let Some(block) = &transition {
        archive.validate_and_insert_block(block.clone()).virtual_state_task.await.unwrap();
        block.hash()
    } else {
        common_parent
    };
    assert_eq!(archive.get_sink(), initial_tip);
    let connect = async |peer: &WireNode| {
        peer.adaptor.connect_peer_with_retries(source.address.unwrap().to_string(), 10, Duration::from_millis(50)).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !source.flow.hub().has_peers() || !peer.flow.hub().has_peers() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    };
    let converge = async |peer: &WireNode, tip: Hash64| {
        source.announce(tip).await;
        tokio::time::timeout(Duration::from_secs(if external { 900 } else { 60 }), async {
            loop {
                let receiver = peer.factory.retained_fixture_active_consensus_v1();
                if receiver.get_sink() == tip
                    && receiver.pruning_point() == archive.pruning_point()
                    && receiver.is_pruning_utxoset_stable()
                    && !peer.flow.is_ibd_running()
                {
                    break;
                }
                assert!(peer.flow.hub().has_peers(), "economic IBD peer disconnected");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("economic pruned peer did not converge");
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
            let state = selected_launch_state(native, &bundle.state, tip);
            if let Some((model, _, _)) = retirement {
                assert_eq!(state.bmr1_retirement(model).is_some(), on_a, "terminal must follow its selected branch");
            }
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
        let EconomicInventory { rows: inventory, courts, gate_c_lots, seeded_market, retirements } = inventory;
        // Consult the same reader the material janitor will use on both peers.
        // A cold cache may defer its first answer. Warm it through the public
        // state reader once and require an authoritative answer at this cut.
        let mut obligations = Sha3_512::new();
        let mut held = 0usize;
        let mut oldest = None;
        for (id, row) in left.claims_iter() {
            let owes = |node: &crate::consensus::Consensus| {
                node.palw_material_retention_owed_v1(*id)
                    .or_else(|_| {
                        node.palw_claim_detail_v1(*id)?;
                        node.palw_material_retention_owed_v1(*id)
                    })
                    .expect("missing material retention decision on stable cut")
            };
            let owed = owes(&archive);
            assert_eq!(owed, owes(&receiver), "different GC decisions for {id}");
            let courts = left.open_courts_of(id);
            if courts != 0 || !row.phase.is_terminal() {
                assert!(owed, "required Court or pending claim material released: {id}");
            }
            if owed {
                held += 1;
                let deadline = (row.trace_retention_daa, *id);
                oldest = Some(oldest.map_or(deadline, |prior| std::cmp::min(prior, deadline)));
            }
            obligations.update(borsh::to_vec(&(*id, row.trace_root, row.trace_retention_daa, courts, owed)).unwrap());
        }
        let retention = serde_json::json!({"heldClaims":held, "earliestHeldTraceDeadlineAndClaim":oldest,
            "decisionsSha3_512":Hash64::from_bytes(obligations.finalize().into())});
        use kaspa_consensus_core::muhash::MuHashExtensions;
        let mut multiset = kaspa_muhash::MuHash::new();
        for (outpoint, entry) in &rows {
            multiset.add_utxo(outpoint, entry);
        }
        let digest = Hash64::from_bytes(Sha3_512::digest(borsh::to_vec(&rows).unwrap()).into());
        serde_json::json!({
            "sourceTip": common_parent, "stage": stage, "economic": economic, "inventory": inventory, "courtCollections":courts, "gateCLots":gate_c_lots, "seededMarket":seeded_market, "retirements":retirements, "tip": tip, "pruningPoint": point, "stateRoot": left.state_root(),
            "utxoRows": rows.len(), "allUtxoRowsSha3_512": digest, "multiset": multiset.finalize(),
            "retention": retention, "archiveJournal": market_journal_usage(&archive), "prunedJournal": market_journal_usage(&receiver),
        })
    };
    let emit = |mut points: Vec<serde_json::Value>| {
        let mut first = points.remove(0);
        let mut journals = vec![first["prunedJournal"].clone()];
        for mut next in points {
            journals.push(next["prunedJournal"].clone());
            // File statistics can move independently while compaction is running.
            for field in ["prunedJournal", "archiveJournal"] {
                next[field] = first[field].clone();
            }
            assert_eq!(first, next, "independently restored ledgers disagree");
        }
        first["prunedReplicaCount"] = serde_json::json!(journals.len());
        first["prunedReplicaJournals"] = serde_json::json!(journals);
        eprintln!("launch economy {first}");
    };
    let roles: &[&str] = if external && cfg.params.private_paid_qf1_fast() { &["pruned", "pruned-2"] } else { &["pruned"] };
    storage_boundary("ibd-start");
    let mut fresh = Vec::new();
    for &role in roles {
        let (peer, notifications) = start(role, &pruned, true, false);
        let original = peer.factory.retained_fixture_active_directory_v1();
        connect(&peer).await;
        converge(&peer, initial_tip).await;
        let imported = peer.factory.retained_fixture_active_directory_v1();
        assert_ne!(original, imported);
        assert!(peer.reset.0.load(Ordering::Relaxed) > 0);
        fresh.push((role, peer, notifications, imported));
    }
    storage_boundary("ibd-end");
    emit(fresh.iter().map(|(_, peer, _, _)| compare(peer, initial_tip, true, "fresh-ibd")).collect());
    let held_capture = if external && let Some(manifest) = std::env::var_os("MISAKA_PRIVATE_PAID_MATERIALS") {
        assert!(retirement.is_none());
        Some(paid_material_gc::measure(&source, &fresh[0].1, &dir.path().join("pruned"), cfg, manifest.as_ref()).await)
    } else {
        None
    };
    storage_boundary("compaction-start");
    for (_, peer, _, _) in &fresh {
        let active = peer.factory.retained_fixture_active_consensus_v1();
        active.virtual_processor.db.flush().unwrap();
        active.virtual_processor.db.compact_range::<&[u8], &[u8]>(None, None);
    }
    storage_boundary("compaction-end");
    let mut cold = Vec::new();
    for (role, peer, _notifications, imported) in fresh {
        peer.stop().await;
        let (peer, notifications) = start(role, &pruned, false, true);
        assert_eq!(peer.factory.retained_fixture_active_directory_v1(), imported);
        cold.push((peer, notifications));
    }
    emit(cold.iter().map(|(peer, _)| compare(peer, initial_tip, true, "cold-reopen")).collect());
    if let Some(held) = &held_capture {
        held.check(&cold[0].0, cfg, "cold-reopen");
    }
    for (peer, _) in &cold {
        connect(peer).await;
    }
    let economic_block = if let Some(block) = transition {
        block
    } else {
        let first = launch_heartbeat_blocks(&archive, &clock, step, 0xca00, 1, pow).await.pop().unwrap();
        for (peer, _) in &cold {
            converge(peer, first.hash()).await;
        }
        first
    };
    let branch_a = economic_block.hash();
    // Produce both continuations independently on the same accepted prefix.
    let (alternative, _alternative_notifications) = start("fork", cfg, false, false);
    let alt = alternative.factory.retained_fixture_active_consensus_v1();
    if let Some(open) = &opening_block {
        alt.validate_and_insert_block(open.clone()).virtual_state_task.await.unwrap();
    }
    let b = launch_heartbeat_blocks(&alt, &clock, step, 0xb100, 2, pow).await;
    drop(alt);
    alternative.stop().await;
    let (continued, _continued_notifications) = start("continued", cfg, false, false);
    let miner = continued.factory.retained_fixture_active_consensus_v1();
    if let Some(open) = opening_block {
        miner.validate_and_insert_block(open).virtual_state_task.await.unwrap();
    }
    miner.validate_and_insert_block(economic_block).virtual_state_task.await.unwrap();
    let a = launch_heartbeat_blocks(&miner, &clock, step, 0xa100, 2, pow).await;
    drop(miner);
    continued.stop().await;
    let mut prior = branch_a;
    for (suffix, on_a, stage) in [(b, false, "rollback"), (a, true, "reapply")] {
        let end = suffix.last().unwrap().hash();
        for block in suffix {
            archive.validate_and_insert_block(block).virtual_state_task.await.unwrap();
        }
        assert_eq!(archive.get_sink(), end);
        let mut points = Vec::new();
        for (peer, _) in &cold {
            converge(peer, end).await;
            let receiver = peer.factory.retained_fixture_active_consensus_v1();
            let path = receiver.get_virtual_chain_from_block(prior, None).unwrap();
            assert!(path.removed.contains(&prior) && path.added.contains(&end));
            points.push(compare(peer, end, on_a, stage));
        }
        emit(points);
        if let Some(held) = &held_capture {
            held.check(&cold[0].0, cfg, stage);
        }
        prior = end;
    }
    for (peer, _notifications) in cold {
        peer.stop().await;
    }
    drop(archive);
    source.stop().await;
}

/// All identities come from a settled v9 archival peer from Step 3 or Step 5. Only the lab copy
/// prepared under the scratch volume lease can be opened for writing here.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoppedLaunchLedger {
    version: u8,
    profile: String,
    salt: String,
    tb1_directory: std::path::PathBuf,
    genesis: Hash64,
    consensus_params_id: String,
    tip: Hash64,
    state_root: Hash64,
    claim: Hash64,
    award_block: Hash64,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a stopped paid archival ledger and a scratch volume reservation"]
async fn stopped_paid_launch_ledger_pruned_wire() {
    use kaspa_consensus_core::config::drill::{PalwDrillSaltV1, palw_t12_drill_genesis_utxos_v1};
    let probe = PathBuf::from(std::env::var_os("MISAKA_PRIVATE_MARKET_PROBE").expect("use the volume sampler"));
    let scratch = probe.parent().unwrap();
    let handoff: StoppedLaunchLedger = serde_json::from_slice(&std::fs::read(scratch.join("launch-input.json")).unwrap()).unwrap();
    assert_eq!(handoff.version, 1);
    let extension = std::env::var("MISAKA_PRIVATE_RETIRE_AUX_MODEL").ok().map(|s| s.parse::<Hash64>().unwrap());
    let salt = PalwDrillSaltV1::from_hex(&handoff.salt).unwrap();
    let params = kaspad_lib::private_integration::private_paid_qf1_config_params(&salt, &handoff.tb1_directory).unwrap();
    assert_eq!(handoff.profile, if params.private_paid_qf1_fast() { "fow1-paid-qf1-fast-v1" } else { "fow1-paid-qf1-v1" });
    assert_eq!(params.genesis.hash, handoff.genesis);
    assert_eq!(params.consensus_params_id().to_string(), handoff.consensus_params_id);
    assert!(!params.skip_proof_of_work);
    let premine = palw_t12_drill_genesis_utxos_v1(&salt).into_iter().collect::<Vec<_>>();
    let mut cfg = Config::new(params);
    cfg.is_archival = true;
    cfg.palw_drill_genesis_salt = Some(salt);
    let mut reopen = cfg.clone();
    reopen.process_genesis = false;
    let db = ConnBuilder::default()
        .with_files_limit(40)
        .with_db_path(scratch.join("stopped-input"))
        .with_create_if_missing(false)
        .build()
        .unwrap();
    let (tx, _rx) = async_channel::unbounded();
    let prefix = TestConsensus::with_db(db, &reopen, tx);
    assert_eq!(prefix.get_sink(), handoff.tip);
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        panic!("expected the private paid PALW profile")
    };
    let tip = handoff.tip;
    let state = selected_launch_state(&prefix, &bundle.state, tip);
    assert_eq!(state.state_root(), handoff.state_root);
    let original_award = prefix.get_block(handoff.award_block).unwrap();
    assert_eq!(original_award.hash(), handoff.award_block);
    let reference = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::from_transactions(
        original_award.transactions.iter(),
    )
    .unwrap();
    assert_eq!(reference.claim, handoff.claim);
    assert!(prefix.is_chain_ancestor_of(handoff.award_block, tip).unwrap());
    // Require archived bodies strictly below the actual pruning point.
    let point = prefix.pruning_point();
    assert_ne!(point, handoff.genesis);
    let old = prefix.get_header(point).unwrap().direct_parents()[0];
    assert_eq!(prefix.get_block(old).unwrap().hash(), old);
    let read = |state: &PalwChainStateV2, _on_a: bool| {
        let receipt = state
            .moe3_terminal_award(handoff.claim, &reference.attempt)
            .expect("the restored claim, source, work and attempt must name the same award");
        assert_eq!(receipt.reservation, reference.reservation);
        assert!(reference.check_parent_unspent(state).is_err());
        receipt.check_conservation().unwrap();
        assert_eq!(receipt.block, handoff.award_block);
        assert!(receipt.market_terminal.is_some() && receipt.lp_atoms > 0 && receipt.miner_atoms > 0);
        assert!(state.moe3_work_consumed(receipt.work));
        serde_json::json!({"claim":handoff.claim, "awardBlock":receipt.block, "work":receipt.work, "model":receipt.model,
            "reservation":receipt.reservation, "marketTerminal":receipt.market_terminal,
            "lpAtoms":receipt.lp_atoms.to_string(), "minerAtoms":receipt.miner_atoms.to_string()})
    };
    read(&state, true);
    let EconomicInventory { rows: inventory, courts, gate_c_lots, seeded_market, retirements } = economic_inventory(&state);
    eprintln!(
        "launch source {}",
        serde_json::json!({"tip":tip, "stateRoot":state.state_root(),
        "inventory":inventory, "courtCollections":courts, "gateCLots":gate_c_lots, "seededMarket":seeded_market, "retirements":retirements, "scratchRetiredModel":extension})
    );
    let awarded = state.moe3_award_receipt(handoff.claim).unwrap().model;
    // Rotate the reopened scratch state across the actual award, not only
    // across descendants which already contain its one-use rows on both forks.
    // Keep hashes in memory; retrieve one existing journal per transition.
    let mut cursor = state;
    let mut suffix = Vec::new();
    loop {
        let point = *cursor.last_point().unwrap();
        let (root, delta) = prefix.storage.palw_state_v2_store.read().delta_of(point.block).unwrap();
        assert_eq!((root, delta.point), (cursor.state_root(), point));
        suffix.push(point.block);
        let before = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&cursor, &delta, &bundle.state).unwrap();
        if point.block == handoff.award_block {
            let paid = cursor.moe3_award_receipt(reference.claim).unwrap();
            assert_eq!(before.last_point().unwrap().block, paid.source);
            assert!(
                before.moe3_award_receipt(reference.claim).is_none()
                    && !before.moe3_work_consumed(paid.work)
                    && !before.moe3_attempt_consumed(&reference.attempt)
            );
            assert!(reference.check_parent_unspent(&before).is_ok());
            assert!(reference.check_parent_reservation(&before, point.daa_score).is_ok());
            assert!(reference.check_parent_unspent(&cursor).is_err());
            assert!(reference.check_parent_reservation(&cursor, point.daa_score).is_err());
            let alias = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference {
                claim: paid.source,
                ..reference
            };
            assert_ne!(alias.claim, reference.claim);
            assert!(cursor.moe3_award_receipt(alias.claim).is_none() && alias.check_parent_unspent(&cursor).is_err());
            assert!(kaspa_consensus_core::palw_state_v2::apply_delta_v2(&cursor, &delta, &bundle.state).is_err());
            cursor = before;
            break;
        }
        assert!(before.last_point().unwrap().blue_score < point.blue_score);
        cursor = before;
    }
    for hash in suffix.iter().rev() {
        let (expected, delta) = prefix.storage.palw_state_v2_store.read().delta_of(*hash).unwrap();
        cursor = kaspa_consensus_core::palw_state_v2::apply_delta_v2(&cursor, &delta, &bundle.state).unwrap();
        assert_eq!(cursor.state_root(), expected);
    }
    assert_eq!(cursor.state_root(), handoff.state_root);
    read(&cursor, true);
    eprintln!("settled award rollback/replay award={} originalTip={} transitions={}", handoff.award_block, tip, suffix.len());
    drop(cursor);
    let retirement = extension.map(|m| (m, awarded, handoff.tb1_directory.as_path()));
    compare_launch_ledger(&prefix, &cfg, &premine, None, retirement, read).await;
}
