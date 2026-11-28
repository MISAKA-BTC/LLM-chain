//! Resolve a private linear receipt payout from one stopped node's selected ledger.
use kaspa_consensus::{
    model::stores::{
        acceptance_data::{AcceptanceDataStoreReader, DbAcceptanceDataStore},
        block_transactions::{BlockTransactionsStoreReader, DbBlockTransactionsStore},
        ghostdag::{DbGhostdagStore, GhostdagStoreReader},
        headers::{DbHeadersStore, HeaderStoreReader},
        selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
        utxo_set::{DbUtxoSetStore, UtxoSetStoreReader},
        virtual_state::VirtualState,
    },
    processes::coinbase::CoinbaseManager,
};
use kaspa_consensus_core::{Hash64, config::params::Params, pow_layer0::POW_ALGO_ID_PALW_RECEIPT_V3, tx::TransactionOutpoint};
use kaspa_database::{
    prelude::{CachePolicy::Empty, CachedDbItem, DB},
    registry::DatabaseStorePrefixes,
};
use serde_json::{Value, json};
use std::{error::Error, sync::Arc};

/// The durable PALW image may legitimately precede or diverge from virtual.
/// Reconstruct the actual selected state using the checked native delta fold.
pub(super) fn at_virtual_sink(
    db: Arc<DB>,
    store: &kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store,
    rules: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
    state: kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
) -> Result<(kaspa_consensus_core::palw_state_v2::PalwChainStateV2, Value), Box<dyn Error>> {
    use kaspa_database::prelude::StoreResultExt;
    let anchor = state.last_point().ok_or("missing PALW anchor")?.block;
    let sink = CachedDbItem::<Arc<VirtualState>>::new(db.clone(), DatabaseStorePrefixes::VirtualState.into())
        .read()?
        .ghostdag_data
        .selected_parent;
    let chain = DbSelectedChainStore::new(db.clone(), Empty);
    let ghosts = DbGhostdagStore::new(db, 0, Empty, Empty);
    let end = chain.get_by_hash(sink)?;
    let mut at = anchor;
    let mut removed = Vec::new();
    let common = loop {
        if let Some(index) = chain.get_by_hash(at).optional()? {
            if index <= end && chain.get_by_index(index)? == at {
                break index;
            }
        }
        if removed.len() >= 4096 {
            return Err("cold settlement exceeds 4096 journal steps".into());
        }
        removed.push(at);
        at = ghosts.get_selected_parent(at)?;
    };
    if end - common > (4096 - removed.len()) as u64 {
        return Err("cold settlement exceeds 4096 journal steps".into());
    }
    let added = (common..end).map(|i| chain.get_by_index(i + 1)).collect::<Result<Vec<_>, _>>()?;
    let state = kaspa_consensus::processes::palw_state_walk::walk_chain_path(store, rules, state, &removed, &added)?;
    if state.last_point().is_none_or(|p| p.block != sink) || state.state_root() != store.state_root_of(sink)? {
        return Err("journal walk does not reproduce the virtual selected parent's recorded root".into());
    }
    Ok((state, json!({"anchor":anchor, "removed":removed.len(), "added":added.len()})))
}

pub(super) fn read(
    db: Arc<DB>,
    params: &Params,
    headers: &DbHeadersStore,
    sink: Hash64,
    receipt: Hash64,
) -> Result<(u64, Value), Box<dyn Error>> {
    if headers.get_header(receipt)?.pow_algo_id != POW_ALGO_ID_PALW_RECEIPT_V3 {
        return Err("expected a PFS3 receipt block".into());
    }
    let chain = DbSelectedChainStore::new(db.clone(), Empty);
    let index = chain.get_by_hash(receipt)?;
    let child = chain.get_by_index(index.checked_add(1).ok_or("receipt index overflow")?)?;
    let accepting = chain.get_by_index(index.checked_add(2).ok_or("payment index overflow")?)?;
    let ghosts = DbGhostdagStore::new(db.clone(), 0, Empty, Empty);
    let merge = ghosts.get_data(child)?;
    if merge.selected_parent != receipt
        || merge.mergeset_blues.as_slice() != [receipt]
        || !merge.mergeset_reds.is_empty()
        || ghosts.get_selected_parent(accepting)? != child
        || chain.get_by_hash(sink)? < index + 2
    {
        return Err("receipt payout lacks a selected linear payment and acceptance".into());
    }

    let bodies = DbBlockTransactionsStore::new(db.clone(), Empty);
    let award = bodies.get(receipt)?;
    let paid = bodies.get(child)?;
    let miner = award.first().filter(|tx| tx.is_coinbase()).ok_or("missing receipt coinbase")?;
    let payment = paid.first().filter(|tx| tx.is_coinbase()).ok_or("missing payment coinbase")?;
    let worker = CoinbaseManager::new(
        params.coinbase_payload_script_public_key_max_len,
        params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score,
        params.pre_deflationary_phase_base_subsidy,
        params.target_time_per_block_history(),
    )
    .deserialize_coinbase_payload(&miner.payload)?;
    let out = payment.outputs.first().ok_or("missing worker payment")?;
    if out.value == 0 || out.script_public_key != worker.miner_data.script_public_key {
        return Err("payment does not match the receipt worker".into());
    }
    let id = payment.id();
    let records = DbAcceptanceDataStore::new(db.clone(), Empty).get(accepting)?;
    if !records
        .iter()
        .any(|r| r.block_hash == child && r.accepted_transactions.iter().any(|t| t.index_within_block == 0 && t.transaction_id == id))
    {
        return Err("selected acceptance does not contain payment coinbase".into());
    }
    let entry = DbUtxoSetStore::new(db, Empty, DatabaseStorePrefixes::VirtualUtxoset.into()).get(&TransactionOutpoint::new(id, 0))?;
    let daa = headers.get_header(accepting)?.daa_score;
    if !entry.is_coinbase
        || entry.block_daa_score != daa
        || entry.amount != out.value
        || entry.script_public_key != out.script_public_key
    {
        return Err("virtual UTXO disagrees with selected payment or acceptance".into());
    }
    Ok((
        daa,
        json!({"receipt":receipt,"child":child,"acceptingBlock":accepting,"outpoint":format!("{id}:0"),
        "valueSompi":entry.amount,"scriptPublicKey":entry.script_public_key,"unspent":true}),
    ))
}

/// Find the most recent unpaid -> settled edge on this receipt's selected suffix.
/// Tie both PALW journal states and their past UTXO sets to the selected headers.
pub(super) fn transition(
    db: Arc<DB>,
    store: &kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store,
    headers: &DbHeadersStore,
    params: &Params,
    rules: &super::PalwStateParamsV2,
    mut state: super::PalwChainStateV2,
    receipt: Hash64,
) -> Result<Value, Box<dyn Error>> {
    use kaspa_consensus_core::{
        palw_settlement_v1::palw_settlement_v1,
        palw_state_v2::{PalwClaimSourceV2, revert_delta_v2},
    };
    let sink = state.last_point().ok_or("missing selected point")?.block;
    let (accepted, award) = read(db.clone(), params, headers, sink, receipt)?;
    let header = headers.get_header(receipt)?;
    let envelope = super::PalwReceiptSpendEnvelopeV3::decode(&header.palw_commitment)?;
    if super::hash(&header) != receipt {
        return Err("wrong receipt header".into());
    }
    let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    envelope.validate_stateless_v3(domain, super::pre_pow_hash_64(&header), header.timestamp, header.nonce)?;
    envelope.validate_signature_v3(super::palw_staged_verify_mldsa87_v1)?;
    let spend = &envelope.spend;
    let ghosts = DbGhostdagStore::new(db.clone(), 0, Empty, Empty);
    let inspect = |s: &super::PalwChainStateV2| -> Result<_, Box<dyn Error>> {
        let point = s.last_point().ok_or("missing selected point")?;
        if params.palw_dns_retired_at(point.daa_score) || point.daa_score < accepted {
            return Err("outside the receipt's PALW settlement window".into());
        }
        let claim = s.claim(&spend.claim_id).ok_or("award claim unavailable")?;
        if !matches!(&claim.source, PalwClaimSourceV2::FreePrompt { spent, .. } if spent.contains(&spend.quantum_index)) {
            return Err("receipt quantum is not recorded as consumed".into());
        }
        let frontier = s.safe_frontier().1;
        let frontier_daa = if frontier == Hash64::default() { None } else { Some(headers.get_daa_score(frontier)?) };
        let view = palw_settlement_v1(s, rules, frontier_daa, accepted).ok_or("undated settlement frontier")?;
        if !view.at_selected_sink(point.block, headers.get_daa_score(point.block)?, params.genesis.hash)
            || s.state_root() != store.state_root_of(point.block)?
        {
            return Err("settlement point or root disagrees with the stored block".into());
        }
        Ok(view)
    };
    if !inspect(&state)?.settled {
        return Err("receipt is not yet settled at the selected sink".into());
    }
    for steps in 1..=64 {
        let point = state.last_point().ok_or("missing transition point")?;
        let (root, delta) = store.delta_of(point.block)?;
        if delta.point != *point || root != state.state_root() {
            return Err("transition journal identity mismatch".into());
        }
        let parent = revert_delta_v2(&state, &delta, rules)?;
        let parent_block = parent.last_point().ok_or("no transition parent")?.block;
        if ghosts.get_selected_parent(point.block)? != parent_block {
            return Err("journal left the selected path".into());
        }
        let header = headers.get_header(point.block)?;
        if super::hash(&header) != point.block
            || header.palw_state_root
                != kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&parent, params)
        {
            return Err("selected child header does not commit the recovered parent".into());
        }
        let before = inspect(&parent)?;
        if !before.settled {
            let utxos = award_utxos::check(db, headers, &ghosts, sink, point.block, parent_block)?;
            let (replay, allocated_sst_bytes) = reopen_and_replay(params, rules, &parent, &delta, root, &utxos)?;
            let after = inspect(&replay)?;
            if replay != state || !after.settled {
                return Err("snapshot plus journal did not restore settlement".into());
            }
            let mut anchors = super::frontier_attempt_ids(&replay, rules);
            let covering = anchors.next().ok_or("no certified covering attempt")?;
            if anchors.next().is_some() {
                return Err("multiple certified attempts at the settlement frontier".into());
            }
            let status = |s: &super::PalwChainStateV2| -> Result<_, Box<dyn Error>> {
                let row = s.claim(&covering).ok_or("covering claim absent at transition")?;
                Ok(kaspa_consensus_core::palw_security_certification_v1::palw_claim_certification_status_v1(s, rules, &covering, row))
            };
            let (old_status, new_status) = (status(&parent)?, status(&replay)?);
            if old_status != "pending" || new_status != "certified" {
                return Err("settlement edge is not the covering attempt's certification".into());
            }
            return Ok(
                json!({"utxos":utxos.summary,"coldUtxoRowsCompared":true,"coldSettlementRollbackReapplied":true,"sink":sink,"stepsFromSink":steps,"award":award,"acceptedDaa":accepted,
                "claim":spend.claim_id,"quantum":spend.quantum_index,"coveringClaim":covering,"childCommitmentToParent":header.palw_state_root,
                "allocatedScratchSstBytes":allocated_sst_bytes,"snapshotPrimaryBytes":borsh::object_length(&super::PalwStateCarriageV2::from_state(&parent))?,"deltaBytes":borsh::object_length(&delta)?,
                "before":{"block":parent_block,"daa":before.sink_daa,"root":parent.state_root(),"frontierDaa":before.safe_frontier_daa,
                    "coveringGateC":old_status,"depth":before.depth,"settled":before.settled,"anchor":super::frontier_attempt(&parent,rules)},
                "after":{"block":point.block,"daa":after.sink_daa,"root":replay.state_root(),"frontierDaa":after.safe_frontier_daa,
                    "coveringGateC":new_status,"depth":after.depth,"settled":after.settled,"anchor":super::frontier_attempt(&replay,rules)}}),
            );
        }
        state = parent;
    }
    Err("no settlement transition in the last 64 selected blocks".into())
}

/// Use an empty temporary RocksDB so the read side cannot recover a full tip or
/// another block's journal from the source node. Drop the writer before reopening.
fn reopen_and_replay(
    params: &Params,
    rules: &super::PalwStateParamsV2,
    parent: &super::PalwChainStateV2,
    delta: &kaspa_consensus_core::palw_state_v2::PalwStateDeltaV2,
    root: Hash64,
    utxos: &award_utxos::SettlementUtxos,
) -> Result<(super::PalwChainStateV2, u64), Box<dyn Error>> {
    use kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store;
    let point = parent.last_point().ok_or("snapshot has no selected point")?.block;
    let dir = tempfile::tempdir()?;
    let store = |db| {
        DbPalwStateV2Store::new(db, Empty)
            .with_uncertified_weightless(params.palw_uncertified_weightless)
            .with_canonical_work_daa(params.palw_canonical_work_daa())
            .with_native39_frontier_context_v1(params)
    };
    let mut opts = rocksdb::Options::default();
    kaspa_database::prelude::RocksDbPreset::PrivatePalw.apply_to_options(&mut opts, 2, 64 << 20, None);
    opts.set_max_open_files(32);
    opts.create_if_missing(true);
    {
        let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
        let db = Arc::new(DB::new(rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open(&opts, dir.path())?, guard));
        let mut writer = store(db.clone());
        let mut batch = rocksdb::WriteBatch::default();
        let _snapshot = writer.set_pruning_snapshot_batch_tracked_v1(&mut batch, point, parent)?;
        let _journal = writer.insert_delta_batch_tracked_v1(&mut batch, delta.point.block, root, delta)?;
        utxos.write(db.clone(), &mut batch, delta.point.block)?;
        db.write(batch)?;
        db.flush()?;
    }
    let mut allocated = 0u64;
    for entry in std::fs::read_dir(dir.path())? {
        let file = entry?;
        if file.path().extension().is_some_and(|ext| ext == "sst") {
            allocated =
                allocated.checked_add(kaspa_utils::storage_budget::allocated_bytes(&file.metadata()?)).ok_or("SST size overflow")?;
        }
    }
    if allocated == 0 {
        return Err("no flushed snapshot SST".into());
    }
    let guard = kaspa_utils::fd_budget::acquire_guard(32)?;
    opts.create_if_missing(false);
    let db = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&opts, dir.path(), false)?;
    let db = Arc::new(DB::new(db, guard));
    utxos.verify(db.clone(), delta.point.block)?;
    let reader = store(db);
    let (at, recovered) = reader.load_pruning_snapshot(rules)?.ok_or("cold pruning snapshot missing")?;
    if at != point || recovered != *parent || reader.tip_record()?.is_some() {
        return Err("standalone pruning snapshot failed cold recovery".into());
    }
    use kaspa_consensus::processes::palw_state_walk::walk_chain_path;
    let edge = [delta.point.block];
    let replay = walk_chain_path(&reader, rules, recovered, &[], &edge)?;
    if replay.state_root() != reader.state_root_of(delta.point.block)? {
        return Err("cold replay disagrees with stored transition root".into());
    }
    let rolled_back = walk_chain_path(&reader, rules, replay.clone(), &edge, &[])?;
    if rolled_back != *parent || walk_chain_path(&reader, rules, rolled_back, &[], &edge)? != replay {
        return Err("cold settlement rollback or reapplication changed the selected PALW state".into());
    }
    Ok((replay, allocated))
}

#[path = "award_utxos.rs"]
pub(super) mod award_utxos;
