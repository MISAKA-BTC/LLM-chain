//! Compare every retained full header and body of a stopped reference DB, including side branches.
use crate::virtual_utxo_compare::open_read_only;
use kaspa_consensus::model::stores::{
    headers::{DbHeadersStore, HeaderStoreReader},
    selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
};
use kaspa_consensus_core::{Hash64, hashing::header::hash};
use kaspa_database::{prelude::{CachePolicy::Empty, DB, StoreResultExt}, registry::DatabaseStorePrefixes as Prefix};
use serde_json::json;
use std::{collections::{BTreeMap, BTreeSet}, error::Error, ffi::OsString, path::Path, sync::Arc};


fn stopped_pair(args: &[OsString]) -> Result<(Arc<DB>, Arc<DB>), Box<dyn Error>> {
    let [reference, successor] = args else {
        return Err("expected STOPPED_REFERENCE_DB STOPPED_SUCCESSOR_DB".into());
    };
    if Path::new(reference).canonicalize()? == Path::new(successor).canonicalize()? {
        return Err("expected two distinct stopped databases".into());
    }
    Ok((open_read_only(Path::new(reference))?, open_read_only(Path::new(successor))?))
}

pub(super) fn compare(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let (old, new) = stopped_pair(args)?;
    let old_headers = DbHeadersStore::new(old.clone(), Empty, Empty);
    let new_headers = DbHeadersStore::new(new.clone(), Empty, Empty);
    let selected = DbSelectedChainStore::new(old.clone(), Empty);
    let (_, tip) = selected.get_tip()?;
    let mut headers = BTreeSet::new();
    let mut bodies = 0u64;
    let mut body_bytes = 0u64;
    let mut outside_index = 0u64;
    let mut outside_examples = Vec::new();
    let mut outside_bodies = 0u64;
    for prefix in [Prefix::CompressedHeaders, Prefix::Headers, Prefix::BlockTransactions] {
        let is_body = matches!(prefix, Prefix::BlockTransactions);
        let namespace = [u8::from(prefix)];
        let mut rows = old.raw_iterator();
        rows.seek(namespace);
        while let Some(key) = rows.key().filter(|k| k.starts_with(&namespace)) {
            let bytes: [u8; 64] = key[1..].try_into().map_err(|_| "invalid retained block key length")?;
            let id = Hash64::from_bytes(bytes);
            if is_body {
                if !headers.contains(&id) {
                    return Err(format!("retained body lacks a reference header at {id}").into());
                }
                let before = rows.value().ok_or("missing reference block body value")?;
                let after = new.get_pinned(key)?.ok_or_else(|| format!("successor lacks retained body {id}"))?;
                if before != after.as_ref() {
                    return Err(format!("stored transaction body differs at {id}").into());
                }
                bodies += 1;
                body_bytes += before.len() as u64;
                if selected.get_by_hash(id).optional()?.is_none() {
                    outside_bodies += 1;
                }
            } else if headers.insert(id) {
                let before = old_headers.get_header_with_block_level(id)?;
                let after = new_headers.get_header_with_block_level(id)?;
                if before.header.hash != id || hash(&before.header) != id || before.header != after.header || before.block_level != after.block_level {
                    return Err(format!("decoded block header or level differs at {id}").into());
                }
                if selected.get_by_hash(id).optional()?.is_none() {
                    outside_index += 1;
                    if outside_examples.len() < 8 {
                        outside_examples.push(id);
                    }
                }
            }
            rows.next();
        }
        rows.status()?;
    }
    if !headers.contains(&tip) || bodies == 0 {
        return Err("reference header/body inventory incomplete at selected tip".into());
    }
    println!("{}", json!({"scope":"retained-reference-headers-and-bodies","referenceSelectedTip":tip,
        "matchingHeaders":headers.len(),"matchingBodies":bodies,"matchingStoredBodyBytes":body_bytes,
        "referenceHeadersOutsideSelectedIndex":outside_index,"referenceBodiesOutsideSelectedIndex":outside_bodies,
        "outsideSelectedIndexExamples":outside_examples}));
    Ok(())
}

/// Compare persisted GHOSTDAG values by key and level, not RocksDB serialization of hash maps.
/// The reference header namespaces define the audit population, including its side branches.
pub(super) fn compare_ghostdag(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    use kaspa_consensus::model::stores::ghostdag::{CompactGhostdagData, DbGhostdagStore, GhostdagStoreReader};
    let (old, new) = stopped_pair(args)?;
    let selected = DbSelectedChainStore::new(old.clone(), Empty);
    let successor_selected = DbSelectedChainStore::new(new.clone(), Empty);
    let (old_index, tip) = selected.get_tip()?;
    let (new_index, new_tip) = successor_selected.get_tip()?;
    if new_index <= old_index || successor_selected.get_by_index(old_index)? != tip {
        return Err("successor must retain the reference tip on its later selected chain".into());
    }
    let mut headers = BTreeSet::new();
    for prefix in [Prefix::Headers, Prefix::CompressedHeaders] {
        let namespace = [u8::from(prefix)];
        let mut rows = old.raw_iterator();
        rows.seek(namespace);
        while let Some(key) = rows.key().filter(|k| k.starts_with(&namespace)) {
            headers.insert(Hash64::from_bytes(key[1..].try_into().map_err(|_| "invalid reference header key")?));
            rows.next();
        }
        rows.status()?;
    }
    if !headers.contains(&tip) {
        return Err("reference tip has no retained header".into());
    }
    let mut by_level = BTreeMap::<u8, [usize; 2]>::new();
    let mut non_header_rows = [0usize; 2];
    let mut side_headers = 0usize;
    let compact_fields = |row: CompactGhostdagData| (row.selected_parent, row.blue_score, row.blue_work);
    let mut stores = BTreeMap::new();
    for (column, prefix) in [Prefix::Ghostdag, Prefix::GhostdagCompact].into_iter().enumerate() {
        let namespace = [u8::from(prefix)];
        let mut rows = old.raw_iterator();
        rows.seek(namespace);
        while let Some(key) = rows.key().filter(|k| k.starts_with(&namespace)) {
            let [_, level, hash @ ..] = key else {
                return Err("truncated reference GHOSTDAG key".into());
            };
            let id = Hash64::from_bytes(hash.try_into().map_err(|_| "invalid reference GHOSTDAG hash")?);
            if *level == kaspa_database::registry::SEPARATOR {
                return Err("invalid reference GHOSTDAG level".into());
            }
            if headers.contains(&id) {
                let (reference, successor) = stores.entry(*level).or_insert_with(|| {
                    (DbGhostdagStore::new(old.clone(), *level, Empty, Empty), DbGhostdagStore::new(new.clone(), *level, Empty, Empty))
                });
                let equal = if column == 0 {
                    let a = reference.get_data(id)?;
                    let b = successor.get_data(id)?;
                    a.blue_score == b.blue_score
                        && a.blue_work == b.blue_work
                        && a.selected_parent == b.selected_parent
                        && a.mergeset_blues == b.mergeset_blues
                        && a.mergeset_reds == b.mergeset_reds
                        && a.blues_anticone_sizes == b.blues_anticone_sizes
                } else {
                    compact_fields(reference.get_compact_data(id)?) == compact_fields(successor.get_compact_data(id)?)
                };
                if !equal {
                    return Err(format!(
                        "GHOSTDAG {} record differs at level {level} for {id}",
                        if column == 0 { "full" } else { "compact" }
                    )
                    .into());
                }
                by_level.entry(*level).or_default()[column] += 1;
                if column == 0 && *level == 0 && selected.get_by_hash(id).optional()?.is_none() {
                    side_headers += 1;
                }
            } else {
                non_header_rows[column] += 1;
            }
            rows.next();
        }
        rows.status()?;
    }
    if by_level.get(&0) != Some(&[headers.len(), headers.len()]) {
        return Err("every retained reference header must have both level-zero GHOSTDAG records".into());
    }
    println!(
        "{}",
        json!({"scope":"stored-ghostdag-rows-for-retained-reference-headers",
        "referenceSelectedTip":tip, "successorSelectedTip":new_tip, "referenceHeaders":headers.len(),
        "referenceHeadersOutsideSelectedIndex":side_headers, "matchingRowsByLevel":by_level,
        "rowCountOrder":["full","compact"], "excludedRowsWithoutReferenceHeader":non_header_rows})
    );
    Ok(())
}
