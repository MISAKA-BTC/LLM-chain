//! Offline S3 fixture. Rebuild the virtual multiset from every stored output,
//! then follow the same selected edges as the settlement journal.
use super::*;
use kaspa_consensus::model::stores::utxo_diffs::{DbUtxoDiffsStore, UtxoDiffsStoreReader};
use kaspa_consensus_core::{
    muhash::MuHashExtensions,
    utxo::{
        utxo_collection::UtxoCollection,
        utxo_diff::{ImmutableUtxoDiff, UtxoDiff},
    },
};
use kaspa_muhash::MuHash;

fn apply(rows: &mut UtxoCollection, sum: &mut MuHash, diff: &impl ImmutableUtxoDiff) -> Result<(), Box<dyn Error>> {
    for (key, value) in diff.removed() {
        if rows.remove(key).as_ref() != Some(value) {
            return Err("selected UTXO delta has mismatched spent output".into());
        }
        sum.remove_utxo(key, value);
    }
    for (key, value) in diff.added() {
        if rows.insert(*key, value.clone()).is_some() {
            return Err("selected UTXO delta restores an existing output".into());
        }
        sum.add_utxo(key, value);
    }
    Ok(())
}

pub(super) struct SettlementUtxos {
    parent: UtxoCollection,
    child: UtxoCollection,
    diff: Arc<UtxoDiff>,
    child_commitment: Hash64,
    pub(super) summary: Value,
}

impl SettlementUtxos {
    pub(super) fn write(&self, db: Arc<DB>, batch: &mut rocksdb::WriteBatch, child: Hash64) -> Result<(), Box<dyn Error>> {
        let mut set = DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::PruningUtxoset.into());
        set.write_diff_batch(batch, &UtxoDiff::new(self.parent.clone(), UtxoCollection::default()))?;
        DbUtxoDiffsStore::new(db, Empty).insert_batch(batch, child, self.diff.clone())?;
        Ok(())
    }

    pub(super) fn verify(&self, db: Arc<DB>, child: Hash64) -> Result<(), Box<dyn Error>> {
        let set = DbUtxoSetStore::new(db.clone(), Empty, DatabaseStorePrefixes::PruningUtxoset.into());
        let mut rows = UtxoCollection::default();
        let mut sum = MuHash::new();
        for item in set.iterator() {
            let (key, entry) = item?;
            rows.insert(key, (*entry).clone());
            sum.add_utxo(&key, &entry);
        }
        if rows != self.parent {
            return Err("cold pruning UTXO set disagrees with selected parent".into());
        }
        let diff = DbUtxoDiffsStore::new(db, Empty).get(child)?;
        let parent_commitment = sum.clone().finalize();
        apply(&mut rows, &mut sum, &*diff)?;
        if rows != self.child || sum.clone().finalize() != self.child_commitment {
            return Err("cold UTXO replay disagrees with selected child".into());
        }
        apply(&mut rows, &mut sum, &diff.as_reversed())?;
        if rows != self.parent || sum.clone().finalize() != parent_commitment {
            return Err("cold UTXO rollback disagrees with selected parent".into());
        }
        apply(&mut rows, &mut sum, &*diff)?;
        if rows != self.child || sum.finalize() != self.child_commitment {
            return Err("cold UTXO reapplication disagrees with selected child".into());
        }
        Ok(())
    }
}

pub(super) fn check(
    db: Arc<DB>,
    headers: &DbHeadersStore,
    ghosts: &DbGhostdagStore,
    sink: Hash64,
    child: Hash64,
    parent: Hash64,
) -> Result<SettlementUtxos, Box<dyn Error>> {
    let (image, mut rows, mut sum) = virtual_rows(db.clone(), sink)?;
    let diffs = DbUtxoDiffsStore::new(db, Empty);
    apply(&mut rows, &mut sum, &image.utxo_diff.as_reversed())?;
    let mut at = sink;
    let mut after = None;
    for _ in 0..=64 {
        let commitment = sum.clone().finalize();
        if commitment != headers.get_header(at)?.utxo_commitment {
            return Err("reconstructed past UTXO set disagrees with selected header".into());
        }
        let view = json!({"rows":rows.len(),"commitment":commitment});
        if at == parent {
            let (child_view, child, child_commitment, diff) = after.ok_or("UTXO path missed settlement child")?;
            return Ok(SettlementUtxos {
                parent: rows,
                child,
                child_commitment,
                diff,
                summary: json!({"before":view,"after":child_view}),
            });
        }
        let diff = diffs.get(at)?;
        if at == child {
            if ghosts.get_selected_parent(at)? != parent {
                return Err("UTXO settlement edge has wrong parent".into());
            }
            after = Some((view, rows.clone(), commitment, diff.clone()));
        }
        apply(&mut rows, &mut sum, &diff.as_reversed())?;
        at = ghosts.get_selected_parent(at)?;
    }
    Err("UTXO settlement edge outside selected suffix".into())
}

fn virtual_rows(db: Arc<DB>, sink: Hash64) -> Result<(Arc<VirtualState>, UtxoCollection, MuHash), Box<dyn Error>> {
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
    Ok((image, rows, sum))
}

/// The reference contributes expected rows and virtual identity only. Obtain the old
/// virtual state from the successor's selected child's past (same parents and DAA).
pub(crate) fn recover_ancestor(args: &[std::ffi::OsString]) -> Result<(), Box<dyn Error>> {
    use crate::virtual_utxo_compare::open_read_only;
    use std::path::Path;

    let [successor, newer_tip, reference, older_tip] = args else {
        return Err("expected SUCCESSOR_DB NEWER_SELECTED_TIP REFERENCE_DB OLDER_SELECTED_TIP".into());
    };
    let newer_tip: Hash64 = newer_tip.to_str().ok_or("invalid newer selected tip")?.parse()?;
    let older_tip: Hash64 = older_tip.to_str().ok_or("invalid older selected tip")?.parse()?;
    if Path::new(successor).canonicalize()? == Path::new(reference).canonicalize()? || newer_tip == older_tip {
        return Err("expected two distinct stopped generations and selected tips".into());
    }
    let db = open_read_only(Path::new(successor))?;
    let (image, mut rows, mut sum) = virtual_rows(db.clone(), newer_tip)?;
    let (old, expected_rows, mut old_sum) = virtual_rows(open_read_only(Path::new(reference))?, older_tip)?;
    let mut expected_parents = old.parents.clone();
    expected_parents.sort_unstable();
    let expected_commitment = old_sum.finalize();
    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let ghosts = DbGhostdagStore::new(db.clone(), 0, Empty, Empty);
    let diffs = DbUtxoDiffsStore::new(db, Empty);
    apply(&mut rows, &mut sum, &image.utxo_diff.as_reversed())?;

    let mut at = newer_tip;
    for edges in 1..=4096 {
        let header = headers.get_header(at)?;
        let commitment = sum.clone().finalize();
        if header.utxo_commitment != commitment {
            return Err(format!("selected UTXO commitment differs at {at}").into());
        }
        let parent = ghosts.get_selected_parent(at)?;
        if !header.direct_parents().contains(&parent) {
            return Err("selected UTXO edge is absent from the child header".into());
        }
        let diff = diffs.get(at)?;
        if parent == older_tip {
            let mut parents = header.direct_parents().to_vec();
            parents.sort_unstable();
            if parents != expected_parents || header.daa_score != old.daa_score {
                return Err("successor child does not materialize the reference virtual parents and DAA".into());
            }
            if commitment != expected_commitment || rows != expected_rows {
                return Err("reconstructed successor child past differs from the reference virtual UTXOs".into());
            }
            apply(&mut rows, &mut sum, &diff.as_reversed())?;
            if sum.finalize() != headers.get_header(parent)?.utxo_commitment {
                return Err("older selected tip UTXO commitment differs".into());
            }
            println!(
                "{}",
                json!({"scope":"selected-utxo-ancestor", "newerSelectedTip":newer_tip, "olderSelectedTip":older_tip,
                "olderVirtualParents":expected_parents, "olderVirtualDaa":old.daa_score, "matchingChild":at,
                "checkedSelectedEdges":edges, "matchingVirtualRows":expected_rows.len(), "matchingVirtualCommitment":expected_commitment})
            );
            return Ok(());
        }
        apply(&mut rows, &mut sum, &diff.as_reversed())?;
        at = parent;
    }
    Err("reference virtual state outside the 4096-edge S3 fixture bound".into())
}
