//! The last accepted supplier edge can have two complete physical views.
//! The served table must be the exact SecurityParent, and the publication
//! must undo to that child. Neither table can establish transaction order:
//! the caller checks the signed carrier and accepted link first.
use super::*;
use crate::model::stores::gc2_bootstrap::recovery::availability;
use crate::pipeline::virtual_processor::processor::{
    gc2_history_checked_v1::check_history_header_v1, palw_historical_state_v1::HistoryGenerationChanged,
};
use kaspa_consensus_core::{muhash::MuHashExtensions, palw_gc2::header::Gc2AcceptedLink};
use kaspa_database::{
    prelude::{CachePolicy, DbKey},
    registry::DatabaseStorePrefixes,
};
use kaspa_muhash::{MuHash, MuHashScheme};
use std::sync::Arc;

pub(super) fn missing_delta(error: &io::Error, child: Hash64) -> bool {
    let Some(StoreError::KeyNotFound(key)) = error.get_ref().and_then(|e| e.downcast_ref::<StoreError>()) else {
        return false;
    };
    error.kind() == io::ErrorKind::WouldBlock && key.as_ref() == DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], child).as_ref()
}

fn changed() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, HistoryGenerationChanged)
}

// Only the four supplier outpoints are retained. Hash all physical rows,
// including unrelated coins. A virtual removal restores a selected coin
// only if its full value reproduces the child's authenticated commitment.
fn scan(
    mut edge: Edge,
    daa: u64,
    commitment: (MuHashScheme, Hash64),
    publication: Option<&VirtualState>,
    rows: impl Iterator<Item = io::Result<(TransactionOutpoint, Arc<UtxoEntry>)>>,
    limit: u32,
    mut guard: impl FnMut() -> io::Result<()>,
) -> io::Result<Edge> {
    if limit == 0 {
        return Err(invalid("zero supplier snapshot work budget"));
    }
    let mut left = limit;
    let mut sum = MuHash::new_with_scheme(commitment.0);
    let mut observe = |point: TransactionOutpoint, coin: &UtxoEntry| {
        sum.add_utxo(&point, coin);
        if edge.legs.iter().any(|leg| point == leg.input || point.transaction_id == leg.id) {
            edge.observe(daa, publication.is_none(), point, coin.clone()).map_err(reader_store_io_error)?;
        }
        Ok::<_, io::Error>(())
    };
    let mut physical = publication.map(|v| MuHash::new_with_scheme(v.multiset.scheme()));
    let mut added = 0usize;
    let mut step = || {
        left -= 1;
        if left == 0 {
            std::thread::yield_now();
            guard()?;
            left = limit;
        }
        Ok::<_, io::Error>(())
    };
    for row in rows {
        step()?;
        let (point, coin) = row?;
        if let (Some(v), Some(actual)) = (publication, &mut physical) {
            actual.add_utxo(&point, &coin);
            if let Some(expected) = v.utxo_diff.add.get(&point) {
                if expected != coin.as_ref() {
                    return Err(invalid("supplier virtual addition differs from the physical coin"));
                }
                added += 1;
                continue;
            }
            if v.utxo_diff.remove.contains_key(&point) {
                return Err(invalid("supplier virtual removal still present in the physical table"));
            }
        }
        observe(point, &coin)?;
    }
    if let (Some(v), Some(mut actual)) = (publication, physical) {
        if added != v.utxo_diff.add.len() || actual.finalize() != v.multiset.clone().finalize() {
            return Err(invalid("supplier virtual table differs from its publication"));
        }
        for (&point, coin) in &v.utxo_diff.remove {
            step()?;
            observe(point, coin)?;
        }
    }
    if sum.finalize() != commitment.1 {
        return Err(invalid("supplier snapshot differs from the selected header"));
    }
    Ok(edge)
}

pub(super) fn reopen(
    vp: &VirtualStateProcessor,
    link: Gc2AcceptedLink,
    daa: u64,
    edge: Edge,
    publication: &VirtualState,
    store: &DbUtxoSetStore,
) -> io::Result<Option<[Option<u64>; 2]>> {
    let Some(profile) = vp.native_redemption_params_v33.isolated_gc2_profile_at(daa) else { return Ok(None) };
    let view = vp.palw_historical_view_checked_v1()?;
    if view.chain_history_scope_v1().pruning_point != link.parent() {
        return Ok(None);
    }
    let generation = vp.lkg_virtual_state.load_versioned().0;
    let guard = || {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        vp.check_palw_historical_view_v1(&view)?;
        let meta = vp.pruning_meta_stores.try_read().ok_or_else(changed)?;
        if meta.utxoset_position().map_err(reader_store_io_error)? != link.parent()
            || vp.lkg_virtual_state.load_versioned().0 != generation
        {
            return Err(changed());
        }
        Ok(())
    };
    guard()?;
    let result = (|| {
        let parent = vp.headers_store.get_header(link.parent()).map_err(reader_store_io_error)?;
        let child = vp.headers_store.get_header(link.block()).map_err(reader_store_io_error)?;
        check_history_header_v1(&parent, link.parent())?;
        check_history_header_v1(&child, link.block())?;
        if link.profile() != profile.id()
            || !profile.active_at(parent.daa_score)
            || parent.daa_score > daa
            || child.daa_score != daa
            || child.utxo_commitment != link.record().utxo_commitment
            || vp.gc2_virtual_ledger_tip_store_v1(publication).map_err(reader_store_io_error)? != link.block()
            || publication.multiset.scheme() != vp.utxo_commitment_scheme_at(publication.daa_score)
        {
            return Err(invalid("supplier snapshot pair differs from the selected edge"));
        }
        // Reserve a row, its decoding and one copied coin. The two iterators
        // run serially and never populate the hot UTXO cache.
        let bytes = vp
            .native_redemption_params_v33
            .max_script_public_key_len
            .checked_add(size_of::<TransactionOutpoint>() + size_of::<UtxoEntry>())
            .and_then(|n| n.checked_mul(3))
            .and_then(|n| n.checked_add(3 * size_of::<MuHash>()))
            .ok_or_else(|| invalid("supplier snapshot workspace overflow"))?;
        let _lease = reserve_native_pending_requests_v1(bytes as u64).map_err(availability::native)?;
        let limit = profile.manifest().history.max_parent_reads;
        let served = vp.pruning_meta_stores.try_read().ok_or_else(changed)?.utxo_set.clone_with_new_cache(CachePolicy::Empty);
        let edge = scan(
            edge,
            daa,
            (vp.utxo_commitment_scheme_at(parent.daa_score), parent.utxo_commitment),
            None,
            served.iterator().map(|row| row.map_err(availability::iterator)),
            limit,
            guard,
        )?;
        guard()?;
        let table = store.clone_with_new_cache(CachePolicy::Empty);
        let edge = scan(
            edge,
            daa,
            (vp.utxo_commitment_scheme_at(daa), child.utxo_commitment),
            Some(publication),
            table.iterator().map(|row| row.map_err(availability::iterator)),
            limit,
            guard,
        )?;
        edge.finish(daa).map(Some)
    })();
    guard()?;
    result
}

#[cfg(test)]
mod tests {
    use super::super::tests::{coin, h, paid_edge};
    use super::*;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1;

    type Row = (TransactionOutpoint, Arc<UtxoEntry>);
    const SCHEME: MuHashScheme = MuHashScheme::LegacyV1;

    fn sum(rows: &[Row]) -> MuHash {
        let mut result = MuHash::new_with_scheme(SCHEME);
        for (point, entry) in rows {
            result.add_utxo(point, entry);
        }
        result
    }

    fn tables() -> (Vec<Row>, Vec<Row>) {
        let legs = paid_edge().legs;
        let old = legs.map(|leg| (leg.input, Arc::new(coin(14, 8))));
        let new = legs.map(|leg| (change(leg), Arc::new(coin(11, 15))));
        (old.to_vec(), new.to_vec())
    }

    fn read(edge: Edge, rows: &[Row], root: Hash64, publication: Option<&VirtualState>) -> io::Result<Edge> {
        scan(edge, 15, (SCHEME, root), publication, rows.iter().cloned().map(Ok), 1, || Ok(()))
    }

    #[test]
    fn supplier_snapshot_retry_only_for_the_exact_missing_child_delta() {
        let delta = DatabaseStorePrefixes::UtxoDiffs as u8;
        let missing = |prefix: u8, point: Hash64| StoreError::KeyNotFound(DbKey::new(&[prefix], point));
        let error = reader_store_io_error(missing(delta, h(1)));
        assert!(missing_delta(&error, h(1)));
        assert!(!missing_delta(&error, h(2)));
        assert!(!missing_delta(&reader_store_io_error(missing(DatabaseStorePrefixes::BlockTransactions as u8, h(1))), h(1)));
        assert!(!missing_delta(&io::Error::new(io::ErrorKind::InvalidData, missing(delta, h(1))), h(1)));
        assert!(!missing_delta(&reader_store_io_error(StoreError::LocalResourceUnavailable("busy".into())), h(1)));
        assert!(!missing_delta(&changed(), h(1)));
    }

    #[test]
    fn supplier_adjacent_tables_require_both_inputs_and_exact_child_changes() {
        let (mut parent, mut child) = tables();
        let other = (TransactionOutpoint::new(h(45), 1), Arc::new(coin(10, 8)));
        parent.push(other.clone());
        child.push(other);
        let parent_root = sum(&parent).finalize();
        let child_root = sum(&child).finalize();
        let v = VirtualState { multiset: sum(&child), ..Default::default() };
        let seen = read(paid_edge(), &parent, parent_root, None).unwrap();
        assert_eq!(read(seen, &child, child_root, Some(&v)).unwrap().finish(15).unwrap(), [Some(8); 2]);

        // A matching root does not excuse a missing leg, wrong debit or
        // surviving input. A matching pair does not excuse a changed table.
        let absent = read(paid_edge(), &parent[1..], sum(&parent[1..]).finalize(), None).unwrap();
        assert!(read(absent, &child, child_root, Some(&v)).unwrap().finish(15).is_err());
        let short = VirtualState { multiset: sum(&child[1..]), ..Default::default() };
        assert!(read(seen, &child[1..], sum(&child[1..]).finalize(), Some(&short)).unwrap().finish(15).is_err());
        parent[2].1 = Arc::new(coin(9, 8));
        assert!(read(paid_edge(), &parent, parent_root, None).is_err());
        parent[0].1 = Arc::new(coin(13, 8));
        assert!(read(paid_edge(), &parent, sum(&parent).finalize(), None).is_err());
        child.push(parent[1].clone());
        let survivor = VirtualState { multiset: sum(&child), ..Default::default() };
        assert!(read(seen, &child, sum(&child).finalize(), Some(&survivor)).is_err());
    }

    #[test]
    fn supplier_snapshot_undo_checks_physical_publication_and_the_selected_root() {
        let (parent, mut child) = tables();
        let before = (TransactionOutpoint::new(h(60), 1), Arc::new(coin(17, 6)));
        let after = (TransactionOutpoint::new(h(61), 1), Arc::new(coin(16, 16)));
        child.push(before.clone());
        let root = sum(&child).finalize();
        let seen = read(paid_edge(), &parent, sum(&parent).finalize(), None).unwrap();
        let mut physical = child[..2].to_vec();
        physical.push(after.clone());
        let mut v = VirtualState { multiset: sum(&physical), ..Default::default() };
        v.utxo_diff.remove.insert(before.0, (*before.1).clone());
        v.utxo_diff.add.insert(after.0, (*after.1).clone());
        assert_eq!(read(seen, &physical, root, Some(&v)).unwrap().finish(15).unwrap(), [Some(8); 2]);
        v.utxo_diff.remove.insert(before.0, coin(18, 6));
        assert!(read(seen, &physical, root, Some(&v)).is_err());
        v.utxo_diff.remove.insert(before.0, (*before.1).clone());
        v.multiset = sum(&physical[..2]);
        assert!(read(seen, &physical[..2], root, Some(&v)).is_err());
        assert!(read(seen, &physical, root, Some(&v)).is_err());
        v.multiset = sum(&physical);
        v.utxo_diff.add.insert(after.0, coin(15, 16));
        assert!(read(seen, &physical, root, Some(&v)).is_err());
    }

    #[test]
    fn supplier_snapshot_generation_change_keeps_the_pending_pair_for_retry() {
        let (parent, _) = tables();
        let mut pending = Pending::new();
        pending.insert(h(3), (paid_edge(), None));
        let mut n = 0;
        let error = consume(&mut pending, h(3), |edge| {
            scan(edge, 15, (SCHEME, sum(&parent).finalize()), None, parent.iter().cloned().map(Ok), 1, || {
                n += 1;
                if n == 2 {
                    return Err(changed());
                }
                Ok(())
            })?
            .finish(15)
        })
        .unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&error), HistoryReadV1::GenerationChanged);
        assert_eq!(pending[&h(3)].0.spent, [None; 2]);
    }
}
