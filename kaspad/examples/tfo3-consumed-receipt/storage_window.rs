//! Bounded replay of consecutive selected journal rows into a fresh private DB.
use super::*;
use kaspa_consensus::model::stores::{
    ghostdag::{DbGhostdagStore, GhostdagStoreReader},
    headers::{DbHeadersStore, HeaderStoreReader},
    palw_state_v2::DbPalwStateV2Store,
};
use kaspa_database::prelude::{CachePolicy::Empty, DB, RocksDbPreset};
use kaspa_utils::storage_budget::disk_usage;
use std::sync::Arc;

pub(super) fn measure(
    source: Arc<DB>,
    store: &DbPalwStateV2Store,
    headers: &DbHeadersStore,
    tip: PalwBlockContextV2,
    blocks: usize,
    pending_claims: usize,
) -> Result<serde_json::Value, Box<dyn Error>> {
    use kaspa_database::{prelude::DbKey, registry::DatabaseStorePrefixes};
    if !(1..=32).contains(&blocks) {
        return Err("sample requires 1..=32 selected blocks".into());
    }
    let ghostdag = DbGhostdagStore::new(source.clone(), 0, Empty, Empty);
    let mut cursor = tip.block;
    let mut keys = Vec::with_capacity(blocks);
    for _ in 0..blocks {
        let header = headers.get_header(cursor)?;
        if header.daa_score == 0 || hash(&header) != cursor {
            return Err("sample crossed genesis or encountered an inconsistent header".into());
        }
        keys.push(cursor);
        cursor = ghostdag.get_data(cursor)?.selected_parent;
    }
    let parent_daa = headers.get_header(cursor)?.daa_score;
    let daa_span = tip.daa_score.checked_sub(parent_daa).ok_or("journal DAA regressed")?;
    let scratch = tempfile::tempdir()?;
    let mut options = rocksdb::Options::default();
    RocksDbPreset::PrivatePalw.apply_to_options(&mut options, 2, 64 << 20, None);
    options.create_if_missing(true);
    let db = rocksdb::DB::open(&options, scratch.path())?;
    let prefix = DatabaseStorePrefixes::PalwStateV2Deltas;
    let mut logical = 0u64;
    let tables = || -> Result<u64, std::io::Error> {
        std::fs::read_dir(scratch.path())?.try_fold(0, |sum, file| {
            let path = file?.path();
            Ok(sum + if path.extension().is_some_and(|s| s == "sst") { disk_usage(&path) } else { 0 })
        })
    };
    let mut entry_bytes = std::collections::BTreeMap::<String, u64>::new();
    let mut created_claims = Vec::new();
    let mut court_keys = std::collections::BTreeMap::<u8, u64>::new();
    let mut seen_rows = std::collections::BTreeSet::new();
    let mut court_value_bytes = 0u64;
    let mut repeated_court_value_bytes = 0u64;
    for block in keys.iter().rev() {
        let (_, delta) = store.delta_of(*block)?;
        for entry in &delta.entries {
            let encoded = borsh::to_vec(entry)?;
            if let kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::Claim { key, old: None, new: Some(row) } = entry {
                created_claims.push(json!({"claim":key,"carryingBlock":row.accepted_block,
                    "journalBlock":block,"acceptedDaa":row.accepted_daa,"claimEntryBytes":encoded.len()}));
            }
            let category = match entry {
                kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::KernelRouteRow { table, .. } => format!("160/table-{table}"),
                _ => encoded[0].to_string(),
            };
            *entry_bytes.entry(category).or_default() += encoded.len() as u64;
            if let kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::StagedCourtSeed { key, old, new } = entry {
                let key_tag = borsh::to_vec(key)?[0];
                *court_keys.entry(key_tag).or_default() += encoded.len() as u64;
                for row in [old, new].into_iter().flatten() {
                    let wire = borsh::to_vec(row)?;
                    let size = wire.len() as u64;
                    court_value_bytes += size;
                    if !seen_rows.insert((size, *blake2b_simd::blake2b(&wire).as_array())) {
                        repeated_court_value_bytes += size;
                    }
                }
            }
        }
        let key = DbKey::new(prefix.as_ref(), *block);
        let value = source.get_pinned(&key)?.ok_or("selected block lacks a journal")?;
        db.put(&key, &value)?;
        logical += value.len() as u64;
    }
    db.flush()?;
    drop(db);
    let allocated = tables()?;
    let db = rocksdb::DB::open_for_read_only(&options, scratch.path(), false)?;
    for block in &keys {
        let key = DbKey::new(prefix.as_ref(), *block);
        let original = source.get_pinned(&key)?.ok_or("source journal disappeared")?;
        let copy = db.get_pinned(&key)?.ok_or("missing reopened journal")?;
        if copy.as_ref() != original.as_ref() {
            return Err("reopened journal differs".into());
        }
    }
    Ok(json!({"sample":"selected delta SST files only","blocks":blocks,"tip":tip.block,"tipStateRoot":store.state_root_of(tip.block)?,
        "tipDaa":tip.daa_score,"parentDaa":parent_daa,"nonterminalClaimsAtTip":pending_claims,"logicalValueBytes":logical,
        "logicalJournalEntryBytesByWireTag":entry_bytes,"stagedCourtEntryBytesByKeyTag":court_keys,
        "stagedCourtValueBytes":court_value_bytes,"repeatedStagedCourtValueBytesByDigest":repeated_court_value_bytes,"allocatedSstBytes":allocated,"allocatedSstBytesPerDaa":allocated.checked_div(daa_span),"verifiedRows":keys.len(),"createdClaims":created_claims}))
}
