//! Compare every retained full header and body of a stopped reference DB, including side branches.
use crate::virtual_utxo_compare::open_read_only;
use kaspa_consensus::model::stores::{
    headers::{DbHeadersStore, HeaderStoreReader},
    selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
};
use kaspa_consensus_core::{Hash64, hashing::header::hash};
use kaspa_database::{prelude::{CachePolicy::Empty, StoreResultExt}, registry::DatabaseStorePrefixes as Prefix};
use serde_json::json;
use std::{collections::BTreeSet, error::Error, ffi::OsString, path::Path};

pub(super) fn compare(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let [reference, successor] = args else {
        return Err("expected STOPPED_REFERENCE_DB STOPPED_SUCCESSOR_DB".into());
    };
    if Path::new(reference).canonicalize()? == Path::new(successor).canonicalize()? {
        return Err("expected two distinct stopped databases".into());
    }
    let old = open_read_only(Path::new(reference))?;
    let new = open_read_only(Path::new(successor))?;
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
