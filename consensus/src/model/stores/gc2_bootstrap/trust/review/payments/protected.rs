//! Reopen intermediate signed points on the independently reviewed path.
//! Endpoint snapshots are already checked during collection. Never infer
//! that the archive extends back beyond the original protected checkpoint.
use super::*;

pub(super) fn check_lock(block: Hash64, daa: u64, prior: &v2::LockRow, lock: &v2::LockRow, receipt: v2::Payment) -> io::Result<()> {
    if lock.block == block || lock.daa >= daa || daa > receipt.daa || block == receipt.block {
        return Err(invalid("reviewed payout prefix does not follow the lock or precede payment"));
    }
    if prior.paid.is_some() || !preserved(prior, lock) {
        return Err(invalid("signed recovery prefix changed or already settled its pending lock"));
    }
    Ok(())
}

type Signed<'a> = BTreeMap<Hash64, (&'a v2::LockRow, &'a v2::Payment)>;

fn check_opening(
    expected: Hash64,
    requests: &Signed<'_>,
    block: Hash64,
    root: Hash64,
    daa: u64,
    mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
) -> io::Result<()> {
    if expected != block {
        return Err(invalid("payment replay returned another signed history point"));
    }
    for (&id, &(lock, receipt)) in requests {
        if receipt.prefix.block != block || receipt.prefix.root != root {
            return Err(invalid("payment signature disagrees with the selected intermediate state"));
        }
        let prior = read(id)?.ok_or_else(|| invalid("signed intermediate state has no pending payout"))?;
        check_lock(block, daa, &prior, lock, *receipt)?;
    }
    Ok(())
}

impl<'a> Settlements<'a> {
    pub(in super::super) fn bind_replay(
        &mut self,
        reviewed: ReviewedPoints<'a>,
        prior_root: Hash64,
        edges: &'a [Edge<'a>],
    ) -> io::Result<()> {
        self.bind(reviewed, prior_root)?;
        self.replayed.try_reserve(1).map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))?;
        self.replayed.push(edges);
        Ok(())
    }

    // A later payment of a formerly pending row can refer to another
    // generation's intermediate point. Group across all archives before
    // reading the first point, and never include orphaned reservations.
    fn plan<'b>(&'b self, inherited: &'b [Inherited<'b>]) -> io::Result<BTreeMap<Hash64, Signed<'b>>> {
        let mut wanted: BTreeSet<_> = self
            .receipts
            .values()
            .map(|(receipt, _)| receipt.prefix.block)
            .filter(|block| !self.snapshots.contains_key(block))
            .collect();
        let mut groups = BTreeMap::new();
        for path in &self.replayed {
            if wanted.is_empty() {
                break;
            }
            for edge in *path {
                if wanted.remove(&edge.block) {
                    groups.insert(edge.block, Signed::new());
                }
            }
        }
        if groups.is_empty() {
            return Ok(groups);
        }
        for origin in inherited {
            let (rows, selected) = match origin {
                Inherited::Selected(rows, _) => (rows, None),
                Inherited::Displaced { rows, selected, .. } => (rows, Some(selected)),
            };
            for row in rows.payouts {
                if row.paid.is_none() && selected.is_some_and(|set| !set.contains(&row.block)) {
                    continue;
                }
                let id = row.request.id()?;
                if let Some((receipt, _)) = self.receipts.get(&id)
                    && let Some(group) = groups.get_mut(&receipt.prefix.block)
                {
                    group.insert(id, (row, receipt));
                }
            }
        }
        if self
            .receipts
            .iter()
            .any(|(id, (receipt, _))| groups.get(&receipt.prefix.block).is_some_and(|group| !group.contains_key(id)))
        {
            return Err(invalid("missing original reservation for intermediate signed payment"));
        }
        Ok(groups)
    }

    // Run outside the selected-tip visitor. A route retry must open a new
    // reader and must not keep the result of a partially completed visit.
    pub(in super::super) fn open_signed_points<'b>(
        &'b self,
        owner: &Guard,
        reader: Reader<'_>,
        cut: Publication,
        inherited: &'b [Inherited<'b>],
    ) -> io::Result<BTreeMap<Hash64, (Hash64, u64)>> {
        let mut verified = BTreeMap::new();
        if self.receipts.is_empty() {
            return Ok(verified);
        }
        owner.reviewing(Progress::ProtectedPayments);
        for (block, requests) in self.plan(inherited)? {
            let opened = reader.read_route(|native| {
                let mut visited = false;
                let mut complete = None;
                native.palw_tb1_read_schedule_state(cut.tip, block, &mut |state| {
                    complete = None;
                    if std::mem::replace(&mut visited, true) {
                        return Err(invalid("duplicate signed history point during recovery"));
                    }
                    let point = state.last_point().ok_or_else(|| invalid("missing signed payment position"))?;
                    let root = state.state_root();
                    check_opening(block, &requests, point.block, root, point.daa_score, |id| state.external_payout_lock(id))?;
                    complete = Some((root, point.daa_score));
                    Ok(())
                })?;
                complete.ok_or_else(|| super::super::super::unavailable("signed payment history unavailable"))
            })?;
            verified.insert(block, opened);
        }
        owner.reviewing(Progress::Obligations);
        Ok(verified)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::super::tests::local;
    use super::*;

    #[test]
    fn intermediate_signed_point_reopens_one_exact_pending_lock_per_payment_across_generations() {
        let h = Hash64::from_u64_word;
        let (one, receipt) = payout_fixture();
        let two = v2::LockRow { request: v2::Request { nonce: 2, source: h(43), ..one.request }, ..one };
        let other = v2::Payment { tx: h(44), fee_tx: h(45), ..receipt };
        let first = v2::LockRow { paid: Some(receipt), ..one };
        let second = v2::LockRow { paid: Some(other), ..two };
        let stale = v2::LockRow { fee: one.fee + 1, block: h(46), ..one };
        let edge = [Edge { parent: one.block, block: receipt.prefix.block, coinbase: h(47), drain: &[] }];
        let paid = [first];
        let pending = [two];
        let detached = [stale];
        let origins = [
            Inherited::Selected(External { locks: &[], payouts: &paid }, h(48)),
            Inherited::Selected(External { locks: &[], payouts: &pending }, h(49)),
            Inherited::Displaced { rows: External { locks: &[], payouts: &detached }, selected: BTreeSet::new(), through: h(50) },
        ];
        let mut ledger = Settlements::default();
        ledger.replayed.extend([&edge[..], &edge[..]]);
        let a = one.request.id().unwrap();
        let b = two.request.id().unwrap();
        for origin in &origins {
            origin.inspect(|_| panic!(), |id| Ok(Some(if id == a { first } else { second })), &mut ledger).unwrap();
        }
        let groups = ledger.plan(&origins).unwrap();
        assert_eq!(groups.len(), 1);
        let prefix = receipt.prefix;
        let requests = &groups[&prefix.block];
        assert_eq!(requests.len(), 2);
        assert!(ledger.plan(&origins[..1]).is_err());
        let check = |block, root, daa, prior| {
            check_opening(prefix.block, requests, block, root, daa, |id| {
                if id == a {
                    Ok(prior)
                } else {
                    assert_eq!(id, b);
                    Ok(Some(two))
                }
            })
        };
        check(prefix.block, prefix.root, receipt.daa, Some(one)).unwrap();
        assert!(check(h(53), prefix.root, receipt.daa, Some(one)).is_err());
        assert!(check(prefix.block, h(54), receipt.daa, Some(one)).is_err());
        assert!(check(prefix.block, prefix.root, one.daa, Some(one)).is_err());
        assert!(check(prefix.block, prefix.root, receipt.daa + 1, Some(one)).is_err());
        for prior in [None, Some(stale), Some(first)] {
            assert!(check(prefix.block, prefix.root, receipt.daa, prior).is_err());
        }
    }

    #[test]
    fn only_retained_intermediate_signatures_need_an_additional_reader_and_missing_history_holds() {
        struct Absent {
            tip: Hash64,
            expected: Hash64,
        }
        impl ConsensusApi for Absent {
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                _: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (self.tip, self.expected));
                Ok(())
            }
        }
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let owner = local(temp.path());
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let rows = [lock];
        let origins = [Inherited::Selected(External { locks: &[], payouts: &rows }, h(33))];
        let mut ledger = Settlements::default();
        let edge = [Edge { parent: lock.block, block: receipt.prefix.block, coinbase: h(34), drain: &[] }];
        ledger.observe(lock.request.id().unwrap(), &lock, receipt).unwrap();
        assert!(ledger.plan(&origins).unwrap().is_empty());
        ledger.replayed.push(&edge);
        let cut = Publication { tip: h(35), generation: 2, import_epoch: 3 };
        let native = Absent { tip: cut.tip, expected: receipt.prefix.block };
        let error = ledger.open_signed_points(&owner, Reader::Online(&native), cut, &origins).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::ProtectedPayments);
        ledger.snapshots.insert(receipt.prefix.block, Snapshot { block: receipt.prefix.block, daa: receipt.daa, rows: &rows });
        assert!(ledger.plan(&origins).unwrap().is_empty());
    }

    #[test]
    fn a_reopened_pending_payout_cannot_disappear_or_change_while_its_acceptance_remains_selected() {
        use super::super::super::super::selection::Owner;
        use std::sync::Arc;
        let h = Hash64::from_u64_word;
        let (lock, payment) = payout_fixture();
        let pending = [lock];
        let paid = [v2::LockRow { paid: Some(payment), ..lock }];
        let origin = Inherited::Selected(External { locks: &[], payouts: &pending }, h(40));
        let collect = |paid| {
            let mut history = Settlements::default();
            origin.inspect(|_| panic!(), |_| Ok(Some(v2::LockRow { paid, ..lock })), &mut history).unwrap();
            history
        };
        let checked = |paid| collect(paid).reopened(h(42), BTreeMap::new(), |_, _| Ok(true)).unwrap();
        let selected = Arc::new(checked(Some(payment)));
        let active = Arc::new(17u64);
        let binding = Owner::default();
        binding.bind(&active, &selected).unwrap();
        assert!(binding.bind(&active, &Arc::new(checked(None))).is_err());
        let verified = binding.payments().unwrap();
        verified.check(&collect(Some(payment)), h(43), |_, _| panic!("unchanged receipt")).unwrap();
        for changed in
            [None, Some(v2::Payment { fee: payment.fee + 1, ..payment }), Some(v2::Payment { block: h(45), tx: h(46), ..payment })]
        {
            let current = collect(changed);
            assert!(verified.check(&current, payment.block, |_, _| panic!("acceptance is the tip")).is_err());
            assert!(
                verified
                    .check(&current, h(43), |block, tip| {
                        assert_eq!((block, tip), (payment.block, h(43)));
                        Ok(true)
                    })
                    .is_err()
            );
            let held = verified.check(&current, h(43), |_, _| Err(io::ErrorKind::WouldBlock.into()));
            assert_eq!(held.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            // A branch that displaced this acceptance still has to pass
            // the ordinary lock, receipt and ancestry checks for its own tip.
            verified.check(&current, h(44), |_, _| Ok(false)).unwrap();
            assert!(verified.check(&current, h(43), |_, _| Ok(true)).is_err());
        }
        let mut existing = collect(Some(payment));
        existing.snapshots.insert(h(41), Snapshot { block: h(41), daa: payment.daa, rows: &paid });
        let retained = existing.reopened(h(42), BTreeMap::new(), |_, _| Ok(true)).unwrap();
        assert!(retained.later.is_empty());
        assert!(Settlements::default().check_paid(&paid, |_| Ok(Some(lock))).is_err());
    }

    #[test]
    fn reopened_receipts_sharing_a_block_repeat_the_ancestry_read_only_on_a_new_cut() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let second = v2::LockRow { request: v2::Request { nonce: 2, source: h(70), ..lock.request }, ..lock };
        let other = v2::Payment { tx: h(71), fee_tx: h(72), ..receipt };
        let mut cold = Settlements::default();
        cold.record(h(32), lock.request.id().unwrap(), &lock, receipt).unwrap();
        cold.record(h(32), second.request.id().unwrap(), &second, other).unwrap();
        let verified = cold.reopened(h(35), BTreeMap::new(), |_, _| Ok(true)).unwrap();
        let mut seen = vec![];
        for tip in [h(36), h(37)] {
            verified
                .check(&Settlements::default(), tip, |block, current| {
                    seen.push((block, current));
                    Ok(false)
                })
                .unwrap();
        }
        assert_eq!(seen, [(receipt.block, h(36)), (receipt.block, h(37))]);
    }

    #[test]
    fn a_different_payout_cannot_reinterpret_the_reopened_intermediate_root_or_clock() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let id = lock.request.id().unwrap();
        let mut cold = Settlements::default();
        cold.record(h(32), id, &lock, receipt).unwrap();
        let daa = lock.daa + 1;
        let opened = BTreeMap::from([(receipt.prefix.block, (receipt.prefix.root, daa))]);
        let verified = cold.reopened(h(35), opened, |_, _| Ok(true)).unwrap();
        let later = v2::LockRow { request: v2::Request { nonce: 2, source: h(47), ..lock.request }, ..lock };
        let payment = v2::Payment { tx: h(48), fee_tx: h(49), block: h(50), ..receipt };
        for (locked, paid, root, valid) in [
            (lock.daa, daa, receipt.prefix.root, true),
            (lock.daa, receipt.daa, receipt.prefix.root, true),
            (daa, receipt.daa, receipt.prefix.root, false),
            (lock.daa - 1, daa - 1, receipt.prefix.root, false),
            (lock.daa, receipt.daa, h(51), false),
        ] {
            let other = v2::Payment { daa: paid, prefix: v2::Prefix { root, ..payment.prefix }, ..payment };
            let mut current = Settlements::default();
            current.record(h(32), later.request.id().unwrap(), &v2::LockRow { daa: locked, ..later }, other).unwrap();
            // The old accepting block is gone. Its authenticated signed
            // point still names a unique state when another payment cites it.
            assert_eq!(verified.check(&current, h(52), |_, _| Ok(false)).is_ok(), valid);
        }
    }
}
