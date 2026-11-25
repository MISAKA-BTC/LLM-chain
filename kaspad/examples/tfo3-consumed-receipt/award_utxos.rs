//! Offline S3 fixture. Rebuild the virtual multiset from every stored output,
//! then follow the same selected edges as the settlement journal.
use super::*;
use kaspa_consensus::model::stores::utxo_diffs::{DbUtxoDiffsStore, UtxoDiffsStoreReader};
use kaspa_consensus_core::{
    muhash::MuHashExtensions,
    utxo::{utxo_collection::UtxoCollection, utxo_diff::UtxoDiff},
};
use kaspa_muhash::MuHash;

fn undo(rows: &mut UtxoCollection, sum: &mut MuHash, diff: &UtxoDiff) -> Result<(), Box<dyn Error>> {
    for (key, value) in &diff.add {
        if rows.remove(key).as_ref() != Some(value) {
            return Err("selected UTXO delta has mismatched added output".into());
        }
        sum.remove_utxo(key, value);
    }
    for (key, value) in &diff.remove {
        if rows.insert(*key, value.clone()).is_some() {
            return Err("selected UTXO delta restores an existing output".into());
        }
        sum.add_utxo(key, value);
    }
    Ok(())
}

pub(super) fn check(
    db: Arc<DB>,
    headers: &DbHeadersStore,
    ghosts: &DbGhostdagStore,
    sink: Hash64,
    child: Hash64,
    parent: Hash64,
) -> Result<Value, Box<dyn Error>> {
    let image = CachedDbItem::<Arc<VirtualState>>::new(db.clone(), DatabaseStorePrefixes::VirtualState.into()).read()?;
    let source = DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::VirtualUtxoset.into());
    let mut rows = UtxoCollection::default();
    let mut sum = MuHash::new();
    for item in source.iterator() {
        let (key, entry) = item?;
        if rows.len() >= 131072 || rows.insert(key, (*entry).clone()).is_some() {
            return Err("duplicate output or S3 fixture row limit exceeded".into());
        }
        sum.add_utxo(&key, &entry);
    }
    if image.ghostdag_data.selected_parent != sink || sum.clone().finalize() != image.multiset.clone().finalize() {
        return Err("full virtual UTXO scan disagrees with stored virtual state".into());
    }
    let diffs = DbUtxoDiffsStore::new(db, Empty);
    undo(&mut rows, &mut sum, &image.utxo_diff)?;
    let mut at = sink;
    let mut after = None;
    for _ in 0..=64 {
        let commitment = sum.clone().finalize();
        if commitment != headers.get_header(at)?.utxo_commitment {
            return Err("reconstructed past UTXO set disagrees with selected header".into());
        }
        let view = json!({"rows":rows.len(),"commitment":commitment});
        if at == child {
            if ghosts.get_selected_parent(at)? != parent {
                return Err("UTXO settlement edge has wrong parent".into());
            }
            after = Some(view);
        } else if at == parent {
            return Ok(json!({"before":view,"after":after.ok_or("UTXO path missed settlement child")?}));
        }
        undo(&mut rows, &mut sum, &*diffs.get(at)?)?;
        at = ghosts.get_selected_parent(at)?;
    }
    Err("UTXO settlement edge outside selected suffix".into())
}
