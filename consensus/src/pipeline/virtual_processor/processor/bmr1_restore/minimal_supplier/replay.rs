//! A missing accepted step, including an unpublished import. Project the
//! requested coins, but check every input and output against both headers.
//! No call to the executing fold, payment writers or cache repair.
use super::*;
use crate::model::stores::utxo_multisets::UtxoMultisetsStoreReader;
use crate::pipeline::virtual_processor::processor::gc2_history_checked_v1::{matches_accepted_ids, read_accepted_group};
use kaspa_consensus_core::tx::Transaction;

#[path = "walk.rs"]
mod walk;

fn output(tx: &Transaction, index: u32, daa: u64) -> Option<UtxoEntry> {
    let out = tx.outputs.get(index as usize)?;
    Some(UtxoEntry::new(out.value, out.script_public_key.clone(), daa, tx.is_coinbase()))
}

// A served coin is only a candidate. The complete replay below must
// reproduce the child commitment. For coins created after that table,
// share one bounded lookback across ALL inputs of this missing edge.
fn source(
    vp: &VirtualStateProcessor,
    served: Option<&DbUtxoSetStore>,
    edge: Gc2AcceptedLink,
    point: TransactionOutpoint,
    left: &mut u32,
    guard: &impl Fn() -> io::Result<()>,
) -> io::Result<Option<UtxoEntry>> {
    if let Some(served) = served
        && let Some(coin) = UtxoSetStoreReader::get(served, &point).optional().map_err(reader_store_io_error)?
    {
        return Ok(Some((*coin).clone()));
    }
    let mut block = edge.parent();
    while *left > 0 {
        *left -= 1;
        guard()?;
        let header = vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        let daa = header.daa_score;
        if vp.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_none_or(|p| p.id() != edge.profile()) {
            return Ok(None);
        }
        let mut found = None;
        let mut remaining = u64::MAX;
        let parent = vp.with_accepted_link_inner_v1(block, |link, groups| {
            if link.block() != block || link.profile() != edge.profile() {
                return Err(invalid("supplier funding left the accepted history"));
            }
            let base = vp.headers_store.get_header(link.parent()).map_err(reader_store_io_error)?;
            check_history_header_v1(&base, link.parent())?;
            if base.blue_score >= header.blue_score
                || base.daa_score > daa
                || !matches_accepted_ids(groups, base.accepted_id_merkle_root, header.accepted_id_merkle_root)?
            {
                return Err(invalid("supplier origin differs from its accepted parent or transaction history"));
            }
            for group in groups {
                if group.accepted_transactions.iter().any(|entry| entry.transaction_id == point.transaction_id) {
                    read_accepted_group(vp, group, None, &mut remaining, |_, tx| {
                        if tx.id() == point.transaction_id {
                            if found.is_some() {
                                return Err(invalid("duplicate supplier funding source"));
                            }
                            found = Some(output(tx, point.index, daa).ok_or_else(|| invalid("supplier funding index differs"))?);
                        }
                        Ok(())
                    })?;
                }
            }
            Ok(link.parent())
        })?;
        if found.is_some() {
            return Ok(found);
        }
        block = parent;
    }
    Ok(None)
}

// An unrelated output may be created and spent inside this accepted
// step. It cancels from the net delta. Never make such a coin a parent
// debit or count an intermediate change as a surviving supplier output.
type InternalSpends = BTreeMap<(Hash64, u32), Option<NativeDemandLeaseV1>>;

fn internal_input<const N: usize>(
    keys: &Keys<'_, N>,
    point: TransactionOutpoint,
    creator: usize,
    consumer: usize,
    left: &mut u32,
    spent: &mut InternalSpends,
    read: impl FnOnce() -> io::Result<Option<UtxoEntry>>,
) -> io::Result<Option<UtxoEntry>> {
    if creator >= consumer || keys.points.contains(&point) || keys.unique_outputs.contains(&point.transaction_id) || *left == 0 {
        return Ok(None);
    }
    let id = (point.transaction_id, point.index);
    if spent.contains_key(&id) {
        return Err(invalid("same accepted output consumed twice in supplier history"));
    }
    *left -= 1;
    let Some(coin) = read()? else { return Ok(None) };
    let bytes = btree_node_envelope_bytes_v1::<(Hash64, u32), Option<NativeDemandLeaseV1>>();
    let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(availability::native)?;
    spent.insert(id, lease);
    if let Some(Some(lease)) = spent.get(&id) {
        lease.materialized_v1();
    }
    Ok(Some(coin))
}

struct Projection<const N: usize> {
    sum: MuHash,
    change: Change<N>,
    complete: bool,
}

impl<const N: usize> Projection<N> {
    fn new(sum: MuHash) -> Self {
        Self { sum, change: Change::empty(), complete: true }
    }

    #[cfg(test)]
    fn apply(
        &mut self,
        keys: &Keys<'_, N>,
        tx: &Transaction,
        daa: u64,
        read: impl FnMut(TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        self.apply_observed(keys, tx, daa, read, |_, _, _| Ok(()))
    }

    fn apply_observed(
        &mut self,
        keys: &Keys<'_, N>,
        tx: &Transaction,
        daa: u64,
        mut read: impl FnMut(TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
        mut observe: impl FnMut(bool, TransactionOutpoint, &UtxoEntry) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.complete {
            return Ok(());
        }
        // A partial projection cannot be used even if the partial sum
        // happens to match the endpoint (e.g. a missing fee-only spend).
        self.complete = false;
        for input in &tx.inputs {
            let point = input.previous_outpoint;
            let Some(coin) = read(point)? else { return Ok(()) };
            if coin.block_daa_score > daa {
                return Ok(());
            }
            observe(true, point, &coin)?;
            self.sum.remove_utxo(&point, &coin);
            keys.record(&mut self.change.before, point, || coin).map_err(reader_store_io_error)?;
        }
        for (i, out) in tx.outputs.iter().enumerate() {
            let point = TransactionOutpoint::new(tx.id(), u32::try_from(i).map_err(|_| invalid("supplier output index overflow"))?);
            let coin = UtxoEntry::new(out.value, out.script_public_key.clone(), daa, tx.is_coinbase());
            observe(false, point, &coin)?;
            self.sum.add_utxo(&point, &coin);
            keys.record(&mut self.change.after, point, || coin).map_err(reader_store_io_error)?;
        }
        self.complete = true;
        Ok(())
    }

    fn finish(mut self, expected: Hash64) -> Option<Change<N>> {
        // Escrows, burns or other effects absent from the transaction
        // projection need the original delta. Never infer those effects.
        (self.complete && self.sum.finalize() == expected).then_some(self.change)
    }
}

pub(super) fn project<const N: usize>(
    vp: &VirtualStateProcessor,
    keys: &Keys<'_, N>,
    served: Option<&DbUtxoSetStore>,
    parent: &Header,
    child: &Header,
    edge: Gc2AcceptedLink,
    left: u32,
    guard: &impl Fn() -> io::Result<()>,
) -> io::Result<Option<Change<N>>> {
    project_with(
        vp,
        keys,
        parent,
        child,
        edge,
        left,
        guard,
        |point, left| source(vp, served, edge, point, left, guard),
        |_, _, _| Ok(()),
    )
}

// The observer owns only scratch state. Neither a partial projection nor
// an unmatched endpoint can be consumed by the virtual walk.
fn project_with<const N: usize>(
    vp: &VirtualStateProcessor,
    keys: &Keys<'_, N>,
    parent: &Header,
    child: &Header,
    edge: Gc2AcceptedLink,
    mut left: u32,
    guard: &impl Fn() -> io::Result<()>,
    mut input: impl FnMut(TransactionOutpoint, &mut u32) -> io::Result<Option<UtxoEntry>>,
    mut observe: impl FnMut(bool, TransactionOutpoint, &UtxoEntry) -> io::Result<()>,
) -> io::Result<Option<Change<N>>> {
    guard()?;
    let mut sum = vp.utxo_multisets_store.get(parent.hash).map_err(reader_store_io_error)?;
    if parent.hash != edge.parent()
        || child.hash != edge.block()
        || sum.scheme() != vp.utxo_commitment_scheme_at(parent.daa_score)
        || sum.scheme() != vp.utxo_commitment_scheme_at(child.daa_score)
        || sum.finalize() != parent.utxo_commitment
        || edge.record().utxo_commitment != child.utxo_commitment
    {
        return Err(invalid("supplier history cannot join the selected commitments"));
    }
    let result = vp.with_accepted_link_inner_v1(child.hash, |actual, groups| {
        if actual != edge || !matches_accepted_ids(groups, parent.accepted_id_merkle_root, child.accepted_id_merkle_root)? {
            return Err(invalid("supplier replay differs from the accepted transaction history"));
        }
        // Locate earlier groups by accepted ID. Each extra body read
        // shares the original lookback budget with historical sources.
        let count = groups
            .iter()
            .try_fold(0usize, |n, group| n.checked_add(group.accepted_transactions.len()))
            .ok_or(io::ErrorKind::OutOfMemory)?;
        let bytes = count.checked_mul(size_of::<(Hash64, usize)>()).ok_or(io::ErrorKind::OutOfMemory)?;
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(availability::native)?;
        let mut ids = Vec::new();
        ids.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        for (i, group) in groups.iter().enumerate() {
            ids.extend(group.accepted_transactions.iter().map(|entry| (entry.transaction_id, i)));
        }
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(invalid("ambiguous accepted transaction in supplier history"));
        }
        let mut spent = InternalSpends::new();
        let mut projection = Projection::new(sum);
        let mut remaining = u64::MAX;
        for (i, group) in groups.iter().enumerate() {
            if group.accepted_transactions.is_empty() {
                continue;
            }
            guard()?;
            read_accepted_group(vp, group, None, &mut remaining, |_, tx| {
                projection.apply_observed(
                    keys,
                    tx,
                    child.daa_score,
                    |point| {
                        let Ok(index) = ids.binary_search_by_key(&point.transaction_id, |row| row.0) else {
                            return input(point, &mut left);
                        };
                        let earlier = ids[index].1;
                        internal_input(keys, point, earlier, i, &mut left, &mut spent, || {
                            guard()?;
                            let mut found = None;
                            let mut bytes = u64::MAX;
                            read_accepted_group(vp, &groups[earlier], None, &mut bytes, |_, origin| {
                                if origin.id() == point.transaction_id {
                                    found = output(origin, point.index, child.daa_score);
                                }
                                Ok(())
                            })?;
                            Ok(found)
                        })
                    },
                    &mut observe,
                )
            })?;
            if !projection.complete {
                return Ok(None);
            }
        }
        Ok(projection.finish(child.utxo_commitment))
    });
    guard()?;
    result
}

#[cfg(test)]
mod tests {
    use super::super::super::super::tests::{coin, h};
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{TransactionInput, TransactionOutput},
    };

    pub(super) fn spend(input: TransactionOutpoint, amount: u64) -> Transaction {
        Transaction::new(
            0,
            vec![TransactionInput::new(input, vec![], 0, 1)],
            vec![TransactionOutput::new(amount, coin(amount, 0).script_public_key)],
            0,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        )
    }

    #[test]
    fn supplier_replay_nets_only_an_earlier_verified_group_at_the_accepting_clock() {
        let initial = TransactionOutpoint::new(h(10), 1);
        let first = spend(initial, 13);
        let middle = TransactionOutpoint::new(first.id(), 0);
        let last = spend(middle, 12);
        let end = TransactionOutpoint::new(last.id(), 0);
        let keys = Keys { points: [initial, end], unique_outputs: &[] };
        let mut projection = Projection::new(MuHash::from_utxo(&initial, &coin(14, 6)));
        let mut left = 2;
        let mut spent = InternalSpends::new();
        projection.apply(&keys, &first, 8, |_| Ok(Some(coin(14, 6)))).unwrap();
        projection
            .apply(&keys, &last, 8, |point| {
                assert_eq!(point, middle);
                internal_input(&keys, point, 0, 1, &mut left, &mut spent, || Ok(output(&first, point.index, 8)))
            })
            .unwrap();
        let change = projection.finish(MuHash::from_utxo(&end, &coin(12, 8)).finalize()).unwrap();
        assert_eq!(change.before, [Some(coin(14, 6)), None]);
        assert_eq!(change.after, [None, Some(coin(12, 8))]);
        assert_eq!(left, 1);
        assert!(internal_input(&keys, middle, 0, 2, &mut left, &mut spent, || panic!()).is_err());
        assert_eq!(left, 1);
    }

    #[test]
    fn supplier_replay_holds_same_step_change_ambiguity_and_exhausted_reads() {
        let point = TransactionOutpoint::new(h(11), 0);
        let watched = Keys { points: [point], unique_outputs: &[] };
        let keys = Keys { points: [TransactionOutpoint::new(h(12), 1)], unique_outputs: &[] };
        let mut spent = InternalSpends::new();
        let mut left = 1;
        for (set, creator) in [(&watched, 0), (&keys, 1), (&keys, 2)] {
            assert!(internal_input(set, point, creator, 1, &mut left, &mut spent, || panic!()).unwrap().is_none());
        }
        assert_eq!(left, 1);
        assert!(internal_input(&keys, point, 0, 1, &mut left, &mut spent, || Ok(None)).unwrap().is_none());
        assert_eq!(left, 0);
        assert!(internal_input(&keys, point, 0, 1, &mut left, &mut spent, || panic!()).unwrap().is_none());
        assert!(spent.is_empty());
    }

    #[test]
    fn supplier_import_replays_the_exact_pair_before_a_virtual_table_exists() {
        let txs = [1, 2].map(|n| spend(TransactionOutpoint::new(h(10), n), 11));
        let legs = [0, 1].map(|i| {
            let tx = &txs[i];
            let payment = MaterialPayment { transaction: tx.id(), input: tx.inputs[0].previous_outpoint, payer: h(2), fee: 3 };
            Leg::read(i + 1, tx, payment).unwrap()
        });
        let edge =
            Edge { legs, prior: None, latest_input: 8, spent: [None; 2], created: [false; 2], custody: true, required: [None; 2] };
        let keys = Keys { points: watch(edge), unique_outputs: &legs.map(|leg| leg.id) };
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let mut parent = MuHash::new_with_scheme(scheme);
            let mut child = MuHash::new_with_scheme(scheme);
            for leg in legs {
                parent.add_utxo(&leg.input, &coin(14, 8));
                child.add_utxo(&change(leg), &coin(11, 15));
            }
            let expected = child.finalize();
            let run = |second: Option<UtxoEntry>, root| {
                let mut attempt = Projection::new(parent.clone());
                attempt.apply(&keys, &txs[0], 15, |_| Ok(Some(coin(14, 8))))?;
                attempt.apply(&keys, &txs[1], 15, |_| Ok(second.clone()))?;
                finish_import(edge, 15, attempt.finish(root))
            };
            assert_eq!(run(None, expected).unwrap(), None);
            assert_eq!(run(Some(coin(14, 7)), expected).unwrap(), None);
            assert_eq!(run(Some(coin(14, 8)), h(99)).unwrap(), None);
            assert_eq!(run(Some(coin(14, 8)), expected).unwrap(), Some([Some(8); 2]));
        }
    }

    #[test]
    fn supplier_import_rechecks_the_payer_fee_and_required_clock_after_projection() {
        let edge = super::super::super::super::tests::paid_edge();
        let mut rows = Change::<4>::empty();
        assert_eq!(finish_import(edge, 15, None).unwrap(), None);
        assert!(finish_import(edge, 15, Some(Change::empty())).is_err());
        rows.before[0] = Some(coin(14, 8));
        rows.before[1] = Some(coin(14, 8));
        rows.after[2] = Some(coin(11, 15));
        rows.after[3] = Some(coin(11, 15));
        let run = |input, change, required| {
            let mut wrong = Change { before: rows.before.clone(), after: rows.after.clone() };
            wrong.before[0] = Some(input);
            wrong.after[3] = change;
            finish_import(Edge { required: [None, required], ..edge }, 15, Some(wrong))
        };
        let mut other = coin(14, 8);
        other.script_public_key = p2pkh_mldsa87_spk(&h(3).as_bytes());
        assert!(run(other, Some(coin(11, 15)), None).is_err());
        assert!(run(coin(14, 8), Some(coin(10, 15)), None).is_err());
        assert!(run(coin(14, 8), Some(coin(11, 15)), Some(14)).is_err());
        assert!(run(coin(14, 8), None, None).is_err());
        assert_eq!(run(coin(14, 8), Some(coin(11, 15)), Some(15)).unwrap(), Some([Some(8); 2]));
    }

    #[test]
    fn supplier_replay_joins_consecutive_missing_steps_only_with_the_original_funding() {
        let initial = TransactionOutpoint::new(h(4), 1);
        let first = spend(initial, 13);
        let middle = TransactionOutpoint::new(first.id(), 0);
        let second = spend(middle, 12);
        let end = TransactionOutpoint::new(second.id(), 0);
        let keys = Keys { points: [initial, middle, end], unique_outputs: &[first.id(), second.id()] };
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let sum = |point, entry: UtxoEntry| MuHash::from_utxo_with_scheme(&point, &entry, scheme);
            let mut first_step = Projection::new(sum(initial, coin(14, 6)));
            first_step
                .apply(&keys, &first, 8, |point| {
                    assert_eq!(point, initial);
                    Ok(Some(coin(14, 6)))
                })
                .unwrap();
            let pivot = sum(middle, coin(13, 8));
            let before = first_step.finish(pivot.clone().finalize()).unwrap();
            let mut second_step = Projection::new(pivot);
            second_step
                .apply(&keys, &second, 9, |point| {
                    assert_eq!(point, middle);
                    Ok(output(&first, point.index, 8))
                })
                .unwrap();
            let after = second_step.finish(sum(end, coin(12, 9)).finalize()).unwrap();
            let span = Span::empty().prepend(after).unwrap().prepend(before).unwrap();
            assert_eq!(span.open([Some(coin(14, 6)), None, None], false).unwrap(), [None, None, Some(coin(12, 9))]);
        }
    }

    #[test]
    fn supplier_replay_preserves_the_hold_for_partial_or_unrepresented_debits() {
        let origin = TransactionOutpoint::new(h(4), 1);
        let tx = spend(origin, 13);
        let out = TransactionOutpoint::new(tx.id(), 0);
        let keys = Keys { points: [origin], unique_outputs: &[] };
        let start = MuHash::from_utxo(&origin, &coin(14, 6));
        let expected = MuHash::from_utxo(&out, &coin(13, 8)).finalize();
        for input in [None, Some(coin(12, 6)), Some(coin(14, 5)), Some(coin(14, 10))] {
            let mut attempt = Projection::new(start.clone());
            attempt.apply(&keys, &tx, 8, |_| Ok(input.clone())).unwrap();
            assert!(attempt.finish(expected).is_none());
        }
        let mut missing = Projection::new(start.clone());
        missing.apply(&keys, &tx, 8, |_| Ok(None)).unwrap();
        assert!(missing.finish(start.clone().finalize()).is_none());
        let mut escrow = Projection::new(start.clone());
        escrow.apply(&keys, &tx, 8, |_| Ok(Some(coin(14, 6)))).unwrap();
        assert!(escrow.finish(MuHash::default().finalize()).is_none());
        let mut interrupted = Projection::new(start.clone());
        assert_eq!(
            interrupted.apply(&keys, &tx, 8, |_| Err(io::ErrorKind::Interrupted.into())).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(interrupted.finish(start.clone().finalize()).is_none());
        assert!(output(&tx, 1, 8).is_none());
    }
}
