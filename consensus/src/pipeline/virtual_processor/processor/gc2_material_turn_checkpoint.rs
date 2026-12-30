//! Only for a missing post-turn physical delta. Reopen the stable UTXO
//! table served to IBD at a point between the observation and that gap.
//! The earlier table has no authority over payments in the skipped suffix.
use super::*;
use crate::model::stores::gc2_bootstrap::recovery::availability;
use crate::pipeline::virtual_processor::processor::{
    gc2_ancestry_v1::resume_route, gc2_history_checked_v1::check_history_header_v1, palw_historical_state_v1::HistoryGenerationChanged,
};
use kaspa_consensus_core::muhash::MuHashExtensions;
use kaspa_database::{
    prelude::{CachePolicy, DbKey},
    registry::DatabaseStorePrefixes,
};
use kaspa_muhash::{MuHash, MuHashScheme};
use std::sync::Arc;

// A missing header, accumulator, selected link, changed generation or
// resource refusal is not permission to ignore an unsuccessful rewind.
pub(super) fn missing_delta(error: &io::Error, block: Hash64) -> bool {
    let Some(StoreError::KeyNotFound(key)) = error.get_ref().and_then(|e| e.downcast_ref::<StoreError>()) else {
        return false;
    };
    error.kind() == io::ErrorKind::WouldBlock && key.as_ref() == DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], block).as_ref()
}

// If a later turn is still pending, the earlier UTXO set cannot attest
// to its inputs. Equal DAA on a different block is not an ordering proof.
fn covers(pending: &Pending, served: At) -> bool {
    pending.turns.iter().all(|(&block, (daa, keys, _))| {
        *daa < served.1 || (block, *daa) == served || keys.iter().all(|k| !pending.inputs.contains_key(k))
    })
}

// Read the same physical rows used to recompute the commitment. Do not
// open a second point reader, collect the whole table, or publish partial
// results if the reader is interrupted or the import epoch changes.
fn scan(
    pending: &mut Pending,
    scheme: MuHashScheme,
    root: Hash64,
    rows: impl Iterator<Item = io::Result<(TransactionOutpoint, Arc<UtxoEntry>)>>,
    limit: u32,
    mut guard: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    if limit == 0 {
        return Err(invalid("zero supplier checkpoint work budget"));
    }
    let mut left = limit;
    let mut sum = MuHash::new_with_scheme(scheme);
    let result = (|| {
        guard()?;
        for row in rows {
            let (point, coin) = row?;
            sum.add_utxo(&point, &coin);
            if let Some(input) = pending.inputs.get_mut(&key(point)) {
                if input.checkpoint_creation.replace(coin.block_daa_score).is_some()
                    || !input.matches(&coin)
                    || input.live && coin.block_daa_score != input.first_daa
                {
                    return Err(invalid("supplier checkpoint coin differs from the observed input"));
                }
            }
            left -= 1;
            if left == 0 {
                std::thread::yield_now();
                guard()?;
                left = limit;
            }
        }
        if sum.finalize() != root {
            return Err(invalid("supplier checkpoint table differs from the selected UTXO commitment"));
        }
        Ok(())
    })();
    if let Err(error) = guard().and(result) {
        for input in pending.inputs.values_mut() {
            input.checkpoint_creation = None;
        }
        return Err(error);
    }
    if pending.inputs.values().any(|input| input.live && input.checkpoint_creation.is_none()) {
        return Err(invalid("supplier checkpoint lost an observed live coin"));
    }
    for (&key, input) in &mut pending.inputs {
        match input.checkpoint_creation.take() {
            // Already spent here. Continue the ordinary selected rewind
            // starting at this exact point, without assuming a reply.
            None => (),
            Some(daa) if daa < input.first_daa => input.next = pending.settled.replace(key),
            Some(_) => input.live = true,
        }
    }
    pending.finish_edge()
}

pub(super) fn reopen(vp: &VirtualStateProcessor, pending: &mut Pending, gap: At) -> io::Result<Option<At>> {
    let Some(profile) = vp.native_redemption_params_v33.isolated_gc2_profile_at(gap.1) else { return Ok(None) };
    let view = vp.palw_historical_view_checked_v1()?;
    let scope = view.chain_history_scope_v1();
    let point = scope.pruning_point;
    if point == gap.0 {
        return Ok(None);
    }
    let header = vp.headers_store.get_header(point).map_err(reader_store_io_error)?;
    check_history_header_v1(&header, point)?;
    let served = (point, header.daa_score);
    if !profile.active_at(served.1) || served.1 > gap.1 || !covers(pending, served) {
        return Ok(None);
    }
    let guard = || {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        vp.check_palw_historical_view_v1(&view)?;
        let meta = vp.pruning_meta_stores.try_read().ok_or_else(changed)?;
        if meta.utxoset_position().map_err(reader_store_io_error)? != point {
            return Err(changed());
        }
        Ok(())
    };
    let route = resume_route(scope, guard, || vp.gc2_route_captured_v1(profile, point, gap.0, false, view))?;
    if !route.distance.is_some_and(|n| n > 0) {
        return Ok(None);
    }
    // The index slots already hold their own leases. The iterator streams
    // one physical key/value and its decoded script at a time, with no cache.
    let bytes = vp
        .native_redemption_params_v33
        .max_script_public_key_len
        .checked_add(size_of::<TransactionOutpoint>() + size_of::<UtxoEntry>())
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| n.checked_add(size_of::<MuHash>()))
        .ok_or_else(|| invalid("supplier checkpoint workspace overflow"))?;
    let _lease = reserve_native_pending_requests_v1(bytes as u64).map_err(availability::native)?;
    let table = vp.pruning_meta_stores.try_read().ok_or_else(changed)?.utxo_set.clone_with_new_cache(CachePolicy::Empty);
    scan(
        pending,
        vp.utxo_commitment_scheme_at(served.1),
        header.utxo_commitment,
        table.iterator().map(|row| row.map_err(availability::iterator)),
        profile.manifest().history.max_parent_reads,
        guard,
    )?;
    Ok(Some(served))
}

fn changed() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, HistoryGenerationChanged)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Row = (TransactionOutpoint, Arc<UtxoEntry>);

    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    fn coin(id: u64, amount: u64, daa: u64) -> Row {
        (TransactionOutpoint::new(h(id), 1), Arc::new(UtxoEntry::new(amount, p2pkh_mldsa87_spk(&h(3).as_bytes()), daa, false)))
    }

    fn root(rows: &[Row]) -> Hash64 {
        let mut sum = MuHash::new_with_scheme(MuHashScheme::LegacyV1);
        for (point, entry) in rows {
            sum.add_utxo(point, entry);
        }
        sum.finalize()
    }

    fn spent() -> Pending {
        let mut pending = Pending::default();
        let points = [coin(1, 31, 4).0, coin(2, 17, 5).0];
        pending.remember((h(50), 50), (h(15), 15), h(3), points, [31, 17], &mut |_| Ok(None)).unwrap();
        pending
    }

    #[test]
    fn supplier_checkpoint_only_reopens_the_missing_post_turn_delta() {
        let missing =
            |tag: DatabaseStorePrefixes, id: u64| reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[tag as u8], h(id))));
        let absent = missing(DatabaseStorePrefixes::UtxoDiffs, 24);
        assert!(missing_delta(&absent, h(24)));
        assert!(!missing_delta(&absent, h(23)));
        assert!(!missing_delta(&missing(DatabaseStorePrefixes::UtxoMultisets, 24), h(24)));
        assert!(!missing_delta(&changed(), h(24)));
        assert!(!missing_delta(&reader_store_io_error(StoreError::LocalResourceUnavailable("pending".into())), h(24)));
        assert!(!missing_delta(&invalid("contradiction"), h(24)));
        let mut pending = spent();
        assert!(covers(&pending, (h(15), 15)));
        assert!(!covers(&pending, (h(16), 15)));
        assert!(!covers(&pending, (h(14), 14)));
        pending.remember((h(50), 50), (h(27), 27), h(3), [coin(1, 31, 4).0, coin(2, 17, 5).0], [31, 17], &mut |_| Ok(None)).unwrap();
        assert!(!covers(&pending, (h(24), 24)));
        assert!(covers(&pending, (h(28), 28)));
    }

    #[test]
    fn supplier_checkpoint_reopens_live_coins_then_resumes_the_earlier_paid_leg() {
        let mut pending = spent();
        let rows = [coin(9, 91, 2), coin(1, 31, 4), coin(8, 77, 7)];
        let mut checks = 0;
        scan(&mut pending, MuHashScheme::LegacyV1, root(&rows), rows.into_iter().map(Ok), 1, || {
            checks += 1;
            Ok(())
        })
        .unwrap();
        assert!(checks >= 4);
        assert_eq!(pending.inputs.len(), 1);
        assert_eq!(pending.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        pending.visit((h(24), 24)).unwrap();
        let (point, entry) = coin(2, 17, 5);
        pending.rewind(24, true, point, (*entry).clone()).unwrap();
        pending.finish_edge().unwrap();
        pending.finish().unwrap();

        // Creation at exactly the assigned DAA still needs the named turn.
        let mut pending = spent();
        let rows = [coin(1, 31, 15), coin(2, 17, 5)];
        scan(&mut pending, MuHashScheme::LegacyV1, root(&rows), rows.into_iter().map(Ok), 2, || Ok(())).unwrap();
        assert!(pending.finish().is_err());
        pending.visit((h(15), 15)).unwrap();
        pending.finish().unwrap();
    }

    #[test]
    fn supplier_checkpoint_never_accepts_an_uncommitted_prefix_or_a_changed_epoch() {
        let rows = [coin(1, 31, 4), coin(2, 17, 5), coin(8, 77, 7)];
        let expected = root(&rows);
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let mut pending = spent();
            let mut altered = rows.clone();
            if scheme == MuHashScheme::LegacyV1 {
                altered[2] = coin(8, 76, 7);
            }
            let error = scan(&mut pending, scheme, expected, altered.into_iter().map(Ok), 2, || Ok(())).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(pending.finish().is_err());
        }
        for invalid_row in [coin(1, 32, 4), coin(1, 31, 16), coin(2, 17, 5)] {
            let altered = [invalid_row, rows[1].clone()];
            let mut pending = spent();
            assert!(scan(&mut pending, MuHashScheme::LegacyV1, root(&altered), altered.into_iter().map(Ok), 1, || Ok(())).is_err());
            assert!(pending.finish().is_err());
        }
        let mut pending = spent();
        let mut epoch = 0;
        let error = scan(&mut pending, MuHashScheme::LegacyV1, expected, rows.clone().into_iter().map(Ok), 2, || {
            epoch += 1;
            if epoch == 1 { Ok(()) } else { Err(changed()) }
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(pending.inputs.len(), 2);
        assert!(pending.inputs.values().all(|input| input.checkpoint_creation.is_none()));
        scan(&mut pending, MuHashScheme::LegacyV1, expected, rows.into_iter().map(Ok), 1, || Ok(())).unwrap();
        pending.finish().unwrap();
    }
}
