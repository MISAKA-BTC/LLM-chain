//! Authenticate both sides of one missing edge between the served
//! table and the selected tip. The caller checks the signed carrier
//! and accepted order before reopening any supplier coins.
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
#[path = "span.rs"]
mod span;
pub(in super::super) use span::{Coins, Keys};

fn watch(edge: Edge) -> [TransactionOutpoint; 4] {
    let [a, b] = edge.legs;
    [a.input, b.input, change(a), change(b)]
}

fn bind(mut edge: Edge, daa: u64, removed: bool, rows: Coins<4>) -> io::Result<Edge> {
    for (point, coin) in watch(edge).into_iter().zip(rows) {
        if let Some(coin) = coin {
            edge.observe(daa, removed, point, coin).map_err(reader_store_io_error)?;
        }
    }
    Ok(edge)
}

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
fn scan_table<const N: usize>(
    keys: &Keys<'_, N>,
    commitment: (MuHashScheme, Hash64),
    publication: Option<&VirtualState>,
    rows: impl Iterator<Item = io::Result<(TransactionOutpoint, Arc<UtxoEntry>)>>,
    limit: u32,
    mut guard: impl FnMut() -> io::Result<()>,
) -> io::Result<Coins<N>> {
    if limit == 0 {
        return Err(invalid("zero supplier snapshot work budget"));
    }
    let mut left = limit;
    let mut sum = MuHash::new_with_scheme(commitment.0);
    let mut found = [const { None }; N];
    let mut observe = |point: TransactionOutpoint, coin: &UtxoEntry| {
        sum.add_utxo(&point, coin);
        keys.record(&mut found, point, || coin.clone()).map_err(reader_store_io_error)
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
    Ok(found)
}

fn workspace(vp: &VirtualStateProcessor) -> io::Result<Option<NativeDemandLeaseV1>> {
    // One resolved side + a net pair + one in-flight pair. Ordinary
    // replay also reserves its own archive. No list of blocks is kept.
    let slots = 4 * 5 + 3;
    let bytes = vp
        .native_redemption_params_v33
        .max_script_public_key_len
        .checked_add(size_of::<TransactionOutpoint>() + size_of::<Option<UtxoEntry>>())
        .and_then(|n| n.checked_mul(slots))
        .and_then(|n| n.checked_add(3 * size_of::<MuHash>()))
        .ok_or_else(|| invalid("supplier snapshot workspace overflow"))?;
    reserve_native_pending_requests_v1(bytes as u64).map_err(availability::native)
}

// A pruning import has no published virtual table yet. The enclosing
// History walk pins ancestry and the retention floor. Here pin the exact
// import again around all body reads, including unsuccessful projections.
pub(super) fn unpublished(
    vp: &VirtualStateProcessor,
    link: Gc2AcceptedLink,
    daa: u64,
    edge: Edge,
    tip: Hash64,
) -> io::Result<Option<[Option<u64>; 2]>> {
    let Some(profile) = vp.native_redemption_params_v33.isolated_gc2_profile_at(daa) else { return Ok(None) };
    if profile.id() != link.profile() {
        return Err(invalid("supplier import crosses recovery profiles"));
    }
    let view = vp.palw_historical_view_capture_v1()?;
    view.check_minimal_activation_import_point_v1(tip)?;
    if view.chain_history_scope_v1().pruning_point != tip {
        return Err(changed());
    }
    let guard = || {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        vp.check_palw_historical_capture_v1(&view)
    };
    let _lease = workspace(vp)?;
    let result = span::replay_pair(vp, edge, link, daa, profile.manifest().history.max_parent_reads, &guard);
    finish_supplier_read(result, vp.is_consensus_exiting.load(Ordering::Acquire), guard)
}

// Ordinary replay has the complete delta. With only authenticated
// endpoints require positive evidence for *both* changes, even if the
// original contract allowed a later spend. An absent optional change
// leaves the original missing-delta hold in place. A contradicted
// reservation or a later spend pinned to another DAA is still invalid.
fn finish_snapshot(edge: Edge, daa: u64) -> io::Result<Option<[Option<u64>; 2]>> {
    let spent = edge.finish(daa)?;
    Ok(edge.created.iter().all(|created| *created).then_some(spent))
}

// Return only observations joined to the same authenticated gap. No
// derived delta is persisted or used as a substitute acceptance record.
pub(super) fn reopen(
    vp: &VirtualStateProcessor,
    link: Gc2AcceptedLink,
    daa: u64,
    edge: Edge,
    tip: Hash64,
    publication: &VirtualState,
    store: &DbUtxoSetStore,
) -> io::Result<Option<[Option<u64>; 2]>> {
    let keys = &Keys { points: watch(edge), unique_outputs: &edge.legs.map(|leg| leg.id) };
    if keys.points.iter().enumerate().any(|(i, key)| keys.points[..i].contains(key)) {
        return Err(invalid("supplier snapshot keys must be nonempty and distinct"));
    }
    let Some(profile) = vp.native_redemption_params_v33.isolated_gc2_profile_at(daa) else { return Ok(None) };
    let view = vp.palw_historical_view_checked_v1()?;
    let point = view.chain_history_scope_v1().pruning_point;
    let generation = vp.lkg_virtual_state.load_versioned().0;
    let guard = || {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        vp.check_palw_historical_view_v1(&view)?;
        let meta = vp.pruning_meta_stores.try_read().ok_or_else(changed)?;
        if meta.utxoset_position().map_err(reader_store_io_error)? != point || vp.lkg_virtual_state.load_versioned().0 != generation {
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
        let served_header = vp.headers_store.get_header(point).map_err(reader_store_io_error)?;
        let tip_header = vp.headers_store.get_header(tip).map_err(reader_store_io_error)?;
        check_history_header_v1(&served_header, point)?;
        check_history_header_v1(&tip_header, tip)?;
        // The audited bootstrap is a valid physical starting table even
        // though its own header predates the first accepted GC2 link.
        if !profile.active_at(served_header.daa_score) {
            let pin = profile.manifest().bootstrap;
            if point != pin.block {
                return Ok(None);
            }
            vp.gc2_verified_bootstrap_v1(profile)?;
            if (served_header.daa_score, served_header.blue_score, served_header.utxo_commitment)
                != (pin.daa_score, pin.blue_score, pin.utxo_state)
            {
                return Err(invalid("supplier snapshot differs from the audited bootstrap"));
            }
        }
        if link.profile() != profile.id()
            || parent.blue_score >= child.blue_score
            || !profile.active_at(parent.daa_score)
            || parent.daa_score > daa
            || child.daa_score != daa
            || child.utxo_commitment != link.record().utxo_commitment
            || vp.gc2_virtual_ledger_tip_store_v1(publication).map_err(reader_store_io_error)? != tip
            || publication.multiset.scheme() != vp.utxo_commitment_scheme_at(publication.daa_score)
        {
            return Err(invalid("supplier snapshot pair differs from the selected edge"));
        }
        let _lease = workspace(vp)?;
        let limit = profile.manifest().history.max_parent_reads;
        // After an import, the served point can already be newer than
        // this debit. Reopen the same accepted step as before publication.
        // The newer table cannot supply any of its historical inputs.
        if served_header.blue_score > parent.blue_score {
            return span::replay_pair(vp, edge, link, daa, limit, &guard);
        }
        let served = vp.pruning_meta_stores.try_read().ok_or_else(changed)?.utxo_set.clone_with_new_cache(CachePolicy::Empty);
        let Some(prefix) = span::walk(vp, keys, &served, profile, &served_header, parent, limit, guard)? else {
            return Ok(None);
        };
        guard()?;
        let rows = scan_table(
            keys,
            (vp.utxo_commitment_scheme_at(served_header.daa_score), served_header.utxo_commitment),
            None,
            served.iterator().map(|row| row.map_err(availability::iterator)),
            limit,
            guard,
        )?;
        let before = prefix.open(rows, false)?;
        guard()?;
        let Some(suffix) = span::walk(vp, keys, &served, profile, &child, tip_header.clone(), limit, guard)? else {
            return Ok(None);
        };
        guard()?;
        let table = store.clone_with_new_cache(CachePolicy::Empty);
        let rows = scan_table(
            keys,
            (vp.utxo_commitment_scheme_at(tip_header.daa_score), tip_header.utxo_commitment),
            Some(publication),
            table.iterator().map(|row| row.map_err(availability::iterator)),
            limit,
            guard,
        )?;
        let seen = bind(edge, daa, true, before)?;
        finish_snapshot(bind(seen, daa, false, suffix.open(rows, true)?)?, daa)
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

    fn scan(
        edge: Edge,
        daa: u64,
        commitment: (MuHashScheme, Hash64),
        publication: Option<&VirtualState>,
        rows: impl Iterator<Item = io::Result<Row>>,
        limit: u32,
        guard: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Edge> {
        let keys = Keys { points: watch(edge), unique_outputs: &edge.legs.map(|leg| leg.id) };
        let found = scan_table(&keys, commitment, publication, rows, limit, guard)?;
        bind(edge, daa, publication.is_none(), found)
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
    fn supplier_snapshot_without_custody_resumes_only_on_two_positive_change_rows() {
        let (parent, child) = tables();
        let edge = Edge { custody: false, ..paid_edge() };
        let before = read(edge, &parent, sum(&parent).finalize(), None).unwrap();
        let restore = |edge, rows: &[Row]| {
            let v = VirtualState { multiset: sum(rows), ..Default::default() };
            let seen = read(edge, rows, sum(rows).finalize(), Some(&v))?;
            finish_snapshot(seen, 15)
        };
        assert_eq!(restore(before, &child).unwrap(), Some([Some(8); 2]));
        for partial in [&child[0..0], &child[..1], &child[1..]] {
            assert_eq!(restore(before, partial).unwrap(), None);
            assert!(restore(Edge { custody: true, ..before }, partial).is_err());
            assert!(restore(Edge { required: [Some(15); 2], ..before }, partial).is_err());
        }
        let required = Edge { required: [Some(15), None], ..before };
        assert_eq!(restore(required, &child[..1]).unwrap(), None);
        assert!(restore(required, &child[1..]).is_err());
        assert!(restore(Edge { required: [Some(14), None], ..before }, &child).is_err());
        let mut wrong = child.clone();
        wrong[0].1 = Arc::new(coin(12, 15));
        assert!(restore(before, &wrong).is_err());
        assert!(restore(edge, &child).is_err());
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
