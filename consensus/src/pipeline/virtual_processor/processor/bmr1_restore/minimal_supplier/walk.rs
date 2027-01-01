//! Read-only fallback for an already accepted GC2 step with no physical
//! delta. The caller pins its virtual view or rechecks the serving cursor.
//! Never write a replacement row or dispatch an accepted transaction.
use super::*;

#[derive(Default)]
struct Step {
    diff: UtxoDiff,
    owner: Option<NativeDemandLeaseV1>,
}

impl Step {
    fn record(&mut self, removed: bool, point: TransactionOutpoint, coin: &UtxoEntry) -> io::Result<()> {
        // Intra-step spends cancel only the exact output previously read.
        if removed && let Some(created) = self.diff.add.remove(&point) {
            if &created != coin {
                return Err(invalid("GC2 intermediate UTXO differs from its creator"));
            }
            return Ok(());
        }
        if self.diff.add.contains_key(&point) || self.diff.remove.contains_key(&point) {
            return Err(invalid("duplicate GC2 history outpoint"));
        }
        // Cover map slots, control bytes and growth of the temporary maps.
        let unit = size_of::<(TransactionOutpoint, UtxoEntry)>() + 1;
        let bytes = (4 * unit).checked_add(coin.script_public_key.script().len()).ok_or(io::ErrorKind::OutOfMemory)? as u64;
        if let Some(owner) = &mut self.owner {
            owner.grow_pending_memory_v1(bytes).map_err(availability::native)?;
        } else {
            self.owner = reserve_native_pending_requests_v1(bytes).map_err(availability::native)?;
        }
        let rows = if removed { &mut self.diff.remove } else { &mut self.diff.add };
        rows.try_reserve(1).map_err(|_| io::ErrorKind::OutOfMemory)?;
        rows.insert(point, coin.clone());
        if let Some(owner) = &self.owner {
            owner.materialized_v1();
        }
        Ok(())
    }

    fn check_view(
        &self,
        reverse: bool,
        mut current: impl FnMut(TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        for (debit, rows) in [(true, &self.diff.remove), (false, &self.diff.add)] {
            for (&point, coin) in rows {
                let expected = (debit != reverse).then_some(coin);
                if current(point)?.as_ref() != expected {
                    return Err(invalid("GC2 replay disagrees with the current UTXO walk"));
                }
            }
        }
        Ok(())
    }
}

// The overlay runs from the published store TO the walk's current point.
// An unavailable local row is not evidence that the output is unspent.
fn at_point(
    overlay: &UtxoDiff,
    point: TransactionOutpoint,
    base: impl FnOnce() -> io::Result<Option<UtxoEntry>>,
) -> io::Result<Option<UtxoEntry>> {
    if let Some(coin) = overlay.add.get(&point) {
        return Ok(Some(coin.clone()));
    }
    if overlay.remove.contains_key(&point) {
        return Ok(None);
    }
    base()
}

impl VirtualStateProcessor {
    pub(in crate::pipeline) fn replay_gc2_walk_step_v1(
        &self,
        store: &DbUtxoSetStore,
        overlay: &UtxoDiff,
        block: Hash64,
        reverse: bool,
    ) -> io::Result<Option<(Arc<UtxoDiff>, Option<NativeDemandLeaseV1>)>> {
        let view = self.palw_historical_view_checked_v1()?;
        let version = self.lkg_virtual_state.load_versioned().0;
        // On the reverse leg an old input may predate the bounded body
        // window. A stable served coin is a candidate only. The complete
        // delta must still reproduce the independently pinned child.
        let position = view.chain_history_scope_v1().pruning_point;
        let served = if reverse {
            let meta = self.pruning_meta_stores.try_read().ok_or_else(changed)?;
            (meta.utxoset_position().map_err(reader_store_io_error)? == position)
                .then(|| meta.utxo_set.clone_with_new_cache(CachePolicy::Empty))
        } else {
            None
        };
        let guard = || {
            if self.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.lkg_virtual_state.load_versioned().0 != version {
                return Err(changed());
            }
            if served.is_some() {
                let meta = self.pruning_meta_stores.try_read().ok_or_else(changed)?;
                if meta.utxoset_position().map_err(reader_store_io_error)? != position {
                    return Err(changed());
                }
            }
            self.check_palw_historical_view_v1(&view)
        };
        guard()?;
        let result = (|| {
            let edge = self.gc2_accepted_link_inner_checked_v1(block)?;
            let child = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
            let parent = self.headers_store.get_header(edge.parent()).map_err(reader_store_io_error)?;
            check_history_header_v1(&parent, edge.parent())?;
            check_history_header_v1(&child, block)?;
            let profile = self
                .native_redemption_params_v33
                .isolated_gc2_profile_at(child.daa_score)
                .ok_or_else(|| invalid("GC2 walk lost its profile"))?;
            if parent.blue_score >= child.blue_score || parent.daa_score > child.daa_score || edge.profile() != profile.id() {
                return Err(invalid("GC2 walk left its accepted order"));
            }
            if !profile.active_at(parent.daa_score) {
                let pin = profile.manifest().bootstrap;
                if parent.hash != pin.block {
                    return Ok(None);
                }
                let adoption = self.gc2_verified_bootstrap_v1(profile)?;
                if adoption.profile_id() != profile.id()
                    || adoption.commitments() != &pin
                    || (parent.daa_score, parent.blue_score, parent.utxo_commitment) != (pin.daa_score, pin.blue_score, pin.utxo_state)
                {
                    return Err(invalid("GC2 walk cannot reopen the audited bootstrap"));
                }
            } else if self
                .native_redemption_params_v33
                .isolated_gc2_profile_at(parent.daa_score)
                .is_none_or(|p| p.id() != profile.id())
            {
                return Ok(None);
            }
            if self.utxo_commitment_scheme_at(parent.daa_score) != self.utxo_commitment_scheme_at(child.daa_score) {
                return Ok(None);
            }
            let read = |point| {
                at_point(overlay, point, || {
                    UtxoSetStoreReader::get(store, &point)
                        .optional()
                        .map_err(reader_store_io_error)
                        .map(|entry| entry.map(|row| row.as_ref().clone()))
                })
            };
            let mut step = Step::default();
            let complete = project_with(
                self,
                &Keys { points: [], unique_outputs: &[] },
                &parent,
                &child,
                edge,
                profile.manifest().history.max_parent_reads,
                &guard,
                |point, left| {
                    if reverse { source(self, served.as_ref(), edge, point, left, &guard) } else { read(point) }
                },
                |removed, point, coin| step.record(removed, point, coin),
            )?;
            if complete.is_none() {
                return Ok(None);
            }
            step.check_view(reverse, read)?;
            Ok(Some((Arc::new(step.diff), step.owner)))
        })();
        // A mixed generation cannot diagnose a permanent discrepancy.
        guard()?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::super::super::tests::{coin, h};
    use super::super::tests::spend;
    use super::*;

    #[test]
    fn gc2_recovered_walk_round_trips_a_net_debit_without_reexecuting_the_payment() {
        let old = TransactionOutpoint::new(h(4), 1);
        let first = spend(old, 13);
        let middle = TransactionOutpoint::new(first.id(), 0);
        let last = spend(middle, 12);
        let end = TransactionOutpoint::new(last.id(), 0);
        let keys = Keys { points: [], unique_outputs: &[] };
        let initial = coin(14, 6);
        let final_coin = coin(12, 9);
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let mut sum = MuHash::new_with_scheme(scheme);
            sum.add_utxo(&old, &initial);
            let mut expected = MuHash::new_with_scheme(scheme);
            expected.add_utxo(&end, &final_coin);
            let mut projection = Projection::new(sum);
            let mut step = Step::default();
            for (tx, requested, input) in [(&first, old, initial.clone()), (&last, middle, coin(13, 9))] {
                projection
                    .apply_observed(
                        &keys,
                        tx,
                        9,
                        |point| {
                            assert_eq!(point, requested);
                            Ok(Some(input.clone()))
                        },
                        |removed, point, coin| step.record(removed, point, coin),
                    )
                    .unwrap();
            }
            assert!(projection.finish(expected.finalize()).is_some());
            assert_eq!((step.diff.remove.len(), step.diff.add.len()), (1, 1));
            assert_eq!(step.diff.remove[&old], initial);
            assert_eq!(step.diff.add[&end], final_coin);
            let mut overlay = UtxoDiff::default();
            let view = |overlay: &UtxoDiff, point| at_point(overlay, point, || Ok((point == old).then(|| initial.clone())));
            step.check_view(false, |point| view(&overlay, point)).unwrap();
            assert!(step.check_view(true, |point| view(&overlay, point)).is_err());
            overlay.with_diff_in_place(&step.diff).unwrap();
            step.check_view(true, |point| view(&overlay, point)).unwrap();
            assert!(step.check_view(false, |point| view(&overlay, point)).is_err());
            overlay.with_diff_in_place(&step.diff.as_reversed()).unwrap();
            assert_eq!(overlay, UtxoDiff::default());
        }
    }

    #[test]
    fn gc2_recovered_walk_requires_exact_view_and_propagates_unavailable_inputs() {
        let old = TransactionOutpoint::new(h(10), 1);
        let next = TransactionOutpoint::new(h(11), 0);
        let mut step = Step::default();
        step.record(true, old, &coin(14, 7)).unwrap();
        step.record(false, next, &coin(10, 9)).unwrap();
        assert!(step.record(true, old, &coin(14, 7)).is_err());
        for (reverse, key, wrong) in [(false, old, coin(15, 7)), (false, old, coin(14, 8)), (true, next, coin(9, 9))] {
            assert!(step.check_view(reverse, |p| Ok((p == key).then(|| wrong.clone()))).is_err());
        }
        assert!(step.check_view(false, |p| Ok(Some(if p == old { coin(14, 7) } else { coin(10, 9) }))).is_err());
        assert_eq!(step.check_view(true, |_| Err(io::ErrorKind::Interrupted.into())).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(at_point(&step.diff, old, || panic!()).unwrap(), None);
        assert_eq!(at_point(&step.diff, next, || panic!()).unwrap(), Some(coin(10, 9)));
        assert!(step.record(true, next, &coin(11, 9)).is_err());
    }

    #[test]
    fn gc2_recovered_walk_drops_partial_scratch_and_unexplained_side_effects() {
        let old = TransactionOutpoint::new(h(1), 1);
        let tx = spend(old, 6);
        let keys = Keys { points: [], unique_outputs: &[] };
        let parent = MuHash::from_utxo(&old, &coin(8, 1));
        for input in [None, Some(coin(8, 1))] {
            let mut step = Step::default();
            let mut attempt = Projection::new(parent.clone());
            attempt
                .apply_observed(&keys, &tx, 2, |_| Ok(input.clone()), |removed, point, coin| step.record(removed, point, coin))
                .unwrap();
            let expected = if input.is_none() { parent.clone().finalize() } else { MuHash::default().finalize() };
            assert!(attempt.finish(expected).is_none());
        }
    }
}
