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
