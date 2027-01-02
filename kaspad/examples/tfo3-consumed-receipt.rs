//! Recheck a selected, signed private receipt against its later committed spend ledger.
#[path = "tfo3-consumed-receipt/award_settlement.rs"]
mod award_settlement;
#[path = "tfo3-consumed-receipt/frontier_path.rs"]
mod frontier_path;
#[path = "tfo3-consumed-receipt/retained_dag.rs"]
mod retained_dag;
#[path = "tfo3-consumed-receipt/storage_window.rs"]
mod storage_window;
#[path = "tfo3-consumed-receipt/virtual_utxo_compare.rs"]
mod virtual_utxo_compare;

use kaspa_consensus_core::{
    Hash64,
    config::drill::PalwDrillSaltV1,
    hashing::header::{hash, pre_pow_hash_64},
    header::Header,
    palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1,
    palw_fp_admission_v3::{PalwFpAdmissionV3Error, check_palw_receipt_spend_admission_v4},
    palw_fp_beacon_v3::{PalwChainBlockFactV3, derive_beacon_fact_to_genesis_v3, derive_beacon_fact_v3},
    palw_freeprompt_v3::{PalwReceiptSpendEnvelopeV3, fp_draw_slot_v3, fp_quantum_ticket_v3},
    palw_mode_v2::PalwConsensusMode,
    palw_rfc0018_v1::palw_fp_receipt_clock_v2,
    palw_security_certification_v1::{
        PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1, certification_claim_key_v1, palw_certification_id_v1,
    },
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2, PalwClaimPhaseV2, PalwClaimSourceV2, PalwFpPricingV1, PalwStateCarriageV2,
        PalwStateParamsV2, palw_fp_quantum_receipt_target_v1,
    },
};
use kaspa_rpc_core::RpcHeader;
use kaspad_lib::private_integration::PrivateProtectedClaimProfileV3;
use serde::Deserialize;
use serde_json::json;
use std::{
    error::Error,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capture {
    policy: PathBuf,
    salt: String,
    genesis: Hash64,
    consensus_params_id: String,
    claim: Hash64,
    receipt: RpcHeader,
    award_parent_root: Hash64,
    payment_child: Option<RpcHeader>,
    award_applied_root: Option<Hash64>,
    subsidy: u64,
    payout_accepted_daa: u64,
    root: Hash64,
    state_point: Hash64,
    ancestors: Vec<Ancestor>,
}
#[derive(Deserialize)]
struct Ancestor {
    block: Hash64,
    daa: u64,
    algo: u8,
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("private audit input exceeds its bound".into());
    }
    Ok(bytes)
}

/// Identify the retained attempt behind the state's actual settlement frontier.
/// Stored Gate C clocks at the selected point, including an undrawn Final.
/// An old or damaged row must not look like a claim still waiting to be committed.
fn certification_progress(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim: &Hash64,
) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    use kaspa_consensus_core::palw_security_certification_v1::{
        PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1, certification_claim_key_v1, palw_certification_id_v1,
    };
    let key = certification_claim_key_v1(&palw_certification_id_v1(claim));
    let Some(bytes) = state.kernel_route_state_v1().and_then(|route| route.aux.get(&(PALW_SECURITY_CERTIFICATION_TABLE_V1, key)))
    else {
        return Ok(None);
    };
    let row: PalwClaimCertificationRowV1 = borsh::from_slice(bytes)?;
    let policy = &params.rfc0018_v1().ok_or("certification row without RFC-0018 parameters")?.certification;
    let required_span = row.committed_span.saturating_add(policy.anchor_delay_spans.max(1));
    Ok(Some(json!({
        "finalDaa":row.final_daa, "committedDaa":row.committed_daa, "committedSpan":row.committed_span,
        "currentAnchorSpan":state.round_seed_anchor().map(|a|a.span), "requiredAnchorSpan":required_span,
        "certifyByDaa":row.committed_daa.saturating_add(policy.certify_by_daa),
        "drawnDaa":row.anchor.map(|_|row.drawn_daa), "attestationDeadlineDaa":row.anchor.map(|_|row.deadline_daa),
        "drawnPositions":row.draws.len(), "attestations":row.attestations.len(), "outcomeDaa":row.outcome.map(|(_,daa)|daa)
    })))
}

fn frontier_attempt_ids<'a>(state: &'a PalwChainStateV2, params: &'a PalwStateParamsV2) -> impl Iterator<Item = Hash64> + 'a {
    let (blue_score, block) = state.safe_frontier();
    state.claims_iter().filter_map(move |(id, claim)| {
        (matches!(claim.phase, PalwClaimPhaseV2::Final { .. })
            && claim.accepted_block == block
            && claim.accepted_blue_score == blue_score
            && matches!(claim.source, PalwClaimSourceV2::Attempt)
            && kaspa_consensus_core::palw_rfc0018_v1::palw_gate_c_advances_frontier_v1(params, state, id, claim))
        .then_some(*id)
    })
}

fn frontier_attempt(state: &PalwChainStateV2, params: &PalwStateParamsV2) -> Option<serde_json::Value> {
    let id = frontier_attempt_ids(state, params).next()?;
    let claim = state.claim(&id)?;
    let PalwClaimPhaseV2::Final { final_daa } = claim.phase else { return None };
    let certified_daa = kaspa_consensus_core::palw_security_certification_v1::palw_claim_certified_daa_v1(state, &id);
    Some(json!({"block":claim.accepted_block,"claim":id,"blueScore":claim.accepted_blue_score,"acceptedDaa":claim.accepted_daa,
                "finalDaa":final_daa,"certifiedDaa":certified_daa}))
}

fn worker_carve(
    params: &kaspa_consensus_core::config::params::Params,
    state: &PalwStateParamsV2,
    earning_daa: u64,
    subsidy: u64,
) -> Result<u64, Box<dyn Error>> {
    let schedule = if params.palw_dns_retired_at(earning_daa) {
        Some(kaspa_consensus_core::palw_reward_v2::PalwRewardParamsV2::new(
            kaspa_consensus_core::palw_native_settlement_v1::NATIVE_ESCROW_PERMILLE_V1,
        )?)
    } else {
        kaspa_consensus_core::config::params::palw_overlay_escrow_carve_at_v1(params.palw_overlay_carve, earning_daa, earning_daa)
    };
    Ok(state.worker_carve_at(subsidy, schedule))
}

/// Read the selected chain's own journal backward. The old counter rows at a
/// boundary are the closed epoch's census even if a class first produces in
/// the new epoch at that very block.
fn difficulty_history(
    store: &kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store,
    headers: &kaspa_consensus::model::stores::headers::DbHeadersStore,
    ghostdag: &kaspa_consensus::model::stores::ghostdag::DbGhostdagStore,
    image: &PalwStateCarriageV2,
    epoch_length: u64,
    seeded_by_daa: Option<u64>,
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    use kaspa_consensus_core::{palw_freeprompt_v3::fp_pooled_receipt_key_v1, palw_state_v2::PalwDeltaEntryV2};
    let key = fp_pooled_receipt_key_v1();
    let mut work = image.work_target;
    let mut pooled = image.receipt_targets.get(&key).map(|row| row.target);
    let mut attempts = image.epoch_counters.clone();
    let mut receipts = image.receipt_epoch_counters.clone();
    use kaspa_consensus::model::stores::{ghostdag::GhostdagStoreReader, headers::HeaderStoreReader};
    use kaspa_consensus_core::pow_layer0::POW_ALGO_ID_HEARTBEAT_V1;
    let mut header = headers.get_header(image.last_point.ok_or("missing applied point")?.block)?;
    let mut history = Vec::new();
    for _ in 0..20_000 {
        if header.daa_score == 0 {
            history.reverse();
            return Ok(history);
        }
        let dag = ghostdag.get_data(header.hash)?;
        let selected_parent = dag.selected_parent;
        let parent_header = headers.get_header(selected_parent)?;
        let closed = parent_header.daa_score / epoch_length;
        let boundary = header.daa_score / epoch_length != closed;
        // After a retained compute commitment the pooled row is already seeded.
        // Within an epoch only an own or merged attempt/receipt can change
        // either census. Include every merge colour and the selected parent.
        if !boundary
            && seeded_by_daa.is_some_and(|daa| parent_header.daa_score > daa)
            && header.pow_algo_id == POW_ALGO_ID_HEARTBEAT_V1
        {
            let mut heartbeat_only = true;
            for member in dag.mergeset_blues.iter().chain(dag.mergeset_reds.iter()) {
                if headers.get_header(*member)?.pow_algo_id != POW_ALGO_ID_HEARTBEAT_V1 {
                    heartbeat_only = false;
                    break;
                }
            }
            if heartbeat_only {
                header = parent_header;
                continue;
            }
        }
        let (_, delta) = store.delta_of(header.hash)?;
        let point = delta.point;
        if point.block != header.hash || point.daa_score != header.daa_score {
            return Err("journal point mismatch".into());
        }
        let after = pooled;
        let work_after = work;
        let mut parent = None;
        for entry in delta.entries.iter().rev() {
            match entry {
                PalwDeltaEntryV2::LastPoint { old, .. } => parent = *old,
                PalwDeltaEntryV2::WorkTarget { old, .. } => work = *old,
                PalwDeltaEntryV2::ReceiptTarget { key: id, old, .. } if *id == key => pooled = old.as_ref().map(|row| row.target),
                PalwDeltaEntryV2::Epoch { key, old, .. } | PalwDeltaEntryV2::ReceiptEpoch { key, old, .. } => {
                    let rows = if matches!(entry, PalwDeltaEntryV2::Epoch { .. }) { &mut attempts } else { &mut receipts };
                    if let Some(row) = old {
                        rows.insert(*key, row.clone());
                    } else {
                        rows.remove(key);
                    }
                }
                _ => {}
            }
        }
        let previous = parent.ok_or("missing parent journal point")?;
        if previous.block != selected_parent {
            return Err("journal ancestry differs from GHOSTDAG".into());
        }
        if boundary {
            let count = |rows: &std::collections::BTreeMap<_, kaspa_consensus_core::palw_state_v2::PalwEpochCounterV2>| {
                rows.values().filter(|r| r.epoch_index == closed).map(|r| u128::from(r.produced_blocks)).sum::<u128>()
            };
            history.push(json!({"closedEpoch":closed,"boundaryDaa":point.daa_score,"boundaryBlock":point.block,
                "attempts":count(&attempts),"receipts":count(&receipts),"pooledBefore":pooled.map(|x|x.to_string()),
                "pooledAfter":after.map(|x|x.to_string()),"workBefore":work.map(|w|w.work.to_string()),
                "floorBefore":work.map(|w|w.floor.to_string()),"workAfter":work_after.map(|w|w.work.to_string()),
                "floorAfter":work_after.map(|w|w.floor.to_string())}));
        }
        header = parent_header;
    }
    Err("selected journal exceeds private diagnostic block limit".into())
}

enum ColdRead {
    Journal,
    Pricing,
    History,
    SignedDraw,
    Settlement(u64),
    AwardSettlement(Hash64),
    AwardTransition(Hash64),
    Retention(Hash64),
    StorageWindow(usize),
    PaidStorageWindow(usize, Option<Hash64>),
    PaidCarriage { tip: Hash64, state_root: Hash64 },
    RecoverAncestor(PathBuf),
    FrontierPath,
    ProducedAttempt(Hash64),
    LeadRoom(Hash64, Hash64, u64),
}

/// Exercise the native reorg journal on a cold snapshot, using the payment child's
/// applied carriage for a historical award or the database tip for a short preflight.
fn replay_cold_journal(args: &[std::ffi::OsString], mode: ColdRead) -> Result<(), Box<dyn Error>> {
    let history = matches!(mode, ColdRead::History);
    use kaspa_consensus::model::stores::{
        headers::{DbHeadersStore, HeaderStoreReader},
        palw_state_v2::DbPalwStateV2Store,
    };
    use kaspa_consensus_core::{
        palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
        palw_state_v2::{apply_delta_v2, revert_delta_v2},
    };
    use kaspa_database::prelude::{CachePolicy::Empty, DB};
    use std::sync::Arc;

    let [database, policy, salt, image @ ..] = args else { return Err("expected DB POLICY SALT [APPLIED.borsh]".into()) };
    let salt = salt.to_str().ok_or("invalid salt")?.parse()?;
    let params = if matches!(mode, ColdRead::PaidStorageWindow(..) | ColdRead::PaidCarriage { .. }) {
        kaspad_lib::private_integration::private_paid_qf1_config_params(&salt, Path::new(policy))?
    } else {
        let params = PrivateProtectedClaimProfileV3::read(Path::new(policy))?.params_v3(&salt)?;
        if !params.has_tfo3_model_genesis() {
            return Err("expected private TFO3 genesis".into());
        }
        params
    };
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW rules".into()) };
    let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
    let mut options = rocksdb::Options::default();
    if history || matches!(mode, ColdRead::RecoverAncestor(_)) {
        let mut table = rocksdb::BlockBasedOptions::default();
        table.set_block_cache(&rocksdb::Cache::new_lru_cache(256 << 20));
        options.set_block_based_table_factory(&table);
    }
    options.set_max_open_files(32);
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, database, false)?;
    let db = Arc::new(DB::new(inner, guard));
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    headers.get_header(params.genesis.hash)?;
    let store = DbPalwStateV2Store::new(db.clone(), Empty);
    let (signing, image) = if matches!(mode, ColdRead::SignedDraw) {
        let [claim, seed] = image else { return Err("expected cold draw CLAIM PRIVATE-DEVNET-SEED".into()) };
        (Some((claim, seed)), &image[..0])
    } else {
        (None, image)
    };
    let bytes = match image {
        [] => store.tip_record()?.ok_or("missing cold tip")?.carriage_borsh,
        [path] => bounded(path.as_ref(), 64 << 20)?,
        _ => return Err("supply at most one applied carriage".into()),
    };
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bytes)?;
    let point = carriage.last_point.ok_or("missing applied point")?;
    let header = headers.get_header(point.block)?;
    let (root, delta) = store.delta_of(point.block)?;
    if delta.point != point || hash(&header) != point.block || header.daa_score != point.daa_score {
        return Err("journal and applied carriage disagree on block identity".into());
    }
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let work = carriage.work_target;
    let applied = carriage.into_state_v3(&bundle.state, Some(root), weightless, params.palw_canonical_work_daa())?;
    if let ColdRead::PaidCarriage { tip, state_root } = mode {
        use std::io::Write;
        if point.block != tip || root != state_root || bytes.len() > (64 << 20) {
            return Err("stopped paid carriage differs from requested cut or exceeds reader budget".into());
        }
        std::io::stdout().lock().write_all(&bytes)?;
        return Ok(());
    }
    if let ColdRead::RecoverAncestor(reference) = mode {
        use kaspa_consensus::model::stores::ghostdag::{DbGhostdagStore, GhostdagStoreReader};

        let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
        let mut options = rocksdb::Options::default();
        options.set_max_open_files(32);
        let reference_db = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, reference, false)?;
        let original = DbPalwStateV2Store::new(Arc::new(DB::new(reference_db, guard)), Empty)
            .tip_record()?
            .ok_or("reference database has no PALW tip")?;
        let ghosts = DbGhostdagStore::new(db, 0, Empty, Empty);
        let target = headers.get_header(original.block)?;
        let mut state = applied;
        let mut cursor = point;
        let mut reverted = 0u64;
        while cursor.block != original.block {
            if cursor.blue_score <= target.blue_score {
                return Err("reference tip is outside the successor selected chain".into());
            }
            let parent = ghosts.get_selected_parent(cursor.block)?;
            let (stored_root, delta) = store.delta_of(cursor.block)?;
            if delta.point != cursor || stored_root != state.state_root() {
                return Err("historical journal does not match the reconstructed state".into());
            }
            state = revert_delta_v2(&state, &delta, &bundle.state)?;
            let prior = state.last_point().ok_or("reached genesis before reference tip")?;
            if prior.block != parent || prior.blue_score >= cursor.blue_score {
                return Err("rollback left the selected-parent chain".into());
            }
            cursor = *prior;
            reverted += 1;
            if reverted % 64 == 0 {
                eprintln!("reverted {reverted} selected-chain blocks to DAA {}", cursor.daa_score);
            }
        }
        if reverted == 0
            || state.state_root() != original.state_root
            || store.state_root_of(cursor.block)? != original.state_root
            || borsh::to_vec(&PalwStateCarriageV2::from_state(&state))? != original.carriage_borsh
        {
            return Err("historical reconstruction differs from reference tip or has no suffix".into());
        }
        println!(
            "{}",
            json!({"successorDaa":point.daa_score,"referenceBlock":cursor.block,"referenceDaa":cursor.daa_score,
            "stateRoot":original.state_root,"identicalCarriageBytes":original.carriage_borsh.len(),"revertedBlocks":reverted})
        );
        return Ok(());
    }
    if let ColdRead::LeadRoom(class, artifact, daa) = mode {
        let owned = params.palw_artifact_root_ownership_at(daa);
        let model = applied.artifact_line_of_root(&class, &artifact, owned).unwrap_or(class);
        let mirror = bundle.state.bond_budget().ok_or("missing accounting mirror")?;
        let budget = applied.bond_budget().ok_or("missing applied budget")?;
        let room = mirror.allocation_at(daa).and_then(|policy| budget.model_block_room_v1(policy, &model, daa));
        let result = kaspa_consensus_core::palw_producer_v2::palw_lead_model_opportunity_v1(
            &applied,
            &bundle.state,
            &class,
            &artifact,
            owned,
            daa,
        );
        println!(
            "{}",
            json!({"sink":point.block,"sinkDaa":point.daa_score,"candidateDaa":daa,"model":model,
             "availableUnits":room,"refusal":result.err().map(|e|e.to_string())})
        );
        return Ok(());
    }
    if let ColdRead::ProducedAttempt(block) = mode {
        use kaspa_consensus::model::stores::selected_chain::{DbSelectedChainStore, SelectedChainStoreReader};
        use kaspa_database::prelude::StoreError;
        let chain = DbSelectedChainStore::new(db.clone(), Empty);
        let selected_index = match chain.get_by_hash(block) {
            Ok(index) => Some(index),
            Err(StoreError::KeyNotFound(_)) => None,
            Err(error) => return Err(error.into()),
        };
        let work_header = headers.get_header(block)?;
        if hash(&work_header) != block {
            return Err("attempt block hash mismatch".into());
        }
        let attempt = kaspa_consensus_core::palw_attempt_material_v3::native_attempt_base_v3(&work_header.palw_commitment)?;
        let id = kaspa_consensus_core::palw_attempt_v2::attempt_id_v2(&attempt.attempt);
        let row = applied.claim(&id);
        println!(
            "{}",
            json!({"sink":point.block,"sinkDaa":point.daa_score,"block":block,"blockDaa":work_header.daa_score,"class":attempt.attempt.class_id,"artifact":attempt.attempt.artifact_root,
            "selectedIndex":selected_index,"hasDelta":store.has_delta(block)?,"claim":id,
            "acceptedBlock":row.map(|c|c.accepted_block),"acceptedDaa":row.map(|c|c.accepted_daa),
            "phase":row.map(|c|format!("{:?}",c.phase))})
        );
        return Ok(());
    }
    if matches!(mode, ColdRead::FrontierPath) {
        println!("{}", frontier_path::trace(db, &headers, &store, &applied, &bundle.state, point)?);
        return Ok(());
    }
    if let ColdRead::PaidStorageWindow(blocks, end) = mode {
        let (selected, walk) = award_settlement::at_selected(db.clone(), &store, &bundle.state, applied, end)?;
        let tip = selected.last_point().ok_or("missing selected PALW point")?;
        let pending = selected.claims_iter().filter(|(_, claim)| !claim.phase.is_terminal()).count();
        let sample = storage_window::measure(db, &store, &headers, *tip, blocks, pending)?;
        println!("{}", json!({"genesis":params.genesis.hash,"journalWalk":walk,"sample":sample}));
        return Ok(());
    }
    if let ColdRead::StorageWindow(blocks) = mode {
        let pending = applied.claims_iter().filter(|(_, claim)| !claim.phase.is_terminal()).count();
        println!("{}", storage_window::measure(db, &store, &headers, point, blocks, pending)?);
        return Ok(());
    }
    if let ColdRead::Retention(id) = mode {
        use kaspa_consensus::model::stores::pruning::{DbPruningStore, PruningStoreReader};
        let pruning = DbPruningStore::new(db.clone());
        let (pruning_point, pruning_index) = pruning.pruning_point_and_index()?;
        let row = applied.claim(&id);
        println!(
            "{}",
            json!({
                "block": point.block, "daa": point.daa_score, "stateRoot": root, "claim": id,
                "claimPresent": row.is_some(), "openCourts": applied.open_courts_of(&id),
                "openDaSessions": applied.da_sessions_of(&id).count(),
                "pruningPoint": pruning_point, "pruningPointIndex": pruning_index,
                "pruningPointDaa": headers.get_header(pruning_point)?.daa_score,
                "pruningProgressCeilingBlueScore": kaspa_consensus_core::palw_security_certification_v1::checked_pruning_progress_ceiling_v1(&applied, &bundle.state)?,
                "retentionRoot": pruning.retention_period_root()?, "retentionCheckpoint": pruning.retention_checkpoint()?,
                "gateC": row.map(|row| kaspa_consensus_core::palw_security_certification_v1::palw_claim_certification_status_v1(
                    &applied, &bundle.state, &id, row)),
                "captureOwed": kaspa_consensus_core::palw_da_rcore_v1::palw_capture_owed_v1(&applied, &params, id, point.daa_score)
            })
        );
        return Ok(());
    }
    if let ColdRead::AwardTransition(receipt) = mode {
        let (selected, walk) = award_settlement::at_selected(db.clone(), &store, &bundle.state, applied, None)?;
        let report = award_settlement::transition(db, &store, &headers, &params, &bundle.state, selected, receipt)?;
        println!("{}", json!({"journalWalk":walk, "transition":report}));
        return Ok(());
    }
    if matches!(mode, ColdRead::Settlement(_) | ColdRead::AwardSettlement(_)) {
        let (applied, accepted, audit) = match mode {
            ColdRead::Settlement(accepted) => (applied, accepted, None),
            ColdRead::AwardSettlement(receipt) => {
                let (state, walk) = award_settlement::at_selected(db.clone(), &store, &bundle.state, applied, None)?;
                let selected = state.last_point().ok_or("missing selected PALW point")?;
                if params.palw_dns_retirement.is_some_and(|r| r.activation.is_active(selected.daa_score)) {
                    return Err("this cold S3 audit requires pre-retirement settlement rules".into());
                }
                let (accepted, award) = award_settlement::read(db, &params, &headers, selected.block, receipt)?;
                (state, accepted, Some((award, walk)))
            }
            _ => unreachable!(),
        };
        let point = applied.last_point().ok_or("missing selected PALW point")?;
        let frontier = applied.safe_frontier().1;
        let frontier_daa = if frontier == Hash64::default() { None } else { Some(headers.get_header(frontier)?.daa_score) };
        let settlement = kaspa_consensus_core::palw_settlement_v1::palw_settlement_v1(&applied, &bundle.state, frontier_daa, accepted)
            .ok_or("cannot date settlement frontier")?;
        if !settlement.at_selected_sink(point.block, headers.get_daa_score(point.block)?, params.genesis.hash) {
            return Err("settlement does not match the audited block and DAA".into());
        }
        let mut attempts = Vec::new();
        for (id, claim) in applied.claims_iter() {
            if claim.accepted_daa < accepted || !matches!(claim.source, PalwClaimSourceV2::Attempt) {
                continue;
            }
            let next = point.daa_score.saturating_add(1);
            let clock = kaspa_consensus_core::palw_user_views_v1::PalwUserViewClockV1 { next_daa: next, ..Default::default() };
            let detail = kaspa_consensus_core::palw_user_views_v1::palw_claim_detail_json_v1(
                &applied,
                &bundle.state,
                id,
                &clock,
                Some(bundle.panel.anchor_delay()),
            )
            .ok_or("missing covering attempt")?;
            let lifecycle =
                kaspa_consensus_core::palw_user_status_v1::palw_claim_lifecycle_json_v1(&applied, &bundle.state, id, &clock)
                    .ok_or("missing covering attempt lifecycle")?;
            let seed = params.palw_execution_lane_at(next).and_then(|lane| {
                kaspa_consensus_core::palw_user_views_v1::palw_g14_panel_seed_view_v1(
                    &applied,
                    &bundle.state,
                    id,
                    lane.schedule_span_daa_at(next),
                    next,
                )
            });
            attempts.push(json!({"claimLifecycle":lifecycle, "certificationProgress":certification_progress(&applied, &bundle.state, id)?, "g14PanelSeed": seed, "claim": detail["claim"], "gateCGoverns": detail["gateCGoverns"], "bindBackstopDaa": detail["bindBackstopDaa"]}));
        }
        let mut report = json!({"sink":point.block, "stateRoot":applied.state_root(), "sinkDaa":settlement.sink_daa, "acceptedDaa":accepted,
            "settled":settlement.settled, "safeFrontierDaa":settlement.safe_frontier_daa, "depth":settlement.depth,
            "pendingAnchors":settlement.pending, "uncertifiedFinalAnchors":settlement.uncertified_final, "coveringAttempts":attempts});
        if let Some((award, walk)) = audit {
            report["award"] = award;
            report["journalWalk"] = walk;
        }
        println!("{report}");
        return Ok(());
    }
    if let Some((id, seed)) = signing {
        use kaspa_consensus::model::stores::ghostdag::{DbGhostdagStore, GhostdagStoreReader};
        use kaspa_consensus_core::palw_fp_admission_v3::check_palw_receipt_spend_admission_full_v4;
        use kaspa_pq_validator_core::{ValidatorKey, load_validator_seed};
        let id: Hash64 = id.to_str().ok_or("invalid claim id")?.parse()?;
        let claim = applied.claim(&id).ok_or("claim missing from snapshot")?;
        let PalwClaimSourceV2::FreePrompt { quanta, .. } = claim.source else { return Err("not a free-prompt claim".into()) };
        let PalwClaimPhaseV2::Final { final_daa } = claim.phase else { return Err("claim not Final".into()) };
        if !kaspa_consensus_core::palw_rfc0018_v1::palw_gate_c_governs_v1(&bundle.state, claim) {
            return Err("snapshot claim predates Gate C".into());
        }
        let clock = palw_fp_receipt_clock_v2(&bundle.state, &applied, &id, claim, final_daa)?;
        let maturity = bundle.freeprompt.receipt_maturity_daa();
        let window = bundle.freeprompt.receipt_use_window_daa();
        let slot = fp_draw_slot_v3(clock, maturity).ok_or("invalid draw slot")?;
        let k = params.palw_beacon_fold.filter(|f| f.activation.is_active(slot)).map_or(1, |f| f.k);
        let dag = DbGhostdagStore::new(db, 0, Empty, Empty);
        let mut cursor = header.clone();
        let mut facts = Vec::new();
        loop {
            facts.push(PalwChainBlockFactV3 { block: cursor.hash, daa_score: cursor.daa_score, pow_algo_id: cursor.pow_algo_id });
            if cursor.hash == params.genesis.hash
                || (cursor.daa_score < slot && kaspa_consensus_core::pow_layer0::is_palw_attempt_algo_id(cursor.pow_algo_id))
            {
                break;
            }
            if facts.len() >= 20_000 {
                return Err("selected ancestry exceeds fixture bound".into());
            }
            cursor = headers.get_header(dag.get_selected_parent(cursor.hash)?)?;
        }
        let beacon = if cursor.hash == params.genesis.hash {
            derive_beacon_fact_to_genesis_v3(slot, bundle.algorithm_id, k, facts)?
        } else {
            derive_beacon_fact_v3(slot, bundle.algorithm_id, k, facts)?
        };
        let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        let mut pricing = PalwFpPricingV1::of(&bundle.state, params.palw_canonical_work_daa());
        pricing.private_short_award = params.has_tfo3_short_award_genesis();
        let key = ValidatorKey::from_seed(load_validator_seed(seed.to_str().ok_or("invalid seed path")?)?);
        if key.public_key() != applied.bond(&claim.bond).ok_or("executor bond unavailable")?.pubkey.as_slice() {
            return Err("fixture signer differs from accepted executor".into());
        }
        // Detached signing position. No block is submitted or entered in the saved ledger.
        let next_daa = point.daa_score.checked_add(1).ok_or("candidate DAA overflow")?;
        let coinbase = kaspa_consensus::processes::coinbase::CoinbaseManager::new(
            params.coinbase_payload_script_public_key_max_len,
            params.max_coinbase_payload_len,
            params.deflationary_phase_daa_score,
            params.pre_deflationary_phase_base_subsidy,
            params.target_time_per_block_history(),
        );
        let ctx = PalwBlockContextV2 {
            block: point.block,
            blue_score: point.blue_score.checked_add(1).ok_or("candidate blue score overflow")?,
            daa_score: next_daa,
            subsidy: coinbase.calc_block_subsidy(next_daa),
        };
        let pph = pre_pow_hash_64(&header);
        let mut wins = Vec::new();
        let mut losses = Vec::new();
        for q in 0..quanta {
            let env = key.build_fp_receipt_spend_envelope(
                domain,
                pph,
                header.timestamp,
                header.nonce,
                id,
                q,
                claim.bond.0,
                beacon.beacon_block,
            );
            let check = |position: &PalwBlockContextV2| {
                check_palw_receipt_spend_admission_full_v4(
                    &applied,
                    position,
                    domain,
                    pph,
                    header.timestamp,
                    header.nonce,
                    maturity,
                    window,
                    &beacon,
                    &env,
                    palw_staged_verify_mldsa87_v1,
                    Some(&pricing),
                    Some(&bundle.state),
                )
            };
            match check(&ctx) {
                Ok(_) => {
                    let mut expired = ctx;
                    expired.daa_score =
                        beacon.beacon_daa.checked_add(window).and_then(|x| x.checked_add(1)).ok_or("expiry overflow")?;
                    if !matches!(check(&expired), Err(PalwFpAdmissionV3Error::OutsideUseWindow { .. })) {
                        return Err("expired spend admitted".into());
                    }
                    wins.push(q);
                }
                Err(PalwFpAdmissionV3Error::TicketRejected { .. }) => losses.push(q),
                Err(error) => return Err(error.into()),
            }
        }
        let carve = worker_carve(&params, &bundle.state, ctx.daa_score, ctx.subsidy)?;
        println!(
            "{}",
            json!({"mode":"detached signed admission fixture","claim":id,"stateRoot":root,"parent":point.block,"candidateDaa":ctx.daa_score,
            "beacon":beacon.beacon_block,"receiptClock":clock,"wins":wins,"losses":losses,"workerCarve":carve,
            "budgetFits":applied.bond_budget_spend_fits_v1(&bundle.state,&id,ctx.daa_score,||carve)})
        );
        return Ok(());
    }
    if matches!(mode, ColdRead::Pricing | ColdRead::History) {
        use kaspa_consensus_core::palw_freeprompt_v3::{fp_pooled_receipt_key_v1, fp_pooled_target_ceiling_v1};
        let mut pricing = PalwFpPricingV1::of(&bundle.state, params.palw_canonical_work_daa());
        pricing.private_short_award = params.has_tfo3_short_award_genesis();
        let quantum = pricing.network_quantum(&applied);
        let pooled = applied.receipt_target(&fp_pooled_receipt_key_v1()).map(|row| row.target);
        let ceiling = work.map(|w| fp_pooled_target_ceiling_v1(quantum, w.work.max(w.floor)));
        let carve = worker_carve(&params, &bundle.state, point.daa_score, point.subsidy)?;
        let claims: Vec<_> = applied
            .claims_iter()
            .filter_map(|(id, claim)| {
                let PalwClaimSourceV2::FreePrompt { quanta, .. } = claim.source else { return None };
                let target = palw_fp_quantum_receipt_target_v1(&applied, claim, quanta, &pricing);
                let cap = bundle.state.bond_budget().filter(|m| m.active_at(point.daa_score)).map(|m|
                    kaspa_consensus_core::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(&m.policy, claim.reserved));
                let reward_left = applied.bond_budget().and_then(|budget| budget.remaining(id, kaspa_consensus_core::palw_bond_budget_v1::PalwBudgetDimV1::Reward));
                Some(json!({"claim":id,"workerCarveAtPoint":carve,"exportCapDuringHold":cap,"rewardRemaining":reward_left.map(|r|r.to_string()),"phase":format!("{:?}",claim.phase),"pwu":claim.pwu,"quanta":quanta,
                "perQuantum":claim.pwu.checked_div(u64::from(quanta)), "reserveSompi":claim.reserved.to_string(),
                "targetAtPoint":target.map(|t| t.to_string())}))
            })
            .collect();
        let seeded = applied.claims_iter().filter(|(_, c)| pricing.prices_in_compute(c)).map(|(_, c)| c.accepted_daa).min();
        let image = PalwStateCarriageV2::from_state(&applied);
        let census = |rows: &std::collections::BTreeMap<_, kaspa_consensus_core::palw_state_v2::PalwEpochCounterV2>| {
            let mut epochs = std::collections::BTreeMap::<u64, u128>::new();
            for row in rows.values() {
                *epochs.entry(row.epoch_index).or_default() += u128::from(row.produced_blocks);
            }
            epochs
        };
        println!(
            "{}",
            json!({"block":point.block,"daa":point.daa_score,"root":root,"epochLength":bundle.state.epoch_length(),
            "work":work.map(|w| w.work.to_string()),"floor":work.map(|w| w.floor.to_string()),"quantum":quantum.to_string(),
            "pooledTarget":pooled.map(|t|t.to_string()),"pooledCeiling":ceiling.map(|t|t.to_string()),
            "attemptCounterRowsByEpoch":census(&image.epoch_counters),"receiptCounterRowsByEpoch":census(&image.receipt_epoch_counters),
            "claims":claims,"epochHistory":if history { Some(difficulty_history(&store, &headers, &kaspa_consensus::model::stores::ghostdag::DbGhostdagStore::new(db, 0, Empty, Empty), &image, bundle.state.epoch_length(), seeded)?) } else { None }})
        );
        return Ok(());
    }
    let reverted = revert_delta_v2(&applied, &delta, &bundle.state)?;
    let parent = reverted.last_point().ok_or("missing reverted point")?.block;
    let parent_root = reverted.state_root();
    if !header.direct_parents().contains(&parent) || store.state_root_of(parent)? != parent_root {
        return Err("reorg did not restore the recorded parent".into());
    }
    if header.pow_algo_id == 7 && palw_committed_state_root_v2(&reverted, &params) != header.palw_state_root {
        return Err("reverted state differs from the signed PFS3 parent commitment".into());
    }
    let reapplied = apply_delta_v2(&reverted, &delta, &bundle.state)?;
    if reapplied != applied || reapplied.state_root() != root {
        return Err("reapplying the stored delta changed the original award state".into());
    }
    println!(
        "{}",
        json!({"block":point.block,"powAlgoId":header.pow_algo_id,"daa":point.daa_score,"appliedRoot":root,
                         "parent":parent,"revertedRoot":parent_root,"frontierAttempt":frontier_attempt(&applied, &bundle.state),"journalEntries":delta.entries.len(),"fullStateRestored":true})
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--cold-compare-retained-reachability") {
        return retained_dag::compare_reachability(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "--cold-compare-retained-ghostdag") {
        return retained_dag::compare_ghostdag(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "--cold-compare-retained-dag") {
        return retained_dag::compare(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "--cold-recover-utxo-ancestor") {
        return award_settlement::award_utxos::recover_ancestor(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "--compare-virtual-utxos") {
        return virtual_utxo_compare::compare(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "--cold-lead-room") {
        let [_, db, policy, salt, class, artifact, daa] = args.as_slice() else {
            return Err("expected DB POLICY SALT CLASS ARTIFACT CANDIDATE_DAA".into());
        };
        let mode = ColdRead::LeadRoom(
            class.to_str().ok_or("invalid class")?.parse()?,
            artifact.to_str().ok_or("invalid artifact")?.parse()?,
            daa.to_str().ok_or("invalid DAA")?.parse()?,
        );
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], mode);
    }
    if args.first().is_some_and(|arg| arg == "--cold-produced-attempt") {
        let [_, db, policy, salt, block] = args.as_slice() else { return Err("expected DB POLICY SALT BLOCK".into()) };
        return replay_cold_journal(
            &[db.clone(), policy.clone(), salt.clone()],
            ColdRead::ProducedAttempt(block.to_str().ok_or("invalid block")?.parse()?),
        );
    }
    if args.first().is_some_and(|arg| arg == "--cold-recover-ancestor") {
        let [_, db, policy, salt, reference] = args.as_slice() else {
            return Err("expected SUCCESSOR_DB POLICY SALT REFERENCE_DB".into());
        };
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], ColdRead::RecoverAncestor(reference.into()));
    }
    if args.first().is_some_and(|arg| arg == "--cold-frontier-path") {
        let [_, db, policy, salt] = args.as_slice() else { return Err("expected DB POLICY SALT".into()) };
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], ColdRead::FrontierPath);
    }
    if args.first().is_some_and(|arg| arg == "--cold-paid-storage-window") {
        let [_, db, config, salt, blocks, rest @ ..] = args.as_slice() else {
            return Err("expected DB TB1_DIRECTORY SALT BLOCK_COUNT [SELECTED_BLOCK]".into());
        };
        let end = match rest {
            [] => None,
            [hash] => Some(hash.to_str().ok_or("invalid selected block")?.parse()?),
            _ => return Err("expected at most one selected block".into()),
        };
        let count = blocks.to_str().ok_or("invalid block count")?.parse()?;
        return replay_cold_journal(&[db.clone(), config.clone(), salt.clone()], ColdRead::PaidStorageWindow(count, end));
    }
    if args.first().is_some_and(|arg| arg == "--cold-paid-carriage") {
        let [_, db, config, salt, tip, root] = args.as_slice() else {
            return Err("expected DB TB1_DIRECTORY SALT APPLIED_TIP STATE_ROOT".into());
        };
        let cut = ColdRead::PaidCarriage {
            tip: tip.to_str().ok_or("invalid paid tip")?.parse()?,
            state_root: root.to_str().ok_or("invalid paid root")?.parse()?,
        };
        return replay_cold_journal(&[db.clone(), config.clone(), salt.clone()], cut);
    }
    if args.first().is_some_and(|arg| arg == "--cold-storage-window") {
        let [_, db, policy, salt, blocks] = args.as_slice() else { return Err("expected DB POLICY SALT BLOCK_COUNT".into()) };
        let count = blocks.to_str().ok_or("invalid block count")?.parse()?;
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], ColdRead::StorageWindow(count));
    }
    if args.first().is_some_and(|arg| arg == "--cold-retention") {
        let [_, db, policy, salt, claim] = args.as_slice() else { return Err("expected DB POLICY SALT CLAIM".into()) };
        let id = claim.to_str().ok_or("invalid claim ID")?.parse()?;
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], ColdRead::Retention(id));
    }
    if args.first().is_some_and(|arg| arg == "--cold-award-settlement" || arg == "--cold-award-transition") {
        let [_, db, policy, salt, receipt] = args.as_slice() else { return Err("expected DB POLICY SALT RECEIPT_BLOCK".into()) };
        let receipt = receipt.to_str().ok_or("invalid receipt hash")?.parse()?;
        let mode =
            if args[0] == "--cold-award-transition" { ColdRead::AwardTransition(receipt) } else { ColdRead::AwardSettlement(receipt) };
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], mode);
    }
    if args.first().is_some_and(|arg| arg == "--cold-settlement") {
        let [_, db, policy, salt, accepted] = args.as_slice() else { return Err("expected DB POLICY SALT UTXO_ACCEPTED_DAA".into()) };
        let daa = accepted.to_str().ok_or("invalid UTXO accepting DAA")?.parse()?;
        return replay_cold_journal(&[db.clone(), policy.clone(), salt.clone()], ColdRead::Settlement(daa));
    }
    if args.first().is_some_and(|arg| arg == "--cold-signed-draw") {
        return replay_cold_journal(&args[1..], ColdRead::SignedDraw);
    }
    if args.first().is_some_and(|arg| arg == "--cold-journal") {
        return replay_cold_journal(&args[1..], ColdRead::Journal);
    }
    if args.first().is_some_and(|arg| arg == "--cold-difficulty" || arg == "--cold-difficulty-history") {
        return replay_cold_journal(
            &args[1..],
            if args[0] == "--cold-difficulty-history" { ColdRead::History } else { ColdRead::Pricing },
        );
    }
    let [report, bytes, before, extra @ ..] = args.as_slice() else {
        return Err("expected CAPTURE.json POST-STATE.borsh AWARD-PARENT.borsh".into());
    };
    let capture: Capture = serde_json::from_slice(&bounded(report.as_ref(), 8 << 20)?)?;
    let salt: PalwDrillSaltV1 = capture.salt.parse()?;
    let params = PrivateProtectedClaimProfileV3::read(&capture.policy)?.params_v3(&salt)?;
    if !params.has_tfo3_model_genesis()
        || params.genesis.hash != capture.genesis
        || params.consensus_params_id().to_string() != capture.consensus_params_id
    {
        return Err("snapshot does not belong to the supplied private TFO3 genesis and policy".into());
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW rules".into()) };
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bounded(bytes.as_ref(), 64 << 20)?)?;
    let point = carriage.last_point.ok_or("missing state point")?;
    if point.block != capture.state_point {
        return Err("carriage point differs from the observed parent".into());
    }
    let canonical = params.palw_canonical_work_daa();
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, Some(capture.root), weightless, canonical)?;
    let header: Header = (&capture.receipt).try_into()?;
    let pre: PalwStateCarriageV2 = borsh::from_slice(&bounded(before.as_ref(), 64 << 20)?)?;
    let pre_point = pre.last_point.ok_or("award parent lacks applied point")?;
    if capture.ancestors.first().map(|a| a.block) != Some(pre_point.block) || !header.direct_parents().contains(&pre_point.block) {
        return Err("award parent differs from selected ancestry".into());
    }
    let pre_weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(pre_point.daa_score));
    let parent = pre.into_state_v3(&bundle.state, Some(capture.award_parent_root), pre_weightless, canonical)?;
    let committed = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&parent, &params);
    if committed != header.palw_state_root {
        return Err("award header does not commit to the supplied pre-spend state".into());
    }
    if hash(&header) != capture.receipt.hash || header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_RECEIPT_V3 {
        return Err("receipt header hash or lane differs".into());
    }
    let domain =
        kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(capture.genesis));
    let envelope = PalwReceiptSpendEnvelopeV3::decode(&header.palw_commitment)?;
    envelope.validate_stateless_v3(domain, pre_pow_hash_64(&header), header.timestamp, header.nonce)?;
    envelope.validate_signature_v3(palw_staged_verify_mldsa87_v1)?;
    let spend = &envelope.spend;
    if spend.claim_id != capture.claim {
        return Err("header spends another claim".into());
    }
    let claim = state.claim(&capture.claim).ok_or("claim unavailable")?;
    let PalwClaimPhaseV2::Final { final_daa } = claim.phase else { return Err("claim is not Final".into()) };
    let cert = state
        .kernel_route_state_v1()
        .and_then(|r| {
            r.aux_row::<PalwClaimCertificationRowV1>(
                PALW_SECURITY_CERTIFICATION_TABLE_V1,
                &certification_claim_key_v1(&palw_certification_id_v1(&capture.claim)),
            )
        })
        .ok_or("missing Gate C row")?;
    let (outcome, cert_daa) = cert.outcome.ok_or("undecided Gate C")?;
    if !outcome.certifies()
        || cert.claim != capture.claim.as_bytes()
        || cert.final_daa != final_daa
        || cert.draws.contains(&cert.producer_bond)
    {
        return Err("independent Gate C row differs".into());
    }
    let clock = palw_fp_receipt_clock_v2(&bundle.state, &state, &capture.claim, claim, final_daa)?;
    let maturity = bundle.freeprompt.receipt_maturity_daa();
    let slot = fp_draw_slot_v3(clock, maturity).ok_or("invalid slot")?;
    let k = params.palw_beacon_fold.filter(|f| f.activation.is_active(slot)).map_or(1, |f| f.k);
    let ancestors = capture.ancestors.iter().map(|x| PalwChainBlockFactV3 { block: x.block, daa_score: x.daa, pow_algo_id: x.algo });
    let beacon = if capture.ancestors.last().is_some_and(|a| a.block == capture.genesis) {
        derive_beacon_fact_to_genesis_v3(slot, bundle.algorithm_id, k, ancestors)?
    } else {
        derive_beacon_fact_v3(slot, bundle.algorithm_id, k, ancestors)?
    };
    if beacon.beacon_block != spend.beacon_block {
        return Err("recomputed beacon differs from signed receipt".into());
    }
    let mut pricing = PalwFpPricingV1::of(&bundle.state, canonical);
    pricing.private_short_award = params.has_tfo3_short_award_genesis();
    let candidate = PalwBlockContextV2 {
        block: header.hash,
        blue_score: header.blue_score,
        daa_score: header.daa_score,
        subsidy: capture.subsidy,
    };
    let spend_id = check_palw_receipt_spend_admission_v4(
        &parent,
        &candidate,
        maturity,
        bundle.freeprompt.receipt_use_window_daa(),
        &beacon,
        &envelope,
        Some(&pricing),
        Some(&bundle.state),
    )?;
    let pre_claim = parent.claim(&capture.claim).ok_or("award parent lacks claim")?;
    let PalwClaimSourceV2::FreePrompt { quanta, .. } = pre_claim.source else { return Err("expected a free-prompt receipt".into()) };
    let obligation =
        kaspa_consensus_core::palw_settlement_once_v1::PalwSettlementObligationV1::receipt_spend(capture.claim, spend.quantum_index);
    let accounting = match (extra, &capture.payment_child, capture.award_applied_root) {
        ([], None, None) => None,
        ([path], Some(child), Some(root)) => {
            use kaspa_consensus_core::palw_bond_budget_v1::PALW_BUDGET_BLOCK_UNIT_V1;
            use kaspa_consensus_core::palw_settlement_once_v1::{
                PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementOnceRowV1,
            };
            let child_header: Header = child.try_into()?;
            let image: PalwStateCarriageV2 = borsh::from_slice(&bounded(path.as_ref(), 64 << 20)?)?;
            let applied_point = image.last_point.ok_or("missing award point")?;
            if hash(&child_header) != child.hash
                || !child_header.direct_parents().contains(&header.hash)
                || applied_point.block != header.hash
                || applied_point.daa_score != header.daa_score
            {
                return Err("payment child or immediate award point differs".into());
            }
            let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(applied_point.daa_score));
            let applied = image.into_state_v3(&bundle.state, Some(root), weightless, canonical)?;
            if kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&applied, &params)
                != child_header.palw_state_root
            {
                return Err("payment child does not commit to the consumed award".into());
            }
            let work_id = pre_claim.work_id.ok_or("award parent lacks the admitted free-prompt work identity")?;
            for view in [&parent, &applied, &state] {
                let mut owners = view.claims_iter().filter(|(_, c)| c.work_id == Some(work_id));
                if owners.next().map(|(id, _)| *id) != Some(capture.claim) || owners.next().is_some() {
                    return Err("free-prompt work identity no longer belongs uniquely to its admitted claim".into());
                }
            }
            let applied_claim = applied.claim(&capture.claim).ok_or("immediate award state lost the claim")?;
            let PalwClaimSourceV2::FreePrompt { spent: old, .. } = &pre_claim.source else { return Err("not free prompt".into()) };
            let PalwClaimSourceV2::FreePrompt { spent: new, .. } = &applied_claim.source else { return Err("not free prompt".into()) };
            if new.len() != old.len() + 1 || !old.iter().all(|index| new.contains(index)) || !new.contains(&spend.quantum_index) {
                return Err("award did not add exactly its signed quantum".into());
            }
            let before = parent.bond_budget().and_then(|b| b.claim_row(&capture.claim)).ok_or("missing pre-award budget")?;
            let after = applied.bond_budget().and_then(|b| b.claim_row(&capture.claim)).ok_or("missing applied award budget")?;
            let charged = after.consumed.reward_sompi.checked_sub(before.consumed.reward_sompi).ok_or("reward debit regressed")?;
            // A PFS3 receipt is outside the floor-attempt exception to the native 92% schedule.
            let earning_daa = header.daa_score;
            let expected_carve = worker_carve(&params, &bundle.state, earning_daa, capture.subsidy)?;
            if charged == 0
                || charged != expected_carve
                || after.consumed.block_units.checked_sub(before.consumed.block_units) != Some(PALW_BUDGET_BLOCK_UNIT_V1)
                || !parent.bond_budget_spend_fits_v1(&bundle.state, &capture.claim, header.daa_score, || charged)
            {
                return Err("award budget does not cover its observed one-block debit".into());
            }
            let id = obligation.id_v1();
            let marker =
                applied.kernel_route_state_v1().and_then(|r| r.aux_row::<PalwSettlementOnceRowV1>(PALW_SETTLEMENT_ONCE_TABLE_V1, &id));
            if bundle.state.settlement_once_active_at(header.daa_score) {
                let row = marker.ok_or("award omitted its active settlement marker")?;
                row.validate_v1(&id)?;
                if parent
                    .kernel_route_state_v1()
                    .and_then(|r| r.aux_row::<PalwSettlementOnceRowV1>(PALW_SETTLEMENT_ONCE_TABLE_V1, &id))
                    .is_some()
                    || row.consumer != PalwSettlementConsumerV1::ReceiptBlock
                    || row.settled_daa != header.daa_score
                    || row.amount != charged
                    || row.debit != (PalwSettlementDebitV1::Issuance { carve: charged })
                {
                    return Err("award marker does not record the single issuance debit".into());
                }
            }
            Some(json!({"root":root,"child":child.hash,"spentBefore":old.len(),"spentAfter":new.len(),
                "obligationId":faster_hex::hex_string(&id),"markerPresent":marker.is_some(),"executionRoot":pre_claim.execution_root,"workId":work_id,
                "claimReserveSompi":pre_claim.reserved.to_string(),"rewardDebitSompi":charged,"scheduledWorkerCarveSompi":expected_carve,
                "rewardConsumedBefore":before.consumed.reward_sompi,"rewardConsumedAfter":after.consumed.reward_sompi,
                "blockUnitsBefore":before.consumed.block_units,"blockUnitsAfter":after.consumed.block_units}))
        }
        _ => return Err("supply both the payment child and its applied award carriage".into()),
    };
    let target = palw_fp_quantum_receipt_target_v1(&parent, pre_claim, quanta, &pricing).ok_or("missing receipt target")?;
    let ticket = fp_quantum_ticket_v3(domain, beacon.beacon_block, capture.claim, spend.quantum_index);
    match check_palw_receipt_spend_admission_v4(
        &state,
        &point,
        maturity,
        bundle.freeprompt.receipt_use_window_daa(),
        &beacon,
        &envelope,
        Some(&pricing),
        Some(&bundle.state),
    ) {
        Err(PalwFpAdmissionV3Error::QuantumAlreadySpent { claim, index })
            if claim == capture.claim && index == spend.quantum_index => {}
        other => return Err(format!("unexpected native spend admission: {other:?}").into()),
    }
    let hex = |id: &[u8; 64]| faster_hex::hex_string(id);
    let payout_age = point.daa_score.checked_sub(capture.payout_accepted_daa).ok_or("payout acceptance is later than the audit")?;
    let attestations: Vec<_> = cert.attestations.iter().map(|a| json!({
        "verifier": hex(&a.verifier), "verdict": format!("{:?}", a.verdict), "attestedDaa": a.attested_daa, "transcript": hex(&a.transcript)
    })).collect();
    println!(
        "{}",
        json!({"stateRoot":capture.root,"statePoint":point.block,"receipt":header.hash,"claim":capture.claim,
        "frontierAttempt":frontier_attempt(&state, &bundle.state),"quantumIndex":spend.quantum_index,"spendId":spend_id,"ticket":ticket.to_string(),"target":target.to_string(),
        "payoutMaturity":{"acceptedDaa":capture.payout_accepted_daa,"ageDaa":payout_age,"classicFloorDaa":params.coinbase_maturity(),
        "maturityWithoutAnchorDaa":params.coinbase_spend_maturity(),"classicFloorReached":payout_age>=params.coinbase_maturity(),
        "spendableWithoutAnchor":payout_age>=params.coinbase_spend_maturity()},"awardParentRoot":capture.award_parent_root,"awardParent":pre_point.block,"awardAccounting":accounting,"nativeAdmissionError":"QuantumAlreadySpent","beacon":beacon.beacon_block,
        "gateC":{"finalDaa":final_daa,"certifiedDaa":cert_daa,"drawnDaa":cert.drawn_daa,"producerBond":hex(&cert.producer_bond),
        "draws":cert.draws.iter().map(hex).collect::<Vec<_>>(),"attestations":attestations,"positivePositions":cert.positive_positions()}})
    );
    Ok(())
}
